//! Form inputs: dates with a calendar, searchable pickers (categories,
//! accounts), payee autocomplete, and a modal dialog frame.

use std::hash::Hash;

use chrono::{Datelike, Duration, Local, NaiveDate};
use eframe::egui::{self, Align, Id, Key, Layout, Modifiers, PopupCloseBehavior, Response, RichText, SetOpenCommand, Ui};
use mny_model::report::PeriodPreset;
use mny_model::{Account, AccountId, AccountKind, Book, CategoryId, CategoryKind, Target};

use crate::fmt::Fmt;
use crate::theme::pal;
use crate::widgets::weak;

/// Lower-cases and strips accents, for forgiving search.
pub fn fold(s: &str) -> String {
    mny_model::search::fold(s)
}

/// Field caption above an input.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(weak(ui, text).size(11.5));
}

/// A button filled with the accent colour.
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    let p = pal(ui);
    ui.add(egui::Button::new(RichText::new(text).strong().color(p.accent)).fill(p.accent_soft).min_size(egui::vec2(76.0, 26.0)))
}

/// A button for destructive actions.
pub fn danger(ui: &mut Ui, text: &str) -> Response {
    let p = pal(ui);
    ui.add(egui::Button::new(RichText::new(text).color(p.negative)).min_size(egui::vec2(0.0, 26.0)))
}

// ---- dates -----------------------------------------------------------------

/// A date field in the locale's format, with a calendar popup. While it has
/// focus, ↑/↓ (or typing + / −) move by one day. `name` is its accessible
/// name (the visible caption). Returns true on change.
pub fn date_edit(ui: &mut Ui, id_salt: impl Hash + std::fmt::Debug, name: &str, date: &mut NaiveDate, fmt: &Fmt) -> bool {
    let id = ui.make_persistent_id(id_salt);
    let te_id = id.with("text");
    let mut changed = false;
    let focused = ui.memory(|m| m.has_focus(te_id));
    if focused {
        let (up, down) = ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown)));
        if up {
            *date += Duration::days(1);
            changed = true;
        }
        if down {
            *date -= Duration::days(1);
            changed = true;
        }
    }
    let mut text = if focused && !changed { ui.data(|d| d.get_temp::<String>(te_id)).unwrap_or_else(|| fmt.date(*date)) } else { fmt.date(*date) };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let resp = ui.add(egui::TextEdit::singleline(&mut text).id(te_id).desired_width(96.0).hint_text(fmt.date_hint())).accessible_name(name);
        if resp.changed() {
            let base = fmt.date(*date);
            if text == crate::trf!("{base}+") || text == crate::trf!("{base}=") {
                *date += Duration::days(1);
                text = fmt.date(*date);
                changed = true;
            } else if text == crate::trf!("{base}-") {
                *date -= Duration::days(1);
                text = fmt.date(*date);
                changed = true;
            } else if let Some(d) = fmt.parse_date(&text, *date)
                && d != *date
            {
                *date = d;
                changed = true;
            }
        }
        if resp.lost_focus() {
            text = fmt.date(*date);
        }
        ui.data_mut(|d| d.insert_temp(te_id, text.clone()));
        let btn = ui.add(egui::Button::new("📅").frame(false)).on_hover_text(crate::i18n::t("Pick a date"));
        egui::Popup::from_toggle_button_response(&btn).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            if let Some(d) = calendar(ui, id.with("cal"), *date, fmt) {
                *date = d;
                changed = true;
                ui.close();
            }
        });
    });
    changed
}

fn calendar(ui: &mut Ui, id: Id, selected: NaiveDate, fmt: &Fmt) -> Option<NaiveDate> {
    let p = pal(ui);
    // Shown month, reset whenever the selected date changes.
    let (mut y, mut m) = match ui.data(|d| d.get_temp::<(NaiveDate, i32, u32)>(id)) {
        Some((sel, y, m)) if sel == selected => (y, m),
        _ => (selected.year(), selected.month()),
    };
    let mut picked = None;
    ui.set_width(236.0);
    ui.horizontal(|ui| {
        if ui.small_button("◀").clicked() {
            (y, m) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("▶").clicked() {
                (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            }
            ui.centered_and_justified(|ui| ui.label(RichText::new(fmt.month_year(y, m)).strong()));
        });
    });
    ui.add_space(4.0);
    let first = NaiveDate::from_ymd_opt(y, m, 1).expect("valid month");
    let offset = first.weekday().num_days_from_monday() as i64;
    let today = Local::now().date_naive();
    egui::Grid::new(id.with("grid")).num_columns(7).spacing([2.0, 2.0]).min_col_width(30.0).show(ui, |ui| {
        for d in [
            crate::i18n::t("Mo"),
            crate::i18n::t("Tu"),
            crate::i18n::t("We"),
            crate::i18n::t("Th"),
            crate::i18n::t("Fr"),
            crate::i18n::t("Sa"),
            crate::i18n::t("Su"),
        ] {
            ui.centered_and_justified(|ui| ui.label(weak(ui, d).size(11.0)));
        }
        ui.end_row();
        let start = first - Duration::days(offset);
        for week in 0..6 {
            for wd in 0..7 {
                let d = start + Duration::days(week * 7 + wd);
                let mut text = RichText::new(d.day().to_string()).size(12.5);
                if d.month() != m {
                    text = text.color(p.weak.gamma_multiply(0.6));
                } else if d == today {
                    text = text.color(p.accent).strong();
                }
                if ui.add_sized([30.0, 22.0], egui::Button::selectable(d == selected, text)).clicked() {
                    picked = Some(d);
                }
            }
            ui.end_row();
        }
    });
    ui.add_space(2.0);
    if ui.small_button(crate::i18n::t("Today")).clicked() {
        picked = Some(today);
    }
    ui.data_mut(|d| d.insert_temp(id, (selected, y, m)));
    picked
}

// ---- searchable picker -----------------------------------------------------

/// One entry of a [`picker`].
pub struct Choice<T> {
    pub value: T,
    /// Displayed text.
    pub label: String,
    /// Text matched by the search box (e.g. a full category path).
    pub search: String,
    /// Indentation level.
    pub depth: usize,
    /// Section heading shown before this entry (when not searching).
    pub heading: Option<&'static str>,
}

impl<T> Choice<T> {
    pub fn new(value: T, label: impl Into<String>) -> Self {
        let label = label.into();
        Choice { value, search: fold(&label), label, depth: 0, heading: None }
    }
}

/// A combo box with a search field, named `name` for accessibility. Returns
/// the picked value.
pub fn picker<T: Clone>(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    name: &str,
    selected_text: &str,
    choices: &[Choice<T>],
    width: f32,
) -> Option<T> {
    let id = ui.make_persistent_id(id_salt);
    let search_id = id.with("search");
    let mut picked = None;
    let shown = egui::ComboBox::from_id_salt(id)
        .selected_text(selected_text)
        .width(width)
        .height(320.0)
        .truncate()
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let (mut query, mut hl, was_open) = ui.data(|d| d.get_temp::<(String, usize, bool)>(search_id)).unwrap_or_default();
            let edit = ui
                .add(egui::TextEdit::singleline(&mut query).hint_text(crate::i18n::t("🔍 Type to search")).desired_width(f32::INFINITY))
                .accessible_name(crate::trf!("Search {}", name.to_lowercase()));
            if !was_open {
                edit.request_focus();
                query.clear();
                hl = 0;
            }
            if edit.changed() {
                hl = 0;
            }
            let needle = fold(query.trim());
            let visible: Vec<usize> = (0..choices.len()).filter(|&i| needle.is_empty() || choices[i].search.contains(&needle)).collect();
            let (down, up) = ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp)));
            if down {
                hl = (hl + 1).min(visible.len().saturating_sub(1));
            }
            if up {
                hl = hl.saturating_sub(1);
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter {
                picked = visible.get(hl).map(|&i| choices[i].value.clone());
            }
            ui.separator();
            egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
                if visible.is_empty() {
                    ui.label(weak(ui, crate::i18n::t("No match")));
                }
                for (pos, &i) in visible.iter().enumerate() {
                    let c = &choices[i];
                    if needle.is_empty()
                        && let Some(h) = c.heading
                    {
                        ui.add_space(4.0);
                        ui.label(weak(ui, h).size(11.0).strong());
                    }
                    let resp = ui
                        .horizontal(|ui| {
                            ui.add_space(c.depth as f32 * 14.0);
                            let text = if c.depth == 0 && c.heading.is_none() { RichText::new(&c.label).strong() } else { RichText::new(&c.label) };
                            ui.add(egui::Button::selectable(pos == hl, text).min_size(egui::vec2(ui.available_width(), 0.0)))
                        })
                        .inner;
                    if (down || up) && pos == hl {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        picked = Some(c.value.clone());
                    }
                }
            });
            if picked.is_some() {
                ui.close();
            }
            ui.data_mut(|d| d.insert_temp(search_id, (query, hl, picked.is_none())));
        });
    let _ = shown.response.accessible_name(name);
    if shown.inner.is_none() {
        ui.data_mut(|d| d.remove::<(String, usize, bool)>(search_id));
    }
    picked
}

/// Categories (and optionally transfer accounts) for a [`picker`].
pub fn target_choices(book: &Book, transfers_from: Option<AccountId>, kind: Option<CategoryKind>) -> Vec<Choice<Target>> {
    let mut out = vec![Choice::new(Target::None, crate::i18n::t("(none)"))];
    let mut last_kind = None;
    for (c, depth) in book.category_tree(kind) {
        let heading = (last_kind != Some(c.kind)).then_some(if c.kind == CategoryKind::Expense { "EXPENSES" } else { "INCOME" });
        last_kind = Some(c.kind);
        if c.hidden {
            continue;
        }
        out.push(Choice { value: Target::Category(c.id), label: c.name.clone(), search: fold(&book.category_path(c.id)), depth, heading });
    }
    if let Some(from) = transfers_from {
        let mut first = true;
        for a in transfer_accounts(book, from) {
            out.push(Choice {
                value: Target::Transfer(a.id),
                label: crate::trf!("→ {}", a.name),
                search: fold(&crate::trf!("transfer virement {}", a.name)),
                depth: 0,
                heading: first.then_some(crate::i18n::t("TRANSFER TO / FROM")),
            });
            first = false;
        }
    }
    out
}

/// Accounts a transfer from `from` can go to: open, holding money, not
/// `from` itself (investment accounts are reached through their cash).
pub fn transfer_accounts(book: &Book, from: AccountId) -> Vec<&Account> {
    let mut v: Vec<&Account> = book.accounts.iter().filter(|a| a.id != from && !a.closed && a.kind != AccountKind::Investment).collect();
    v.sort_by_key(|a| (a.kind.group(), a.name.to_lowercase()));
    v
}

/// Display text of a target.
pub fn target_label(book: &Book, t: &Target) -> String {
    match t {
        Target::None => crate::i18n::t("(none)").into(),
        Target::Category(c) => book.category_path(*c),
        Target::Transfer(a) => crate::trf!("→ {}", book.account(*a).map_or("?", |a| a.name.as_str())),
    }
}

/// Category picker for budgets and reports (no transfers, no "none").
pub fn category_choices(book: &Book, kind: Option<CategoryKind>) -> Vec<Choice<CategoryId>> {
    target_choices(book, None, kind)
        .into_iter()
        .filter_map(|c| match c.value {
            Target::Category(id) => Some(Choice { value: id, label: c.label, search: c.search, depth: c.depth, heading: c.heading }),
            _ => None,
        })
        .collect()
}

/// Simple account combo box, named `name` for accessibility.
pub fn account_combo(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    name: &str,
    book: &Book,
    value: &mut AccountId,
    accounts: &[&Account],
    width: f32,
) -> bool {
    let mut changed = false;
    let text = book.account(*value).map_or(crate::i18n::t("Choose…").to_string(), |a| a.name.clone());
    let r = egui::ComboBox::from_id_salt(id_salt).selected_text(text).width(width).truncate().show_ui(ui, |ui| {
        for a in accounts {
            if ui.selectable_label(*value == a.id, &a.name).clicked() {
                *value = a.id;
                changed = true;
            }
        }
    });
    let _ = r.response.accessible_name(name);
    changed
}

/// A combo box named `name` for accessibility.
pub fn combo<R>(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    name: &str,
    selected: impl Into<egui::WidgetText>,
    width: f32,
    body: impl FnOnce(&mut Ui) -> R,
) {
    let r = egui::ComboBox::from_id_salt(id_salt).selected_text(selected).width(width).truncate().show_ui(ui, body);
    let _ = r.response.accessible_name(name);
}

/// The label of a date preset, the same on every screen.
pub fn preset_label(p: PeriodPreset) -> &'static str {
    match p {
        PeriodPreset::ThisMonth => crate::i18n::t("This month"),
        PeriodPreset::LastMonth => crate::i18n::t("Last month"),
        PeriodPreset::ThisYear => crate::i18n::t("This year"),
        PeriodPreset::YearToDate => crate::i18n::t("Year to date"),
        PeriodPreset::LastYear => crate::i18n::t("Last year"),
        PeriodPreset::Last12Months => crate::i18n::t("Last 12 months"),
        PeriodPreset::AllDates => crate::i18n::t("All dates"),
    }
}

// ---- payee autocomplete ------------------------------------------------------

/// Known payees matching `text`: prefix matches first (shortest first), then
/// the others containing it; at most 8.
fn payee_matches<'b>(book: &'b Book, text: &str) -> Vec<&'b str> {
    let needle = fold(text.trim());
    if needle.is_empty() {
        return Vec::new();
    }
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for p in book.payees.iter().filter(|p| !p.hidden) {
        let f = fold(&p.name);
        if f.starts_with(&needle) {
            starts.push(p.name.as_str());
        } else if f.contains(&needle) {
            contains.push(p.name.as_str());
        }
    }
    starts.sort_by_key(|s| s.len());
    starts.extend(contains);
    starts.truncate(8);
    starts
}

/// A payee field suggesting known payees. Returns the field's response and
/// the name picked from the suggestions, if any (to auto-fill the rest).
pub fn payee_edit(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    name: &str,
    book: &Book,
    text: &mut String,
    width: f32,
    hint: &str,
) -> (Response, Option<String>) {
    let id = ui.make_persistent_id(id_salt);
    let te_id = id.with("text");
    let pop_id = id.with("popup");
    let state_id = id.with("hl");
    let open = egui::Popup::is_id_open(ui.ctx(), pop_id);
    let focused = ui.memory(|m| m.has_focus(te_id));
    let mut matches = if focused || open { payee_matches(book, text) } else { Vec::new() };
    let mut hl: usize = ui.data(|d| d.get_temp(state_id)).unwrap_or(0).min(matches.len().saturating_sub(1));
    let mut picked: Option<String> = None;
    let mut cmd: Option<SetOpenCommand> = None;
    if focused && open && !matches.is_empty() {
        let (down, up, enter, tab, esc) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.key_pressed(Key::Tab),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if down {
            hl = (hl + 1).min(matches.len() - 1);
        }
        if up {
            hl = hl.saturating_sub(1);
        }
        if enter || tab {
            picked = Some(matches[hl].to_string());
        }
        if esc {
            cmd = Some(SetOpenCommand::Bool(false));
        }
    }
    let resp = ui.add(egui::TextEdit::singleline(text).id(te_id).desired_width(width).hint_text(hint)).accessible_name(name);
    if resp.changed() {
        hl = 0;
        matches = payee_matches(book, text);
        let exact_only = matches.len() == 1 && fold(matches[0]) == fold(text.trim());
        cmd = Some(SetOpenCommand::Bool(!matches.is_empty() && !exact_only));
    }
    if let Some(name) = &picked {
        *text = name.clone();
        cmd = Some(SetOpenCommand::Bool(false));
    }
    if resp.lost_focus() && !resp.hovered() && open && ui.input(|i| i.key_pressed(Key::Tab)) {
        cmd = Some(SetOpenCommand::Bool(false));
    }
    let shown = egui::Popup::from_response(&resp)
        .id(pop_id)
        .open_memory(cmd)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .width(width.max(200.0))
        .show(|ui| {
            let mut clicked = None;
            for (i, m) in matches.iter().enumerate() {
                if ui.add(egui::Button::selectable(i == hl, *m).min_size(egui::vec2(ui.available_width(), 0.0))).clicked() {
                    clicked = Some(m.to_string());
                }
            }
            if clicked.is_some() {
                ui.close();
            }
            clicked
        });
    if let Some(name) = shown.and_then(|r| r.inner) {
        *text = name.clone();
        picked = Some(name);
        resp.request_focus();
    }
    ui.data_mut(|d| d.insert_temp(state_id, hl));
    (resp, picked)
}

// ---- dialogs ---------------------------------------------------------------

/// What the user did with a [`dialog`].
pub struct DialogResult {
    /// Escape or a click outside.
    pub dismissed: bool,
}

/// A modal dialog with a title.
pub fn dialog(ctx: &egui::Context, id: impl Hash + std::fmt::Debug, title: &str, width: f32, body: impl FnOnce(&mut Ui)) -> DialogResult {
    let resp = egui::Modal::new(Id::unique(id)).show(ctx, |ui| {
        ui.set_width(width);
        ui.label(RichText::new(title).size(18.0).strong());
        ui.add_space(10.0);
        body(ui)
    });
    DialogResult { dismissed: resp.should_close() }
}

/// "Cancel" and a primary button, right-aligned. Returns (ok, cancel).
pub fn dialog_buttons(ui: &mut Ui, ok_text: &str) -> (bool, bool) {
    ui.add_space(12.0);
    let mut ok = false;
    let mut cancel = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ok = primary(ui, ok_text).clicked();
        cancel = ui.button(crate::i18n::t("Cancel")).clicked();
    });
    (ok, cancel)
}

/// Error line in a form.
pub fn error_line(ui: &mut Ui, error: &Option<String>) {
    if let Some(e) = error {
        ui.add_space(4.0);
        ui.label(RichText::new(crate::trf!("⚠ {e}")).color(pal(ui).negative));
    }
}
