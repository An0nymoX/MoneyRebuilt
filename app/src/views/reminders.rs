//! Bill reminders: what is overdue or due soon, shown when a file opens (as
//! Money's bill reminders), with one-click recording.

use chrono::{Duration, NaiveDate};
use eframe::egui::{self, Align, Layout, RichText};
use mny_model::Scheduled;

use crate::app::{Action, Doc, Outcome};
use crate::forms;
use crate::theme::pal;
use crate::views::Nav;
use crate::widgets::{money_rich, weak};

/// How far ahead reminders look, in days.
pub const DAYS: [u32; 5] = [1, 3, 7, 14, 30];

fn days_label(n: u32) -> String {
    if n == 1 { crate::i18n::t("1 day ahead").into() } else { crate::trf!("{} days ahead", n) }
}

/// Last day reminders cover.
fn horizon(doc: &Doc, days: u32) -> NaiveDate {
    doc.as_of + Duration::days(i64::from(days))
}

/// Series overdue or due within `days` of the document's date.
pub fn due(doc: &Doc, days: u32) -> Vec<&Scheduled> {
    let last = horizon(doc, days);
    doc.book.scheduled().iter().filter(|s| s.due_by(last)).collect()
}

/// The reminder settings the dialog changes.
pub struct Settings<'a> {
    pub enabled: &'a mut bool,
    pub days: &'a mut u32,
}

enum Cmd {
    Record(i32),
    Skip(i32),
}

/// Shows the dialog. Returns whether it stays open, and an action.
pub fn dialog(ctx: &egui::Context, doc: &mut Doc, settings: Settings<'_>) -> (bool, Option<Action>) {
    let mut open = true;
    let mut action = None;
    let mut cmd = None;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let rows = due(doc, *settings.days);
        let res = forms::dialog(ctx, "reminders", crate::i18n::t("🔔 Bills due"), 680.0, |ui| {
            let p = pal(ui);
            if rows.is_empty() {
                ui.label(RichText::new(crate::i18n::t("Nothing is due. You're up to date.")).color(p.positive));
            } else {
                ui.label(weak(ui, crate::trf!("Overdue, or due by {}.", fmt.date(horizon(doc, *settings.days)))));
                ui.add_space(6.0);
                egui::Grid::new("reminders_grid").num_columns(5).striped(true).spacing([18.0, 8.0]).show(ui, |ui| {
                    for s in &rows {
                        let t = &s.template;
                        let next = s.next_date.unwrap_or(doc.as_of);
                        if next < doc.as_of {
                            ui.label(RichText::new(crate::trf!("{} · overdue", fmt.date(next))).color(p.warning));
                        } else {
                            ui.label(fmt.date(next));
                        }
                        ui.label(RichText::new(book.payee_name(t.payee)).strong());
                        ui.label(weak(ui, book.account(t.account).map_or("?", |a| a.name.as_str())));
                        ui.label(money_rich(p, fmt, t.amount, doc.sym(t.account)));
                        if doc.editable {
                            ui.horizontal(|ui| {
                                let verb = if t.amount.is_negative() { crate::i18n::t("Pay") } else { crate::i18n::t("Receive") };
                                if ui
                                    .small_button(crate::trf!("✔ {verb}"))
                                    .on_hover_text(crate::i18n::t("Record it in the register as scheduled"))
                                    .clicked()
                                {
                                    cmd = Some(Cmd::Record(s.id));
                                }
                                if ui
                                    .small_button(crate::i18n::t("Skip"))
                                    .on_hover_text(crate::i18n::t("Skip this occurrence without recording it"))
                                    .clicked()
                                {
                                    cmd = Some(Cmd::Skip(s.id));
                                }
                            });
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
            }
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.checkbox(settings.enabled, crate::i18n::t("Show when a file opens"));
                forms::combo(ui, "reminder_days", crate::i18n::t("Remind me"), days_label(*settings.days), 130.0, |ui| {
                    for n in DAYS {
                        ui.selectable_value(settings.days, n, days_label(n));
                    }
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.link(crate::i18n::t("Open Bills & deposits")).clicked() {
                    action = Some(Action::Nav(Nav::Bills));
                    open = false;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if forms::primary(ui, crate::i18n::t("Close")).clicked() {
                        open = false;
                    }
                });
            });
        });
        if res.dismissed {
            open = false;
        }
    }
    let result = match cmd {
        Some(Cmd::Record(id)) => doc.apply(crate::i18n::t("record bill"), |b| {
            let input = b.next_occurrence_input(id)?;
            b.record_occurrence(id, &input).map(Outcome::Txn)
        }),
        Some(Cmd::Skip(id)) => doc.apply(crate::i18n::t("skip occurrence"), |b| b.skip_occurrence(id).map(|_| Outcome::Done)),
        None => Ok(Outcome::Done),
    };
    if let Err(e) = result {
        action = Some(Action::Toast(e));
    }
    (open, action)
}
