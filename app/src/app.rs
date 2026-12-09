//! Application shell: document lifecycle, File menu, undo/redo, navigation,
//! top bar and sidebar.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText, Sense, Stroke, Ui};
use mny_model::store::{self, StoreError};
use mny_model::{AccountGroup, Book, LoadError};
use serde::{Deserialize, Serialize};

pub use crate::doc::{Doc, Outcome};
use crate::forms;
use crate::theme::{self, pal};
use crate::views::{self, Nav};
use crate::widgets;

pub const SAMPLE_PATH: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    dark: bool,
    recent: Vec<PathBuf>,
    /// Language/region of new files.
    new_lcid: i32,
    /// Interface language; `None` follows the system.
    lang: Option<crate::i18n::Lang>,
    /// Show bill reminders when a file opens, looking this many days ahead.
    remind: bool,
    remind_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { dark: true, recent: Vec::new(), new_lcid: 0x040C, lang: None, remind: true, remind_days: 7 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Money,
    Native,
}

fn file_kind(path: &Path) -> FileKind {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext == store::EXTENSION {
        return FileKind::Native;
    }
    if ext == "mny" {
        return FileKind::Money;
    }
    // Unknown extension: sniff the content.
    match std::fs::read(path).ok().and_then(|d| d.first().copied()) {
        Some(b'{') => FileKind::Native,
        _ if store::is_encrypted(path).unwrap_or(false) => FileKind::Native,
        _ => FileKind::Money,
    }
}

struct PasswordPrompt {
    path: PathBuf,
    kind: FileKind,
    password: String,
    error: Option<String>,
    request_focus: bool,
}

#[derive(Default)]
struct SetPassword {
    new: String,
    confirm: String,
    error: Option<String>,
}

const LANGUAGES: [(i32, &str); 6] = [
    (0x040C, "Français (France) — €"),
    (0x080C, "Français (Belgique) — €"),
    (0x0409, "English (United States) — $"),
    (0x0809, "English (United Kingdom) — £"),
    (0x0407, "Deutsch (Deutschland) — €"),
    (0x0C0A, "Español (España) — €"),
];

pub enum Action {
    Nav(Nav),
    OpenDialog,
    OpenPath(PathBuf),
    NewFile,
    Convert,
    SaveAs,
    SetPassword,
    Close,
    Undo,
    Redo,
    /// Show a short confirmation message.
    Toast(String),
    /// Open the "new account" dialog.
    NewAccount,
    /// Ask before writing into the open Money file.
    EditMoney,
    /// Show the bill reminders.
    Reminders,
    /// Open a register on one of its transactions.
    Reveal(mny_model::AccountId, mny_model::TxnId),
}

pub struct MoneyApp {
    settings: Settings,
    doc: Option<Doc>,
    nav: Nav,
    prompt: Option<PasswordPrompt>,
    set_password: Option<SetPassword>,
    new_file: bool,
    edit_money: bool,
    reminders: bool,
    error: Option<String>,
    toast: Option<(String, Instant)>,
    state: views::State,
    devshot: Option<crate::devshot::DevShot>,
    title: String,
}

impl MoneyApp {
    /// The open document (for tests and tools).
    pub fn doc(&self) -> Option<&Doc> {
        self.doc.as_ref()
    }

    /// Closes the document, saving pending changes.
    pub fn close(&mut self) {
        self.doc = None;
    }

    /// Switches the interface language (remembered in the settings).
    pub fn set_language(&mut self, lang: crate::i18n::Lang) {
        crate::i18n::set_lang(lang);
        self.settings.lang = Some(lang);
        self.title.clear();
    }

    /// A statement dropped on the window: preview its import into the
    /// register being shown.
    fn import_statement(&mut self, path: &Path) {
        let Some(doc) = &self.doc else {
            self.error = Some(crate::i18n::t("Open a file first, then drop the statement on an account's register.").into());
            return;
        };
        if !doc.editable {
            self.error = Some(crate::i18n::t("This Money file is read-only. Convert it to a MoneyRebuilt file to import statements.").into());
            return;
        }
        let Nav::Register(acct) = self.nav else {
            self.error = Some(crate::i18n::t("Open the register of the account the statement belongs to, then drop it there.").into());
            return;
        };
        let file = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let result = std::fs::read(path)
            .map_err(|e| crate::trf!("Could not read {file}: {e}"))
            .and_then(|bytes| views::import::prepare(doc, acct, &file, &views::import::decode(&bytes)));
        match result {
            Ok(d) => self.state.register.open_import(d),
            Err(e) => self.error = Some(e),
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>, initial: Option<PathBuf>) -> Self {
        let mut settings: Settings = cc.storage.and_then(|s| eframe::get_value(s, "settings")).unwrap_or_default();
        if let Ok(t) = std::env::var("MR_THEME") {
            settings.dark = t != "light"; // developer aid for screenshots
        }
        theme::apply(&cc.egui_ctx, settings.dark);
        let lang = if std::env::var("MR_LANG").is_ok() {
            crate::i18n::Lang::from_system()
        } else {
            settings.lang.unwrap_or_else(crate::i18n::Lang::from_system)
        };
        crate::i18n::set_lang(lang);
        let mut app = MoneyApp {
            settings,
            doc: None,
            nav: Nav::Home,
            prompt: None,
            set_password: None,
            new_file: false,
            edit_money: false,
            reminders: false,
            error: None,
            toast: None,
            state: views::State::default(),
            devshot: crate::devshot::DevShot::from_env(),
            title: String::new(),
        };
        if let Some(p) = initial {
            app.open_path(p);
        }
        app
    }

    fn open_path(&mut self, path: PathBuf) {
        self.error = None;
        let kind = file_kind(&path);
        let needs_password = match kind {
            FileKind::Money => match mny_jet::Database::probe(&path) {
                Ok(h) => h.needs_password,
                Err(e) => {
                    self.error = Some(crate::trf!("Could not open {}: {}", path.display(), describe(&e)));
                    return;
                }
            },
            FileKind::Native => store::is_encrypted(&path).unwrap_or(false),
        };
        if needs_password {
            self.prompt = Some(PasswordPrompt { path, kind, password: String::new(), error: None, request_focus: true });
        } else if let Err(e) = self.load(&path, kind, None) {
            self.error = Some(crate::trf!("Could not open {}: {e}", path.display()));
        }
    }

    /// Loads a file; password errors are returned as `Err(None)`.
    fn load(&mut self, path: &Path, kind: FileKind, password: Option<&str>) -> Result<(), String> {
        let doc = match kind {
            FileKind::Money => {
                let mut doc = Doc::open_money(path, password).map_err(|e| match e {
                    LoadError::Jet(mny_jet::Error::BadPassword | mny_jet::Error::PasswordRequired) => BAD_PASSWORD.to_string(),
                    LoadError::Jet(j) => describe(&j),
                    other => other.to_string(),
                })?;
                doc.keep_money_key(password)?;
                doc
            }
            FileKind::Native => Doc::open_native(path, password).map_err(|e| match e {
                StoreError::BadPassword | StoreError::PasswordRequired => BAD_PASSWORD.to_string(),
                other => other.to_string(),
            })?,
        };
        self.set_doc(doc);
        Ok(())
    }

    fn set_doc(&mut self, doc: Doc) {
        let path = doc.path.clone();
        self.doc = Some(doc);
        self.state = views::State::default();
        let dev_nav = std::env::var("MR_NAV").ok();
        self.nav = dev_nav.as_deref().and_then(parse_nav).unwrap_or(Nav::Home);
        if let Some(table) = dev_nav.as_deref().and_then(|s| s.strip_prefix("inspector:")) {
            self.state.inspector.select(table);
        }
        // Developer aid: MR_PERIOD=2026-10 (budget month), MR_BUDGET=1.
        if let Some((y, m)) = std::env::var("MR_PERIOD").ok().and_then(|s| {
            let (y, m) = s.split_once('-')?;
            Some((y.parse().ok()?, m.parse().ok()?))
        }) {
            self.state.budget.set_period(y, m);
        }
        if let Some(id) = std::env::var("MR_BUDGET").ok().and_then(|s| s.parse().ok()) {
            self.state.budget.set_budget(id);
        }
        self.remember(&path);
        self.auto_enter();
        self.reminders =
            self.settings.remind && self.doc.as_ref().is_some_and(|d| !d.stale && !views::reminders::due(d, self.settings.remind_days).is_empty());
    }

    fn remember(&mut self, path: &Path) {
        self.settings.recent.retain(|p| p != path);
        self.settings.recent.insert(0, path.to_path_buf());
        self.settings.recent.truncate(8);
    }

    fn start_dir(&self) -> Option<PathBuf> {
        self.doc
            .as_ref()
            .and_then(|d| d.path.parent().map(Path::to_path_buf))
            .or_else(|| self.settings.recent.first().and_then(|p| p.parent()).map(Path::to_path_buf))
    }

    fn pick_file(&mut self) {
        let mut dlg = rfd::FileDialog::new()
            .set_title(crate::i18n::t("Open a file"))
            .add_filter(crate::i18n::t("MoneyRebuilt and Money files"), &[store::EXTENSION, "mny"])
            .add_filter(crate::i18n::t("MoneyRebuilt files (*.mrb)"), &[store::EXTENSION])
            .add_filter(crate::i18n::t("Money files (*.mny)"), &["mny"])
            .add_filter(crate::i18n::t("All files"), &["*"]);
        if let Some(dir) = self.start_dir() {
            dlg = dlg.set_directory(dir);
        }
        if let Some(path) = dlg.pick_file() {
            self.open_path(path);
        }
    }

    fn save_dialog(&self, title: &str, name: &str) -> Option<PathBuf> {
        let mut dlg =
            rfd::FileDialog::new().set_title(title).set_file_name(name).add_filter(crate::i18n::t("MoneyRebuilt files (*.mrb)"), &[store::EXTENSION]);
        if let Some(dir) = self.start_dir() {
            dlg = dlg.set_directory(dir);
        }
        dlg.save_file().map(|p| if p.extension().is_none() { p.with_extension(store::EXTENSION) } else { p })
    }

    /// Converts the open Money file into a new, editable MoneyRebuilt file.
    fn convert(&mut self) {
        let Some(doc) = &self.doc else { return };
        let stem = doc.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "money".into());
        let Some(target) = self.save_dialog(crate::i18n::t("Save as an editable MoneyRebuilt file"), &format!("{stem}.{}", store::EXTENSION)) else {
            return;
        };
        if target.extension().is_some_and(|e| e.eq_ignore_ascii_case("mny")) {
            self.error = Some(crate::i18n::t("Choose a .mrb name: the Money file itself is never overwritten.").into());
            return;
        }
        let nav = self.nav;
        match doc.convert_to(&target) {
            Ok(new_doc) => {
                let protected = new_doc.is_protected();
                self.set_doc(new_doc);
                self.nav = nav;
                self.toast(if protected {
                    crate::i18n::t("Converted, protected by the Money file's password. Changes are now saved automatically to this file.")
                } else {
                    crate::i18n::t("Converted. Changes are now saved automatically to this file.")
                });
            }
            Err(e) => self.error = Some(crate::trf!("Could not create {}: {e}", target.display())),
        }
    }

    fn create_new(&mut self, lcid: i32) {
        let Some(target) = self.save_dialog(crate::i18n::t("Create a new MoneyRebuilt file"), &format!("My finances.{}", store::EXTENSION)) else {
            return;
        };
        match Doc::create(&target, Book::new_empty(lcid), None) {
            Ok(doc) => {
                self.set_doc(doc);
                self.nav = Nav::Accounts;
                self.state.accounts.open_new();
            }
            Err(e) => self.error = Some(crate::trf!("Could not create {}: {e}", target.display())),
        }
    }

    fn save_as(&mut self) {
        let Some(doc) = &self.doc else { return };
        let stem = doc.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(target) = self.save_dialog(crate::i18n::t("Save a copy as"), &format!("{stem} copy.{}", store::EXTENSION)) else { return };
        let Some(doc) = &mut self.doc else { return };
        match doc.save_as(&target) {
            Ok(()) => {
                self.remember(&target);
                self.toast(crate::i18n::t("Saved. You are now working on the copy."));
            }
            Err(e) => self.error = Some(crate::trf!("Could not save {}: {e}", target.display())),
        }
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn apply_action(&mut self, a: Action) {
        match a {
            Action::Nav(n) => self.nav = n,
            Action::OpenDialog => self.pick_file(),
            Action::OpenPath(p) => self.open_path(p),
            Action::NewFile => self.new_file = true,
            Action::Convert => self.convert(),
            Action::EditMoney => self.edit_money = true,
            Action::Reminders => self.reminders = true,
            Action::Reveal(acct, id) => {
                if let Some(doc) = &self.doc {
                    self.state.register.reveal(doc, acct, id);
                    self.nav = Nav::Register(acct);
                }
            }
            Action::SaveAs => self.save_as(),
            Action::SetPassword => self.set_password = Some(SetPassword::default()),
            Action::Close => {
                self.doc = None; // saves pending changes on drop
                self.nav = Nav::Home;
            }
            Action::Undo => {
                if let Some(label) = self.doc.as_mut().and_then(Doc::undo) {
                    self.toast(crate::trf!("Undone: {label}"));
                }
            }
            Action::Redo => {
                if let Some(label) = self.doc.as_mut().and_then(Doc::redo) {
                    self.toast(crate::trf!("Redone: {label}"));
                }
            }
            Action::Toast(m) => self.toast(m),
            Action::NewAccount => {
                self.nav = Nav::Accounts;
                self.state.accounts.open_new();
            }
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) -> Option<Action> {
        let p = pal(ui);
        let mut action = None;
        ui.horizontal_centered(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("◆").size(20.0).color(p.accent));
            ui.label(RichText::new(crate::i18n::t("MoneyRebuilt")).size(17.0).strong());
            ui.add_space(8.0);
            ui.menu_button(RichText::new(crate::i18n::t("File")).size(14.0), |ui| {
                ui.set_min_width(250.0);
                if ui.button(crate::i18n::t("📄  New file…")).clicked() {
                    action = Some(Action::NewFile);
                }
                if ui.button(crate::i18n::t("📂  Open…")).clicked() {
                    action = Some(Action::OpenDialog);
                }
                if let Some(doc) = &self.doc {
                    ui.separator();
                    if doc.is_money() {
                        if ui.button(crate::i18n::t("✏  Edit this Money file…")).clicked() {
                            action = Some(Action::EditMoney);
                        }
                        if ui.button(crate::i18n::t("⇄  Convert to a MoneyRebuilt file…")).clicked() {
                            action = Some(Action::Convert);
                        }
                    } else if doc.is_money_direct() {
                        if ui.button(crate::i18n::t("⇄  Convert to a MoneyRebuilt file…")).clicked() {
                            action = Some(Action::Convert);
                        }
                    } else {
                        if ui.button(crate::i18n::t("💾  Save a copy as…")).clicked() {
                            action = Some(Action::SaveAs);
                        }
                        let label = if doc.is_protected() {
                            crate::i18n::t("🔒  Change or remove password…")
                        } else {
                            crate::i18n::t("🔒  Set a password…")
                        };
                        if ui.button(label).clicked() {
                            action = Some(Action::SetPassword);
                        }
                    }
                    ui.separator();
                    if ui.button(crate::i18n::t("✖  Close file")).clicked() {
                        action = Some(Action::Close);
                    }
                }
                let recent: Vec<PathBuf> = self.settings.recent.iter().filter(|p| p.exists()).take(6).cloned().collect();
                if !recent.is_empty() {
                    ui.separator();
                    ui.label(widgets::weak(ui, crate::i18n::t("Recent")).size(11.0));
                    for path in recent {
                        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        if ui.button(name).on_hover_text(path.display().to_string()).clicked() {
                            action = Some(Action::OpenPath(path));
                        }
                    }
                }
            });
            if let Some(doc) = &self.doc {
                if doc.editable {
                    let undo = ui.add_enabled(doc.undo_label().is_some(), egui::Button::new("↶").frame(false));
                    if undo.clicked() {
                        action = Some(Action::Undo);
                    }
                    undo.on_hover_text(doc.undo_label().map_or(crate::i18n::t("Nothing to undo").into(), |l| crate::trf!("Undo {l} (Ctrl+Z)")));
                    let redo = ui.add_enabled(doc.redo_label().is_some(), egui::Button::new("↷").frame(false));
                    if redo.clicked() {
                        action = Some(Action::Redo);
                    }
                    redo.on_hover_text(doc.redo_label().map_or(crate::i18n::t("Nothing to redo").into(), |l| crate::trf!("Redo {l} (Ctrl+Y)")));
                }
                ui.add_space(10.0);
                ui.label(widgets::weak(ui, doc.file_name()));
                if doc.is_money() {
                    widgets::pill(ui, "read-only", p.accent_soft, p.accent);
                } else if doc.is_money_direct() {
                    widgets::pill(ui, crate::i18n::t("Money file"), p.accent_soft, p.accent)
                        .on_hover_text(crate::i18n::t("Changes are written into this Money file"));
                } else if doc.is_protected() {
                    widgets::pill(ui, crate::i18n::t("🔒 protected"), p.accent_soft, p.accent);
                }
                if doc.stale {
                    widgets::pill(ui, &crate::trf!("data as of {}", doc.fmt.date(doc.as_of)), p.card_hover, p.warning);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                let icon = if self.settings.dark { "☀" } else { "🌙" };
                if ui.button(icon).on_hover_text(crate::i18n::t("Toggle light/dark theme")).clicked() {
                    self.settings.dark = !self.settings.dark;
                    theme::apply(ui.ctx(), self.settings.dark);
                }
                let other = if crate::i18n::lang() == crate::i18n::Lang::Fr { crate::i18n::Lang::En } else { crate::i18n::Lang::Fr };
                let code = if other == crate::i18n::Lang::Fr { "FR" } else { "EN" };
                if ui.button(code).on_hover_text(format!("{} — {}", crate::i18n::t("Interface language"), other.label())).clicked() {
                    self.set_language(other);
                }
                if let Some(doc) = &self.doc {
                    if doc.save_error.is_some() {
                        widgets::pill(ui, crate::i18n::t("not saved"), p.card_hover, p.negative)
                            .on_hover_text(doc.save_error.clone().unwrap_or_default());
                    } else if doc.editable {
                        let text = if doc.has_unsaved() { crate::i18n::t("saving…") } else { crate::i18n::t("✔ saved") };
                        ui.label(widgets::weak(ui, text).size(11.5));
                    } else {
                        ui.label(widgets::weak(ui, crate::trf!("loaded in {:.0} ms", doc.load_ms)).size(11.5));
                    }
                }
            });
        });
        action
    }

    fn sidebar(&mut self, ui: &mut Ui) -> Option<Action> {
        let p = pal(ui);
        let mut action = None;
        let Some(doc) = &self.doc else { return None };
        ui.add_space(10.0);
        let mut items: Vec<(Nav, &str, &str)> = vec![
            (Nav::Home, "🏠", crate::i18n::t("Overview")),
            (Nav::Accounts, "💳", crate::i18n::t("Accounts")),
            (Nav::Bills, "📅", crate::i18n::t("Bills & deposits")),
            (Nav::Forecast, "🧭", crate::i18n::t("Forecast")),
            (Nav::Search, "🔍", crate::i18n::t("Find & replace")),
            (Nav::Budget, "🎯", crate::i18n::t("Budget")),
            (Nav::Reports, "📊", crate::i18n::t("Reports")),
            (Nav::Categories, "🗂", crate::i18n::t("Categories")),
            (Nav::Payees, "👥", crate::i18n::t("Payees")),
            (Nav::Securities, "📈", crate::i18n::t("Securities")),
            (Nav::Performance, "💹", crate::i18n::t("Performance")),
        ];
        if doc.db.is_some() {
            items.push((Nav::Inspector, "🔬", crate::i18n::t("Data inspector")));
        }
        for (nav, icon, label) in items {
            let selected = self.nav == nav;
            if nav_item(ui, icon, label, selected).clicked() {
                action = Some(Action::Nav(nav));
            }
        }
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(6.0);

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let book = &doc.book;
            let accounts = book.top_level_accounts();
            for group in AccountGroup::ALL {
                let in_group: Vec<_> = accounts.iter().filter(|a| a.kind.group() == group && !a.closed).collect();
                if in_group.is_empty() {
                    continue;
                }
                ui.add_space(4.0);
                ui.label(RichText::new(views::group_name(group).to_uppercase()).size(11.0).color(p.weak).strong());
                for a in in_group {
                    // A cash component's register belongs to its investment account.
                    let selected = self.nav == Nav::Register(a.id) || book.investment_cash(a.id).is_some_and(|c| self.nav == Nav::Register(c));
                    let value = book.account_value(a.id, doc.as_of);
                    let (text, color) = if a.is_watch_list() {
                        (crate::i18n::t("watch list").to_string(), p.weak)
                    } else {
                        (doc.fmt.money(value, doc.sym(a.id)), if value.is_negative() { p.negative } else { p.weak })
                    };
                    let resp = widgets::list_item(ui, &a.name, &text, color, selected);
                    if resp.clicked() {
                        action = Some(Action::Nav(Nav::Register(a.id)));
                    }
                }
            }
            if doc.editable {
                ui.add_space(8.0);
                if ui.add(egui::Button::new(widgets::weak(ui, crate::i18n::t("+ New account"))).frame(false)).clicked() {
                    action = Some(Action::NewAccount);
                }
            }
        });
        action
    }

    fn read_only_banner(&self, ui: &mut Ui) -> Option<Action> {
        let doc = self.doc.as_ref()?;
        if !doc.is_money() {
            return None;
        }
        let p = pal(ui);
        let mut action = None;
        Frame::new().fill(p.accent_soft).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("ℹ").color(p.accent).size(15.0));
                ui.label(
                    RichText::new(crate::i18n::t(
                        "This Money file is open read-only. Edit it in place (Money can keep using it), or convert it into a MoneyRebuilt file.",
                    ))
                    .color(p.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(crate::i18n::t("Convert…")).clicked() {
                        action = Some(Action::Convert);
                    }
                    if forms::primary(ui, crate::i18n::t("Edit this file…")).clicked() {
                        action = Some(Action::EditMoney);
                    }
                });
            });
        });
        ui.add_space(12.0);
        action
    }
}

const BAD_PASSWORD: &str = "Incorrect password — please try again.";

/// Developer aid: `MR_NAV=register:2` (or accounts, bills, forecast, search, budget, reports,
/// categories, payees, securities, performance) selects the initial screen after a file loads.
fn parse_nav(s: &str) -> Option<Nav> {
    let (name, arg) = s.split_once(':').map_or((s, None), |(a, b)| (a, Some(b)));
    Some(match name {
        "home" => Nav::Home,
        "accounts" => Nav::Accounts,
        "register" => Nav::Register(arg?.parse().ok()?),
        "bills" => Nav::Bills,
        "forecast" => Nav::Forecast,
        "search" => Nav::Search,
        "budget" => Nav::Budget,
        "reports" => Nav::Reports,
        "categories" => Nav::Categories,
        "payees" => Nav::Payees,
        "securities" => Nav::Securities,
        "performance" => Nav::Performance,
        "inspector" => Nav::Inspector,
        _ => return None,
    })
}

fn describe(e: &mny_jet::Error) -> String {
    match e {
        mny_jet::Error::NotJet => crate::i18n::t("this is not a Money (.mny) file. Backups (.mbf) must be restored in Money first.").into(),
        other => other.to_string(),
    }
}

fn nav_item(ui: &mut Ui, icon: &str, label: &str, selected: bool) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::click());
    let fill = if selected {
        p.accent_soft
    } else if resp.hovered() {
        p.card_hover
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    if selected {
        let bar = egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 7.0), egui::vec2(3.0, rect.height() - 14.0));
        ui.painter().rect_filled(bar, CornerRadius::same(2), p.accent);
    }
    let color = if selected { p.accent } else { p.text };
    ui.painter().text(rect.left_center() + egui::vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(15.0), color);
    ui.painter().text(rect.left_center() + egui::vec2(40.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), color);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl eframe::App for MoneyApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = pal(ui);

        // Drag & drop a file onto the window.
        let dropped: Option<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| !p.as_os_str().is_empty()));
        if let Some(path) = dropped {
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if matches!(ext.as_str(), "qif" | "ofx" | "qfx") {
                self.import_statement(&path);
            } else {
                self.open_path(path);
            }
        }

        let mut actions: Vec<Action> = Vec::new();

        // Undo / redo, unless a text field is being edited (it has its own).
        let editing_text = ctx.memory(|m| m.focused().is_some());
        if !editing_text && self.doc.as_ref().is_some_and(|d| d.editable) {
            let (undo, redo) = ctx.input_mut(|i| {
                let undo = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Z));
                let redo = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Y))
                    || i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z));
                (undo, redo)
            });
            if undo {
                actions.push(Action::Undo);
            }
            if redo {
                actions.push(Action::Redo);
            }
        }

        egui::Panel::top("top")
            .exact_size(52.0)
            .frame(Frame::new().fill(p.panel).inner_margin(Margin::symmetric(14, 0)).stroke(Stroke::new(1.0, p.border)))
            .show(ui, |ui| {
                if let Some(a) = self.top_bar(ui) {
                    actions.push(a);
                }
            });

        if self.doc.is_some() {
            egui::Panel::left("nav")
                .exact_size(264.0)
                .resizable(false)
                .frame(Frame::new().fill(p.panel).inner_margin(Margin::symmetric(10, 4)).stroke(Stroke::new(1.0, p.border)))
                .show(ui, |ui| {
                    if let Some(a) = self.sidebar(ui) {
                        actions.push(a);
                    }
                });
        }

        egui::CentralPanel::default().frame(Frame::new().fill(p.bg).inner_margin(Margin::same(22))).show(ui, |ui| {
            let save_error = self.doc.as_ref().and_then(|d| d.save_error.clone());
            for (err, dismissable) in [(self.error.clone(), true), (save_error, false)] {
                let Some(err) = err else { continue };
                let close = widgets::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("⚠").color(p.negative).size(16.0));
                        ui.label(RichText::new(err).color(p.negative));
                        dismissable && ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.button(crate::i18n::t("Dismiss")).clicked()).inner
                    })
                    .inner
                })
                .inner;
                if close {
                    self.error = None;
                }
                ui.add_space(12.0);
            }
            if let Some(a) = self.read_only_banner(ui) {
                actions.push(a);
            }
            let a = match &mut self.doc {
                None => views::welcome::show(ui, &self.settings.recent),
                Some(doc) => views::show(ui, doc, self.nav, &mut self.state),
            };
            if let Some(a) = a {
                actions.push(a);
            }
        });

        self.password_modal(&ctx);
        self.set_password_modal(&ctx);
        self.new_file_modal(&ctx);
        self.edit_money_modal(&ctx);
        self.reminders_modal(&ctx, &mut actions);
        self.show_toast(&ctx);

        for a in actions {
            self.apply_action(a);
        }

        // Autosave shortly after the last change.
        if let Some(doc) = &mut self.doc
            && let Some(wait) = doc.tick()
        {
            ctx.request_repaint_after(wait + Duration::from_millis(20));
        }
        self.update_title(&ctx);
        if let Some(shot) = &mut self.devshot {
            shot.tick(&ctx);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "settings", &self.settings);
    }

    fn on_exit(&mut self) {
        if let Some(doc) = &mut self.doc {
            doc.save_now();
        }
    }
}

impl MoneyApp {
    fn update_title(&mut self, ctx: &egui::Context) {
        let title = match &self.doc {
            Some(d) => crate::trf!("{} — MoneyRebuilt", d.file_name()),
            None => crate::i18n::t("MoneyRebuilt").to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((msg, at)) = &self.toast else { return };
        let age = at.elapsed().as_secs_f32();
        if age > 3.5 {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let p = theme::palette(ctx.global_style().visuals.dark_mode);
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -24.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0, p.accent))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| ui.label(RichText::new(msg.as_str()).color(p.text)));
            });
    }

    fn password_modal(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &mut self.prompt else { return };
        let p = theme::palette(ctx.global_style().visuals.dark_mode);
        let mut submit = false;
        let mut cancel = false;
        let name = prompt.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let res = forms::dialog(ctx, "password_modal", crate::i18n::t("🔒 Password required"), 380.0, |ui| {
            let what = if prompt.kind == FileKind::Money {
                crate::i18n::t("Enter the password you set in Money.")
            } else {
                crate::i18n::t("Enter this file's password.")
            };
            ui.label(widgets::weak(ui, crate::trf!("“{name}” is protected. {what}")));
            ui.add_space(10.0);
            let edit = ui
                .add(
                    egui::TextEdit::singleline(&mut prompt.password)
                        .password(true)
                        .hint_text(crate::i18n::t("Password"))
                        .desired_width(f32::INFINITY),
                )
                .accessible_name(crate::i18n::t("Password"));
            if prompt.request_focus {
                edit.request_focus();
                prompt.request_focus = false;
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                submit = true;
            }
            if let Some(e) = &prompt.error {
                ui.add_space(4.0);
                ui.label(RichText::new(e).color(p.negative));
            }
            ui.add_space(6.0);
            ui.label(widgets::weak(ui, crate::i18n::t("The password is only used to decrypt the file in memory; it is never stored.")).size(11.5));
            let (ok, c) = forms::dialog_buttons(ui, crate::i18n::t("Open"));
            submit |= ok;
            cancel |= c;
        });
        if res.dismissed || cancel {
            if let Some(mut pr) = self.prompt.take() {
                wipe(&mut pr.password);
            }
            return;
        }
        if submit {
            let Some(mut pr) = self.prompt.take() else { return };
            let result = self.load(&pr.path.clone(), pr.kind, Some(&pr.password));
            wipe(&mut pr.password);
            if let Err(e) = result {
                if e == BAD_PASSWORD {
                    pr.error = Some(e);
                    pr.request_focus = true;
                    self.prompt = Some(pr);
                } else {
                    self.error = Some(crate::trf!("Could not open {}: {e}", pr.path.display()));
                }
            }
        }
    }

    fn set_password_modal(&mut self, ctx: &egui::Context) {
        let Some(sp) = &mut self.set_password else { return };
        let Some(doc) = &mut self.doc else {
            self.set_password = None;
            return;
        };
        let protected = doc.is_protected();
        let mut close = false;
        let mut done: Option<&'static str> = None;
        let res = forms::dialog(
            ctx,
            "set_password",
            if protected { crate::i18n::t("🔒 Change password") } else { crate::i18n::t("🔒 Protect this file") },
            400.0,
            |ui| {
                ui.label(widgets::weak(
                    ui,
                    crate::i18n::t(
                        "The file is encrypted (AES-256) with a key derived from the password. There is no way to recover a forgotten password.",
                    ),
                ));
                ui.add_space(10.0);
                forms::caption(ui, crate::i18n::t("New password"));
                ui.add(egui::TextEdit::singleline(&mut sp.new).password(true).desired_width(f32::INFINITY))
                    .accessible_name(crate::i18n::t("New password"));
                forms::caption(ui, crate::i18n::t("Confirm"));
                ui.add(egui::TextEdit::singleline(&mut sp.confirm).password(true).desired_width(f32::INFINITY))
                    .accessible_name(crate::i18n::t("Confirm password"));
                forms::error_line(ui, &sp.error);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if protected && forms::danger(ui, crate::i18n::t("Remove password")).clicked() {
                        match doc.set_password(None) {
                            Ok(()) => done = Some(crate::i18n::t("Password removed.")),
                            Err(e) => sp.error = Some(e),
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if forms::primary(ui, crate::i18n::t("Set password")).clicked() {
                            if sp.new.is_empty() {
                                sp.error = Some(crate::i18n::t("Enter a password.").into());
                            } else if sp.new != sp.confirm {
                                sp.error = Some(crate::i18n::t("The two passwords differ.").into());
                            } else {
                                match doc.set_password(Some(&sp.new)) {
                                    Ok(()) => done = Some(crate::i18n::t("Password set. The file is now encrypted.")),
                                    Err(e) => sp.error = Some(e),
                                }
                            }
                        }
                        close |= ui.button(crate::i18n::t("Cancel")).clicked();
                    });
                });
            },
        );
        if (res.dismissed || close || done.is_some())
            && let Some(mut s) = self.set_password.take()
        {
            wipe(&mut s.new);
            wipe(&mut s.confirm);
        }
        if let Some(msg) = done {
            self.toast(msg);
        }
    }

    /// Records the bills set to be entered automatically whose day has come.
    fn auto_enter(&mut self) {
        let Some(doc) = &mut self.doc else { return };
        let today = doc.as_of;
        let pending = doc.book.scheduled().iter().any(|s| {
            s.auto_enter.is_some_and(|n| s.due_by(today.checked_add_days(chrono::Days::new(u64::from(n))).unwrap_or(chrono::NaiveDate::MAX)))
        });
        if !doc.editable || !pending {
            return;
        }
        match doc.apply(crate::i18n::t("automatic bill entries"), |b| b.auto_enter_due(today).map(|v| Outcome::Id(v.len() as i32))) {
            Ok(Outcome::Id(1)) => self.toast(crate::i18n::t("1 scheduled transaction was entered automatically.")),
            Ok(Outcome::Id(n)) => self.toast(crate::trf!("{} scheduled transactions were entered automatically.", n)),
            Ok(_) => {}
            Err(e) => self.error = Some(e),
        }
    }

    fn reminders_modal(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if !self.reminders {
            return;
        }
        let Some(doc) = &mut self.doc else {
            self.reminders = false;
            return;
        };
        let settings = views::reminders::Settings { enabled: &mut self.settings.remind, days: &mut self.settings.remind_days };
        let (open, action) = views::reminders::dialog(ctx, doc, settings);
        self.reminders = open;
        actions.extend(action);
    }

    fn edit_money_modal(&mut self, ctx: &egui::Context) {
        if !self.edit_money {
            return;
        }
        let mut go = false;
        let mut cancel = false;
        let name = self.doc.as_ref().map(|d| d.file_name()).unwrap_or_default();
        let res = forms::dialog(ctx, "edit_money", crate::i18n::t("✏ Edit this Money file"), 460.0, |ui| {
            ui.label(crate::trf!("Your changes will be written into “{name}”, so Money sees them the next time it opens the file."));
            ui.add_space(6.0);
            for line in [
                crate::i18n::t("A dated copy of the file is kept in its backups folder before the first change."),
                crate::i18n::t("Close Money first, and don't use both programs on the file at the same time."),
                crate::i18n::t("Every save is read back and checked before the file is replaced."),
            ] {
                ui.label(widgets::weak(ui, crate::trf!("•  {line}")));
            }
            let (ok, c) = forms::dialog_buttons(ui, crate::i18n::t("Edit the file"));
            go = ok;
            cancel = c;
        });
        if res.dismissed || cancel {
            self.edit_money = false;
        }
        if go {
            self.edit_money = false;
            let Some(doc) = &mut self.doc else { return };
            match doc.enable_money_editing() {
                Ok(()) => {
                    let backup = doc.backup.as_ref().and_then(|b| b.parent()).map(|d| d.display().to_string()).unwrap_or_default();
                    self.toast(crate::trf!("Editing the Money file. Backup saved in {backup}."));
                    self.auto_enter();
                }
                Err(e) => self.error = Some(e),
            }
        }
    }

    fn new_file_modal(&mut self, ctx: &egui::Context) {
        if !self.new_file {
            return;
        }
        let mut lcid = self.settings.new_lcid;
        let mut create = false;
        let mut cancel = false;
        let res = forms::dialog(ctx, "new_file", crate::i18n::t("📄 New file"), 400.0, |ui| {
            ui.label(widgets::weak(
                ui,
                crate::i18n::t("Starts with a set of everyday categories in the chosen language, and its currency as the default."),
            ));
            ui.add_space(10.0);
            forms::caption(ui, crate::i18n::t("Language and region"));
            forms::combo(
                ui,
                "new_lcid",
                crate::i18n::t("Language and region"),
                LANGUAGES.iter().find(|l| l.0 == lcid).map_or("?", |l| l.1),
                300.0,
                |ui| {
                    for (id, name) in LANGUAGES {
                        ui.selectable_value(&mut lcid, id, name);
                    }
                },
            );
            let (ok, c) = forms::dialog_buttons(ui, crate::i18n::t("Choose location…"));
            create = ok;
            cancel = c;
        });
        self.settings.new_lcid = lcid;
        if res.dismissed || cancel {
            self.new_file = false;
        }
        if create {
            self.new_file = false;
            self.create_new(lcid);
        }
    }
}

/// Overwrites a password buffer before dropping it.
fn wipe(s: &mut String) {
    let n = s.len();
    s.clear();
    s.extend(std::iter::repeat_n('\0', n));
    s.clear();
}
