//! Scheduled bills and deposits: list, record or skip the next occurrence,
//! create and edit series.

use chrono::{Duration, NaiveDate};
use eframe::egui::{self, Align, Layout, RichText, Ui};
use mny_model::{Amount, Frequency, ScheduleEnd, ScheduleInput, Scheduled};

use crate::app::{Action, Doc, Outcome};
use crate::forms;
use crate::theme::pal;
use crate::views::txn_form::{self, FormAction, TxnForm};
use crate::views::{Nav, header, weak_text};
use crate::widgets::{card, money_rich, section_title, stat_tile, weak};

#[derive(Default)]
pub struct BillsState {
    dialog: Option<SeriesDialog>,
    record: Option<RecordDialog>,
}

/// Frequencies offered when creating a series: (label, code, multiplier).
/// Money's bill wizard offers, in this order: once, daily, weekly, every 2
/// weeks, twice a month, every 4 weeks, monthly, every 2 months, quarterly,
/// every 4 months, every 6 months, yearly, every 2 years (rcmpbllwzrd.dll).
/// All but "twice a month" are a unit with a multiplier (`frq`, `cFrqInst`).
const FREQUENCIES: [(&str, i32, f64); 12] = [
    ("Once", 0, 1.0),
    ("Daily", 1, 1.0),
    ("Weekly", 2, 1.0),
    ("Every 2 weeks", 2, 2.0),
    ("Every 4 weeks", 2, 4.0),
    ("Monthly", 3, 1.0),
    ("Every 2 months", 3, 2.0),
    ("Quarterly", 4, 1.0),
    ("Every 4 months", 3, 4.0),
    ("Every 6 months", 3, 6.0),
    ("Yearly", 5, 1.0),
    ("Every 2 years", 5, 2.0),
];

fn frequency_label(f: Frequency) -> String {
    FREQUENCIES
        .iter()
        .find(|(_, c, n)| *c == f.code && (*n - f.count).abs() < 1e-9)
        .map_or_else(|| crate::trf!("every {} × {}", f.count, f.label()), |(l, _, _)| crate::i18n::t(l).to_string())
}

#[derive(Clone, Copy, PartialEq)]
enum EndKind {
    Never,
    After,
    On,
}

struct SeriesDialog {
    editing: Option<i32>,
    form: TxnForm,
    frequency: Frequency,
    start: NaiveDate,
    end: EndKind,
    count: String,
    until: NaiveDate,
    /// Record each occurrence automatically, this many days ahead.
    auto: bool,
    auto_days: u32,
    error: Option<String>,
    confirm_delete: bool,
}

impl SeriesDialog {
    fn new(doc: &Doc) -> Option<Self> {
        let account = doc.book.accounts.iter().find(|a| !a.closed && a.kind != mny_model::AccountKind::Investment)?.id;
        let start = doc.as_of;
        Some(SeriesDialog {
            editing: None,
            form: TxnForm::new(account, start),
            frequency: Frequency::MONTHLY,
            start,
            end: EndKind::Never,
            count: String::new(),
            until: start + Duration::days(365),
            auto: false,
            auto_days: 0,
            error: None,
            confirm_delete: false,
        })
    }

    fn edit(doc: &Doc, id: i32) -> Option<Self> {
        let input = doc.book.schedule_input(id).ok()?;
        let (end, count, until) = match input.end {
            ScheduleEnd::Never => (EndKind::Never, String::new(), input.start + Duration::days(365)),
            ScheduleEnd::AfterCount(n) => (EndKind::After, n.to_string(), input.start + Duration::days(365)),
            ScheduleEnd::OnDate(d) => (EndKind::On, String::new(), d),
        };
        let mut form = TxnForm::from_input(None, &input.txn, &doc.fmt);
        form.date = input.start;
        Some(SeriesDialog {
            editing: Some(id),
            form,
            frequency: input.frequency,
            start: input.start,
            end,
            count,
            until,
            auto: input.auto_enter.is_some(),
            auto_days: input.auto_enter.unwrap_or(0),
            error: None,
            confirm_delete: false,
        })
    }

    fn input(&self) -> Result<ScheduleInput, String> {
        let mut txn = self.form.to_input(self.form.account)?;
        txn.date = self.start;
        let end = match self.end {
            EndKind::Never => ScheduleEnd::Never,
            EndKind::After => ScheduleEnd::AfterCount(
                self.count.trim().parse::<i32>().ok().filter(|n| *n > 0).ok_or(crate::i18n::t("Enter how many payments in total."))?,
            ),
            EndKind::On => ScheduleEnd::OnDate(self.until),
        };
        Ok(ScheduleInput { txn, frequency: self.frequency, start: self.start, end, auto_enter: self.auto.then_some(self.auto_days) })
    }
}

struct RecordDialog {
    id: i32,
    form: TxnForm,
}

pub fn show(ui: &mut Ui, doc: &mut Doc, st: &mut BillsState) -> Option<Action> {
    let mut action = None;
    let mut cmd: Option<Cmd> = None;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = pal(ui);
        let sym = doc.default_sym();

        let active: Vec<&Scheduled> = book.scheduled.iter().filter(|s| !s.finished).collect();
        let done: Vec<&Scheduled> = book.scheduled.iter().filter(|s| s.finished).collect();
        header(ui, crate::i18n::t("Bills & deposits"), &crate::trf!("{} active · {} completed", active.len(), done.len()));

        let horizon = doc.as_of + Duration::days(30);
        let due: Vec<_> = active.iter().filter(|s| s.next_date.is_some_and(|d| d <= horizon)).collect();
        let bills: Amount = due.iter().map(|s| s.template.amount).filter(|a| a.is_negative()).sum();
        let deposits: Amount = due.iter().map(|s| s.template.amount).filter(|a| !a.is_negative()).sum();
        let overdue = active.iter().filter(|s| s.next_date.is_some_and(|d| d < doc.as_of)).count();
        ui.columns(3, |c| {
            stat_tile(&mut c[0], crate::i18n::t("Bills due in 30 days"), money_rich(p, fmt, bills, sym), None);
            stat_tile(&mut c[1], crate::i18n::t("Deposits expected in 30 days"), money_rich(p, fmt, deposits, sym), None);
            stat_tile(
                &mut c[2],
                crate::i18n::t("Overdue"),
                RichText::new(overdue.to_string()).color(if overdue > 0 { p.warning } else { p.text }),
                Some(weak_text(p, crate::trf!("relative to {}", fmt.date(doc.as_of)))),
            );
        });
        ui.add_space(14.0);

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    section_title(ui, crate::i18n::t("Scheduled"));
                    if doc.editable {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if forms::primary(ui, crate::i18n::t("+ New bill or deposit")).clicked() {
                                cmd = Some(Cmd::New);
                            }
                            if ui.button(crate::i18n::t("🔔 Reminders")).on_hover_text(crate::i18n::t("What is overdue or due soon")).clicked() {
                                action = Some(Action::Reminders);
                            }
                        });
                    }
                });
                if active.is_empty() {
                    ui.label(weak(ui, crate::i18n::t("No active scheduled transactions.")));
                } else {
                    table(ui, doc, "bills_active", &active, true, &mut action, &mut cmd);
                }
            });
            if !done.is_empty() {
                ui.add_space(14.0);
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    egui::CollapsingHeader::new(RichText::new(crate::trf!("Completed series ({})", done.len())).strong())
                        .id_salt("bills_done")
                        .show(ui, |ui| table(ui, doc, "bills_done_tbl", &done, false, &mut action, &mut cmd));
                });
            }
        });
    }

    match cmd {
        Some(Cmd::New) => match SeriesDialog::new(doc) {
            Some(d) => st.dialog = Some(d),
            None => action = Some(Action::Toast(crate::i18n::t("Create an account first.").into())),
        },
        Some(Cmd::Edit(id)) => st.dialog = SeriesDialog::edit(doc, id),
        Some(Cmd::Record(id)) => {
            if let Ok(input) = doc.book.next_occurrence_input(id) {
                st.record = Some(RecordDialog { id, form: TxnForm::from_input(None, &input, &doc.fmt) });
            }
        }
        Some(Cmd::Skip(id)) => {
            if let Err(e) = doc.apply(crate::i18n::t("skip occurrence"), |b| b.skip_occurrence(id).map(|_| Outcome::Done)) {
                action = Some(Action::Toast(e));
            }
        }
        None => {}
    }
    if let Some(a) = series_dialog(ui.ctx(), doc, st) {
        action = Some(a);
    }
    if let Some(a) = record_dialog(ui.ctx(), doc, st) {
        action = Some(a);
    }
    action
}

enum Cmd {
    New,
    Edit(i32),
    Record(i32),
    Skip(i32),
}

fn table(ui: &mut Ui, doc: &Doc, id: &str, rows: &[&Scheduled], active: bool, action: &mut Option<Action>, cmd: &mut Option<Cmd>) {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let actions = doc.editable;
    let ncols = if actions { 8 } else { 7 };
    egui::Grid::new(id).num_columns(ncols).striped(true).spacing([20.0, 7.0]).min_col_width(50.0).show(ui, |ui| {
        let first = if active { crate::i18n::t("Next date") } else { crate::i18n::t("Started") };
        for h in [
            first,
            crate::i18n::t("Payee"),
            crate::i18n::t("Account"),
            crate::i18n::t("Category"),
            crate::i18n::t("Frequency"),
            crate::i18n::t("Amount"),
            crate::i18n::t("Progress"),
        ] {
            ui.label(weak(ui, h).size(12.0).strong());
        }
        if actions {
            ui.label("");
        }
        ui.end_row();
        for s in rows {
            let t = &s.template;
            let shown = if active { s.next_date } else { s.start };
            match shown {
                Some(d) => {
                    let color = if active && d < doc.as_of {
                        p.warning
                    } else if active {
                        p.text
                    } else {
                        p.weak
                    };
                    ui.label(RichText::new(fmt.date(d)).color(color))
                }
                None => ui.label(weak(ui, "—")),
            };
            ui.label(RichText::new(book.payee_name(t.payee)).strong());
            let acct = book.account(t.account).map_or("?", |a| a.name.as_str());
            if ui.link(acct).clicked() {
                *action = Some(Action::Nav(Nav::Register(t.account)));
            }
            ui.label(crate::i18n::tr_dyn(&book.category_label(t)));
            match s.auto_enter {
                Some(n) => {
                    ui.label(weak(ui, crate::trf!("{} · automatic", frequency_label(s.frequency))))
                        .on_hover_text(crate::trf!("Entered in the register automatically {} day(s) before it is due", n));
                }
                None => {
                    ui.label(weak(ui, frequency_label(s.frequency)));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(money_rich(p, fmt, t.amount, doc.sym(t.account))));
            let progress = match (s.max_count, s.end_date) {
                (Some(m), _) => crate::trf!("{} of {m} paid", s.next_index.min(m)),
                (None, Some(e)) => crate::trf!("until {}", fmt.date(e)),
                (None, None) if s.next_index > 0 => crate::trf!("{} paid · no end", s.next_index),
                (None, None) => crate::i18n::t("no end").into(),
            };
            let resp = ui.label(weak(ui, progress));
            if let Some(start) = s.start {
                resp.on_hover_text(crate::trf!("Series started {} · occurrence #{} is next", fmt.date(start), s.next_index + 1));
            }
            if actions {
                ui.horizontal(|ui| {
                    if active {
                        let verb = if t.amount.is_negative() { crate::i18n::t("Pay") } else { crate::i18n::t("Receive") };
                        if ui.small_button(crate::trf!("✔ {verb}")).on_hover_text(crate::i18n::t("Record this occurrence in the register")).clicked()
                        {
                            *cmd = Some(Cmd::Record(s.id));
                        }
                        if ui
                            .small_button(crate::i18n::t("Skip"))
                            .on_hover_text(crate::i18n::t("Skip this occurrence without recording it"))
                            .clicked()
                        {
                            *cmd = Some(Cmd::Skip(s.id));
                        }
                    }
                    if ui.small_button("✏").on_hover_text(crate::i18n::t("Edit the series")).clicked() {
                        *cmd = Some(Cmd::Edit(s.id));
                    }
                });
            }
            ui.end_row();
        }
    });
}

fn series_dialog(ctx: &egui::Context, doc: &mut Doc, st: &mut BillsState) -> Option<Action> {
    let d = st.dialog.as_mut()?;
    let mut save = false;
    let mut cancel = false;
    let mut delete = false;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let title = if d.editing.is_some() { crate::i18n::t("Edit scheduled transaction") } else { crate::i18n::t("New bill or deposit") };
        let res = forms::dialog(ctx, "series_dialog", title, 760.0, |ui| {
            let account = d.form.account;
            let r = txn_form::show(ui, book, fmt, &mut d.form, account, "series_form", txn_form::Host::Dialog);
            if let FormAction::Submit(_) = r {
                save = true;
            }
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            egui::Grid::new("series_grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label(weak(ui, crate::i18n::t("Frequency")));
                forms::combo(ui, "series_freq", crate::i18n::t("Frequency"), frequency_label(d.frequency), 180.0, |ui| {
                    for (label, code, count) in FREQUENCIES {
                        let f = Frequency { code, count };
                        if ui.selectable_label(d.frequency == f, crate::i18n::t(label)).clicked() {
                            d.frequency = f;
                        }
                    }
                });
                ui.end_row();
                ui.label(weak(ui, if d.editing.is_some() { crate::i18n::t("First occurrence") } else { crate::i18n::t("Next due") }));
                forms::date_edit(ui, "series_start", crate::i18n::t("Next due"), &mut d.start, fmt);
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Ends")));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut d.end, EndKind::Never, crate::i18n::t("Never"));
                    ui.radio_value(&mut d.end, EndKind::After, crate::i18n::t("After"));
                    if d.end == EndKind::After {
                        ui.add(egui::TextEdit::singleline(&mut d.count).desired_width(40.0)).accessible_name(crate::i18n::t("Number of payments"));
                        ui.label(crate::i18n::t("payments"));
                    }
                    ui.radio_value(&mut d.end, EndKind::On, crate::i18n::t("On"));
                    if d.end == EndKind::On {
                        forms::date_edit(ui, "series_until", crate::i18n::t("End date"), &mut d.until, fmt);
                    }
                });
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Recording")));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.auto, crate::i18n::t("Enter automatically in the register"));
                    if d.auto {
                        ui.add(egui::DragValue::new(&mut d.auto_days).range(0..=60)).accessible_name(crate::i18n::t("Days before the due date"));
                        ui.label(crate::i18n::t("day(s) before the due date"));
                    }
                });
                ui.end_row();
            });
            if let Some(id) = d.editing
                && let Some(s) = book.scheduled.iter().find(|s| s.id == id)
                && s.next_index > 0
            {
                ui.label(weak(ui, crate::trf!("{} occurrences already recorded stay counted.", s.next_index)).size(11.5));
            }
            forms::error_line(ui, &d.error);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if d.editing.is_some() {
                    if d.confirm_delete {
                        delete = forms::danger(ui, crate::i18n::t("Really delete the series?")).clicked();
                    } else if forms::danger(ui, crate::i18n::t("🗑 Delete series")).clicked() {
                        d.confirm_delete = true;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    save |= forms::primary(ui, crate::i18n::t("Save")).clicked();
                    cancel = ui.button(crate::i18n::t("Cancel")).clicked();
                });
            });
        });
        cancel |= res.dismissed;
    }
    if cancel {
        st.dialog = None;
        return None;
    }
    if delete {
        let id = d.editing?;
        return match doc.apply(crate::i18n::t("delete scheduled transaction"), |b| b.delete_scheduled(id).map(|_| Outcome::Done)) {
            Ok(_) => {
                st.dialog = None;
                Some(Action::Toast(crate::i18n::t("Series deleted — Ctrl+Z to undo.").into()))
            }
            Err(e) => {
                d.error = Some(e);
                None
            }
        };
    }
    if save {
        let input = match d.input() {
            Ok(i) => i,
            Err(e) => {
                d.error = Some(e);
                return None;
            }
        };
        let result = match d.editing {
            Some(id) => doc.apply(crate::i18n::t("edit scheduled transaction"), |b| b.update_scheduled(id, &input).map(|_| Outcome::Id(id))),
            None => doc.apply(crate::i18n::t("new scheduled transaction"), |b| b.add_scheduled(&input).map(Outcome::Id)),
        };
        match result {
            Ok(_) => st.dialog = None,
            Err(e) => d.error = Some(e),
        }
    }
    None
}

fn record_dialog(ctx: &egui::Context, doc: &mut Doc, st: &mut BillsState) -> Option<Action> {
    let r = st.record.as_mut()?;
    let mut submit: Option<mny_model::TxnInput> = None;
    let mut cancel = false;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let name = book.scheduled.iter().find(|s| s.id == r.id).map(|s| book.payee_name(s.template.payee).to_string()).unwrap_or_default();
        let res = forms::dialog(ctx, "record_dialog", &crate::trf!("Record “{name}”"), 760.0, |ui| {
            ui.label(weak(ui, crate::i18n::t("Adjust the amount or date if this occurrence differs, then record it in the register.")));
            ui.add_space(8.0);
            let account = r.form.account;
            if let FormAction::Submit(i) = txn_form::show(ui, book, fmt, &mut r.form, account, "record_form", txn_form::Host::Dialog) {
                submit = Some(i);
            }
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if forms::primary(ui, crate::i18n::t("Record")).clicked() {
                    match r.form.to_input(r.form.account) {
                        Ok(i) => submit = Some(i),
                        Err(e) => r.form.error = Some(e),
                    }
                }
                cancel = ui.button(crate::i18n::t("Cancel")).clicked();
            });
        });
        cancel |= res.dismissed;
    }
    if cancel {
        st.record = None;
        return None;
    }
    let input = submit?;
    let id = r.id;
    match doc.apply(crate::i18n::t("record scheduled transaction"), |b| b.record_occurrence(id, &input).map(Outcome::Txn)) {
        Ok(_) => {
            st.record = None;
            Some(Action::Toast(crate::i18n::t("Recorded in the register.").into()))
        }
        Err(e) => {
            r.form.error = Some(e);
            None
        }
    }
}
