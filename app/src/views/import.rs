//! Bank statement import (with a preview) and register export.

use eframe::egui::{self, Align, Layout, RichText};
use mny_model::AccountId;
use mny_model::exchange::{self, DateOrder, ImportRow};

use crate::app::{Doc, Outcome};
use crate::forms;
use crate::theme;
use crate::widgets::{money_rich, weak};

pub struct ImportDialog {
    file: String,
    rows: Vec<ImportRow>,
    error: Option<String>,
}

fn date_order(doc: &Doc) -> DateOrder {
    if doc.fmt.day_first() { DateOrder::DayMonth } else { DateOrder::MonthDay }
}

/// Text of a statement file: UTF-8, or Windows-1252 (common in bank exports).
pub fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes
            .iter()
            .map(|&b| match b {
                0x80 => '€',
                0x8C => 'Œ',
                0x9C => 'œ',
                0x92 => '’',
                0x96 => '–',
                0x97 => '—',
                b => b as char,
            })
            .collect(),
    }
}

/// Asks for a statement file and prepares the preview.
pub fn pick(doc: &Doc, acct: AccountId) -> Result<Option<ImportDialog>, String> {
    let Some(path) = rfd::FileDialog::new()
        .set_title(crate::i18n::t("Import a bank statement"))
        .add_filter(crate::i18n::t("Bank statements (QIF, OFX, QFX)"), &["qif", "ofx", "qfx"])
        .add_filter(crate::i18n::t("All files"), &["*"])
        .pick_file()
    else {
        return Ok(None);
    };
    let file = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = std::fs::read(&path).map_err(|e| crate::trf!("Could not read {file}: {e}"))?;
    Ok(Some(prepare(doc, acct, &file, &decode(&bytes))?))
}

/// Parses a statement's text and matches it with the register.
pub fn prepare(doc: &Doc, acct: AccountId, file: &str, text: &str) -> Result<ImportDialog, String> {
    let items = exchange::parse(text, date_order(doc)).map_err(|e| crate::trf!("Could not read {file}: {e}"))?;
    if items.is_empty() {
        return Err(crate::trf!("{file} contains no transactions."));
    }
    Ok(ImportDialog { file: file.to_string(), rows: doc.book.import_preview(acct, items), error: None })
}

/// Draws the preview. Returns `Some(message)` when it is done (imported or
/// cancelled), `None` while still open.
pub fn dialog(ctx: &egui::Context, doc: &mut Doc, acct: AccountId, d: &mut ImportDialog) -> Option<Option<String>> {
    let mut import = false;
    let mut cancel = false;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = theme::palette(ctx.global_style().visuals.dark_mode);
        let sym = doc.sym(acct);
        let dups = d.rows.iter().filter(|r| r.duplicate.is_some()).count();
        let res =
            forms::dialog(ctx, "import_dialog", &crate::trf!("Import “{}”", d.file), 820.0, |ui| {
                let into = book.account(acct).map_or("?", |a| a.name.as_str());
                let mut info = crate::trf!("{} entries for “{into}”.", d.rows.len());
                if dups > 0 {
                    info.push_str(&crate::trf!(" {dups} look like transactions already in the register and are unticked."));
                }
                ui.label(weak(ui, info));
                ui.add_space(8.0);
                let choices = forms::target_choices(book, Some(acct), None);
                egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                    egui::Grid::new("import_rows").num_columns(6).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                        for h in ["", crate::i18n::t("Date"), crate::i18n::t("Payee"), crate::i18n::t("Category"), crate::i18n::t("Amount"), ""] {
                            ui.label(weak(ui, h).size(11.5));
                        }
                        ui.end_row();
                        for (i, r) in d.rows.iter_mut().enumerate() {
                            let date = r.item.date.map(|x| fmt.date(x)).unwrap_or_default();
                            let payee = if r.item.payee.is_empty() { r.item.memo.clone() } else { r.item.payee.clone() };
                            ui.checkbox(&mut r.include, "").accessible_name(crate::trf!("Import {date} {payee}"));
                            ui.label(&date);
                            ui.allocate_ui_with_layout(egui::vec2(230.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_min_width(230.0);
                                ui.add(egui::Label::new(&payee).truncate());
                            });
                            if r.item.splits.is_empty() {
                                if let Some(t) = forms::picker(
                                    ui,
                                    ("imp_cat", i),
                                    &crate::trf!("Category for {payee}"),
                                    &forms::target_label(book, &r.target),
                                    &choices,
                                    240.0,
                                ) {
                                    r.target = t;
                                }
                            } else {
                                ui.label(RichText::new(crate::trf!("Split into {} lines", r.item.splits.len())).italics());
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(money_rich(p, fmt, r.item.amount, sym)));
                            match r.duplicate.and_then(|id| book.txn(id)) {
                                Some(t) => {
                                    ui.label(RichText::new(crate::i18n::t("already entered?")).size(11.5).color(p.warning))
                                        .on_hover_text(crate::trf!("Same amount on {} ({})", fmt.date(t.date), book.payee_name(t.payee)));
                                }
                                None => {
                                    ui.label("");
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
                forms::error_line(ui, &d.error);
                ui.add_space(10.0);
                let n = d.rows.iter().filter(|r| r.include).count();
                ui.horizontal(|ui| {
                    if ui.small_button(crate::i18n::t("Tick all")).clicked() {
                        d.rows.iter_mut().for_each(|r| r.include = true);
                    }
                    if ui.small_button(crate::i18n::t("Untick all")).clicked() {
                        d.rows.iter_mut().for_each(|r| r.include = false);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        import =
                            ui.add_enabled(n > 0, egui::Button::new(RichText::new(crate::trf!("Import {n}")).strong()).fill(p.accent_soft)).clicked();
                        cancel = ui.button(crate::i18n::t("Cancel")).clicked();
                    });
                });
            });
        cancel |= res.dismissed;
    }
    if cancel {
        return Some(None);
    }
    if !import {
        return None;
    }
    let rows = d.rows.clone();
    match doc.apply(crate::i18n::t("import statement"), |b| b.import(acct, &rows).map(|n| Outcome::Id(n as i32))) {
        Ok(Outcome::Id(n)) => Some(Some(crate::trf!("{n} transactions imported — Ctrl+Z to undo."))),
        Ok(_) => Some(None),
        Err(e) => {
            d.error = Some(e);
            None
        }
    }
}

/// Saves one register as CSV or QIF. Returns a message for the user.
pub fn export(doc: &Doc, acct: AccountId) -> Option<String> {
    let name = doc.book.account(acct).map_or("register".to_string(), |a| a.name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "-"));
    let mut dlg = rfd::FileDialog::new()
        .set_title(crate::i18n::t("Export the register"))
        .set_file_name(format!("{name}.csv"))
        .add_filter(crate::i18n::t("CSV for spreadsheets"), &["csv"])
        .add_filter("QIF", &["qif"]);
    if let Some(dir) = doc.path.parent() {
        dlg = dlg.set_directory(dir);
    }
    let path = dlg.save_file()?;
    let qif = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("qif"));
    let data = if qif {
        exchange::export_qif(&doc.book, acct, date_order(doc)).into_bytes()
    } else {
        // With a BOM so spreadsheet programs detect UTF-8.
        let mut v = b"\xEF\xBB\xBF".to_vec();
        v.extend(exchange::export_csv(&doc.book, &[acct], None, doc.fmt.decimal()).into_bytes());
        v
    };
    Some(match std::fs::write(&path, data) {
        Ok(()) => crate::trf!("Exported to {}", path.display()),
        Err(e) => crate::trf!("Could not write {}: {e}", path.display()),
    })
}
