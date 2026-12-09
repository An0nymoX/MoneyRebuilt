//! Find & replace: transactions across every account, changed together
//! (category, payee, status) or deleted, as one undoable step.

use std::collections::HashSet;

use chrono::{Datelike, Months, NaiveDate};
use eframe::egui::{self, Align, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use mny_model::search::{Bulk, Kind, Query, find};
use mny_model::{AccountId, Amount, CategoryId, PayeeId, Status, TxnId};

use crate::app::{Action, Doc, Outcome};
use crate::forms::{self, Choice};
use crate::theme::pal;
use crate::views::header;
use crate::widgets::{card, money_rich, weak};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Period {
    #[default]
    All,
    ThisMonth,
    LastMonth,
    ThisYear,
    LastYear,
    Last12,
    Custom,
}

impl Period {
    const ALL: [Period; 7] = [Self::All, Self::ThisMonth, Self::LastMonth, Self::ThisYear, Self::LastYear, Self::Last12, Self::Custom];

    fn label(self) -> &'static str {
        match self {
            Period::All => crate::i18n::t("All dates"),
            Period::ThisMonth => crate::i18n::t("This month"),
            Period::LastMonth => crate::i18n::t("Last month"),
            Period::ThisYear => crate::i18n::t("This year"),
            Period::LastYear => crate::i18n::t("Last year"),
            Period::Last12 => crate::i18n::t("Last 12 months"),
            Period::Custom => crate::i18n::t("Custom dates"),
        }
    }

    fn range(self, today: NaiveDate, from: NaiveDate, to: NaiveDate) -> (Option<NaiveDate>, Option<NaiveDate>) {
        let month = today.with_day(1).expect("day 1");
        let year = |y: i32| (NaiveDate::from_ymd_opt(y, 1, 1), NaiveDate::from_ymd_opt(y, 12, 31));
        match self {
            Period::All => (None, None),
            Period::ThisMonth => (Some(month), month.checked_add_months(Months::new(1)).and_then(|d| d.pred_opt())),
            Period::LastMonth => (month.checked_sub_months(Months::new(1)), month.pred_opt()),
            Period::ThisYear => year(today.year()),
            Period::LastYear => year(today.year() - 1),
            Period::Last12 => (today.checked_sub_months(Months::new(12)).and_then(|d| d.succ_opt()), Some(today)),
            Period::Custom => (Some(from.min(to)), Some(from.max(to))),
        }
    }
}

fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Any => crate::i18n::t("All types"),
        Kind::Payments => crate::i18n::t("Payments"),
        Kind::Deposits => crate::i18n::t("Deposits"),
        Kind::Transfers => crate::i18n::t("Transfers"),
    }
}

fn status_label(s: Option<Status>) -> &'static str {
    match s {
        None => crate::i18n::t("Any status"),
        Some(Status::Uncleared) => crate::i18n::t("Not cleared"),
        Some(Status::Cleared) => crate::i18n::t("Cleared"),
        Some(Status::Reconciled) => crate::i18n::t("Reconciled"),
    }
}

/// The change applied to the selection.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Op {
    #[default]
    Category,
    Payee,
    Status,
    Delete,
}

impl Op {
    const ALL: [Op; 4] = [Op::Category, Op::Payee, Op::Status, Op::Delete];

    fn label(self) -> &'static str {
        match self {
            Op::Category => crate::i18n::t("Change the category"),
            Op::Payee => crate::i18n::t("Change the payee"),
            Op::Status => crate::i18n::t("Mark as"),
            Op::Delete => crate::i18n::t("Delete"),
        }
    }
}

pub struct SearchState {
    text: String,
    account: Option<AccountId>,
    category: Option<CategoryId>,
    payee: Option<PayeeId>,
    period: Period,
    from: NaiveDate,
    to: NaiveDate,
    min: String,
    max: String,
    kind: Kind,
    status: Option<Status>,
    selected: HashSet<TxnId>,
    cache: Option<(Query, u64, Vec<TxnId>)>,
    op: Op,
    new_category: Option<CategoryId>,
    new_payee: String,
    new_status: Status,
    confirm_delete: bool,
}

impl Default for SearchState {
    fn default() -> Self {
        let today = chrono::Local::now().date_naive();
        SearchState {
            text: String::new(),
            account: None,
            category: None,
            payee: None,
            period: Period::All,
            from: today.with_day(1).unwrap_or(today),
            to: today,
            min: String::new(),
            max: String::new(),
            kind: Kind::Any,
            status: None,
            selected: HashSet::new(),
            cache: None,
            op: Op::Category,
            new_category: None,
            new_payee: String::new(),
            new_status: Status::Cleared,
            confirm_delete: false,
        }
    }
}

impl SearchState {
    fn query(&self, today: NaiveDate) -> Query {
        let (from, to) = self.period.range(today, self.from, self.to);
        Query {
            text: self.text.trim().to_string(),
            account: self.account,
            category: self.category,
            payee: self.payee,
            from,
            to,
            min: Amount::parse(&self.min),
            max: Amount::parse(&self.max),
            kind: self.kind,
            status: self.status,
        }
    }

    fn clear(&mut self) {
        *self = SearchState { op: self.op, new_category: self.new_category, new_status: self.new_status, ..SearchState::default() };
    }
}

pub fn show(ui: &mut Ui, doc: &mut Doc, st: &mut SearchState) -> Option<Action> {
    let mut action = None;
    header(ui, crate::i18n::t("Find & replace"), crate::i18n::t("Search every account, then change the transactions found together."));

    filters(ui, doc, st);
    ui.add_space(12.0);

    let query = st.query(doc.as_of);
    if st.cache.as_ref().is_none_or(|(q, rev, _)| *q != query || *rev != doc.revision) {
        let found = find(&doc.book, &query);
        let set: HashSet<TxnId> = found.iter().copied().collect();
        st.selected.retain(|id| set.contains(id));
        st.cache = Some((query, doc.revision, found));
    }
    let results = st.cache.as_ref().map(|c| c.2.clone()).unwrap_or_default();

    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let p = pal(ui);
        ui.horizontal(|ui| {
            let n = results.len();
            let title = if n == 1 { crate::i18n::t("1 transaction found").to_string() } else { crate::trf!("{} transactions found", n) };
            ui.label(RichText::new(title).size(16.0).strong());
            if let Some(total) = total(doc, &results) {
                ui.label(weak(ui, crate::trf!("· total {}", doc.fmt.money(total, doc.default_sym()))));
            }
            if doc.editable && !results.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.link(crate::i18n::t("Select none")).clicked() {
                        st.selected.clear();
                    }
                    if ui.link(crate::i18n::t("Select all")).clicked() {
                        st.selected.extend(results.iter().copied());
                    }
                    if !st.selected.is_empty() {
                        ui.label(RichText::new(crate::trf!("{} selected", st.selected.len())).color(p.accent).strong());
                    }
                });
            }
        });
        if doc.editable && !st.selected.is_empty() {
            ui.add_space(6.0);
            if let Some(a) = replace_bar(ui, doc, st, &results) {
                action = Some(a);
            }
        }
        ui.add_space(6.0);
        if results.is_empty() {
            ui.label(weak(ui, crate::i18n::t("No transaction matches. Loosen a criterion.")));
        } else if let Some(a) = table(ui, doc, st, &results) {
            action = Some(a);
        }
    });
    action
}

/// Sum of the results when they share the default currency.
fn total(doc: &Doc, ids: &[TxnId]) -> Option<Amount> {
    let book = &doc.book;
    let default = book.info.default_currency;
    let mut sum = Amount::ZERO;
    for id in ids {
        let t = book.txn(*id)?;
        if book.account_currency(t.account).map(|c| c.id) != default {
            return None;
        }
        sum += t.amount;
    }
    Some(sum)
}

fn filters(ui: &mut Ui, doc: &Doc, st: &mut SearchState) {
    let book = &doc.book;
    let fmt = &doc.fmt;
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
            ui.add(
                egui::TextEdit::singleline(&mut st.text).hint_text(crate::i18n::t("🔍 Payee, memo, number, category or amount")).desired_width(320.0),
            )
            .accessible_name(crate::i18n::t("Search text"));
            let acct = st.account.and_then(|a| book.account(a)).map_or(crate::i18n::t("All accounts"), |a| a.name.as_str());
            forms::combo(ui, "search_account", crate::i18n::t("Account"), acct, 180.0, |ui| {
                ui.selectable_value(&mut st.account, None, crate::i18n::t("All accounts"));
                for a in &book.accounts {
                    ui.selectable_value(&mut st.account, Some(a.id), &a.name);
                }
            });
            forms::combo(ui, "search_period", crate::i18n::t("Dates"), st.period.label(), 150.0, |ui| {
                for p in Period::ALL {
                    ui.selectable_value(&mut st.period, p, p.label());
                }
            });
            if st.period == Period::Custom {
                ui.label(weak(ui, crate::i18n::t("from")));
                forms::date_edit(ui, "search_from", crate::i18n::t("First date"), &mut st.from, fmt);
                ui.label(weak(ui, crate::i18n::t("to")));
                forms::date_edit(ui, "search_to", crate::i18n::t("Last date"), &mut st.to, fmt);
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
            let mut cats = vec![Choice::new(None, crate::i18n::t("Any category"))];
            cats.extend(forms::category_choices(book, None).into_iter().map(|c| Choice {
                value: Some(c.value),
                label: c.label,
                search: c.search,
                depth: c.depth,
                heading: c.heading,
            }));
            let cat = st.category.map_or_else(|| crate::i18n::t("Any category").to_string(), |c| book.category_path(c));
            if let Some(v) = forms::picker(ui, "search_category", crate::i18n::t("Category"), &cat, &cats, 200.0) {
                st.category = v;
            }
            let mut payees = vec![Choice::new(None, crate::i18n::t("Any payee"))];
            payees.extend(book.payees.iter().map(|p| Choice::new(Some(p.id), p.name.clone())));
            let payee = st.payee.and_then(|p| book.payee(p)).map_or(crate::i18n::t("Any payee"), |p| p.name.as_str());
            if let Some(v) = forms::picker(ui, "search_payee", crate::i18n::t("Payee"), payee, &payees, 180.0) {
                st.payee = v;
            }
            forms::combo(ui, "search_kind", crate::i18n::t("Type"), kind_label(st.kind), 160.0, |ui| {
                for k in [Kind::Any, Kind::Payments, Kind::Deposits, Kind::Transfers] {
                    ui.selectable_value(&mut st.kind, k, kind_label(k));
                }
            });
            forms::combo(ui, "search_status", crate::i18n::t("Status"), status_label(st.status), 130.0, |ui| {
                for s in [None, Some(Status::Uncleared), Some(Status::Cleared), Some(Status::Reconciled)] {
                    ui.selectable_value(&mut st.status, s, status_label(s));
                }
            });
            ui.add(egui::TextEdit::singleline(&mut st.min).hint_text(crate::i18n::t("min")).desired_width(70.0))
                .accessible_name(crate::i18n::t("Minimum amount"));
            ui.label(weak(ui, "–"));
            ui.add(egui::TextEdit::singleline(&mut st.max).hint_text(crate::i18n::t("max")).desired_width(70.0))
                .accessible_name(crate::i18n::t("Maximum amount"));
            if ui.link(crate::i18n::t("Clear")).clicked() {
                st.clear();
            }
        });
    });
}

fn replace_bar(ui: &mut Ui, doc: &mut Doc, st: &mut SearchState, results: &[TxnId]) -> Option<Action> {
    let mut apply = false;
    {
        let book = &doc.book;
        let p = pal(ui);
        egui::Frame::new().fill(p.accent.gamma_multiply(0.08)).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width() - 20.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                ui.label(RichText::new(crate::i18n::t("With the selection:")).strong());
                forms::combo(ui, "replace_op", crate::i18n::t("Bulk change"), st.op.label(), 170.0, |ui| {
                    for o in Op::ALL {
                        if ui.selectable_value(&mut st.op, o, o.label()).clicked() {
                            st.confirm_delete = false;
                        }
                    }
                });
                let n = st.selected.len();
                match st.op {
                    Op::Category => {
                        if let Some(from) = st.category {
                            ui.label(weak(ui, crate::trf!("replace {} with", book.category_path(from))));
                        } else {
                            ui.label(weak(ui, crate::i18n::t("set to")));
                        }
                        let cats = forms::category_choices(book, None);
                        let text = st.new_category.map_or_else(|| crate::i18n::t("Choose…").to_string(), |c| book.category_path(c));
                        if let Some(c) = forms::picker(ui, "replace_category", crate::i18n::t("New category"), &text, &cats, 220.0) {
                            st.new_category = Some(c);
                        }
                        let enabled = st.new_category.is_some();
                        apply = ui.add_enabled_ui(enabled, |ui| forms::primary(ui, &crate::trf!("Apply to {}", n))).inner.clicked();
                    }
                    Op::Payee => {
                        let _ = forms::payee_edit(
                            ui,
                            "replace_payee",
                            crate::i18n::t("New payee"),
                            book,
                            &mut st.new_payee,
                            220.0,
                            crate::i18n::t("New payee"),
                        );
                        apply = forms::primary(ui, &crate::trf!("Apply to {}", n)).clicked();
                    }
                    Op::Status => {
                        forms::combo(ui, "replace_status", crate::i18n::t("New status"), status_label(Some(st.new_status)), 130.0, |ui| {
                            for s in [Status::Uncleared, Status::Cleared, Status::Reconciled] {
                                ui.selectable_value(&mut st.new_status, s, status_label(Some(s)));
                            }
                        });
                        apply = forms::primary(ui, &crate::trf!("Apply to {}", n)).clicked();
                    }
                    Op::Delete => {
                        if st.confirm_delete {
                            ui.label(RichText::new(crate::trf!("Delete {} transactions (and their transfer legs)?", n)).color(p.negative));
                            apply = forms::danger(ui, crate::i18n::t("Yes, delete")).clicked();
                            if ui.button(crate::i18n::t("Cancel")).clicked() {
                                st.confirm_delete = false;
                            }
                        } else if forms::danger(ui, &crate::trf!("🗑 Delete {}…", n)).clicked() {
                            st.confirm_delete = true;
                        }
                    }
                }
            });
        });
    }
    if !apply {
        return None;
    }
    let ids: Vec<TxnId> = results.iter().filter(|id| st.selected.contains(id)).copied().collect();
    let mut done = Bulk::default();
    let result = match st.op {
        Op::Category => {
            let to = st.new_category?;
            let from = st.category;
            doc.apply(crate::i18n::t("change category"), |b| b.bulk_set_category(&ids, from, to).map(|r| keep(&mut done, r)))
        }
        Op::Payee => {
            let name = st.new_payee.clone();
            doc.apply(crate::i18n::t("change payee"), |b| b.bulk_set_payee(&ids, &name).map(|r| keep(&mut done, r)))
        }
        Op::Status => {
            let s = st.new_status;
            doc.apply(crate::i18n::t("change status"), |b| b.bulk_set_status(&ids, s).map(|r| keep(&mut done, r)))
        }
        Op::Delete => doc.apply(crate::i18n::t("delete transactions"), |b| b.bulk_delete(&ids).map(|r| keep(&mut done, r))),
    };
    st.confirm_delete = false;
    match result {
        Err(e) => Some(Action::Toast(e)),
        Ok(_) => {
            st.selected.clear();
            let mut msg = if done.changed == 1 {
                crate::i18n::t("1 transaction changed — Ctrl+Z to undo.").to_string()
            } else {
                crate::trf!("{} transactions changed — Ctrl+Z to undo.", done.changed)
            };
            if done.skipped > 0 {
                msg.push(' ');
                msg.push_str(&crate::trf!("{} left as they were (transfers, splits without that category, investment entries).", done.skipped));
            }
            if done.reconciled > 0 {
                msg.push(' ');
                msg.push_str(&if done.reconciled == 1 {
                    crate::i18n::t("1 reconciled transaction left unchanged.").to_string()
                } else {
                    crate::trf!("{} reconciled transactions left unchanged.", done.reconciled)
                });
            }
            Some(Action::Toast(msg))
        }
    }
}

fn keep(slot: &mut Bulk, r: Bulk) -> Outcome {
    *slot = r;
    Outcome::Done
}

fn table(ui: &mut Ui, doc: &Doc, st: &mut SearchState, results: &[TxnId]) -> Option<Action> {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let editable = doc.editable;
    let mut action = None;
    let avail = ui.available_width();
    let fixed = 28.0 + 86.0 + 150.0 + 24.0 + 110.0 + 30.0 + 8.0 * 9.0 + 14.0;
    let flex = (avail - fixed).max(240.0);
    ui.style_mut().interaction.selectable_labels = false;
    let height = ui.available_height().max(200.0);
    TableBuilder::new(ui)
        .id_salt("search_results")
        .striped(true)
        .resizable(false)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .max_scroll_height(height)
        .column(Column::exact(28.0))
        .column(Column::exact(86.0))
        .column(Column::exact(150.0).clip(true))
        .column(Column::exact((flex * 0.32).floor()).clip(true))
        .column(Column::exact((flex * 0.38).floor()).clip(true))
        .column(Column::exact((flex * 0.30).floor()).clip(true))
        .column(Column::exact(24.0))
        .column(Column::exact(110.0))
        .column(Column::exact(30.0))
        .header(24.0, |mut h| {
            for title in [
                "",
                crate::i18n::t("Date"),
                crate::i18n::t("Account"),
                crate::i18n::t("Payee"),
                crate::i18n::t("Category"),
                crate::i18n::t("Memo"),
                "",
                crate::i18n::t("Amount"),
                "",
            ] {
                h.col(|ui| {
                    let text = RichText::new(title).size(12.0).strong().color(p.weak);
                    if title == crate::i18n::t("Amount") {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(text));
                    } else {
                        ui.label(text);
                    }
                });
            }
        })
        .body(|body| {
            body.rows(24.0, results.len(), |mut row| {
                let id = results[row.index()];
                let Some(t) = book.txn(id) else { return };
                let mut on = st.selected.contains(&id);
                row.set_selected(on);
                row.col(|ui| {
                    if editable && ui.checkbox(&mut on, "").on_hover_text(crate::i18n::t("Select")).changed() {
                        toggle(&mut st.selected, id, on);
                    }
                });
                row.col(|ui| {
                    ui.label(fmt.date(t.date));
                });
                row.col(|ui| {
                    ui.label(weak(ui, book.account(t.account).map_or("?", |a| a.name.as_str())));
                });
                row.col(|ui| {
                    ui.label(book.payee_name(t.payee));
                });
                row.col(|ui| {
                    ui.label(crate::i18n::tr_dyn(&book.category_label(t)));
                });
                row.col(|ui| {
                    ui.label(weak(ui, &t.memo));
                });
                row.col(|ui| {
                    ui.label(RichText::new(t.status.marker()).size(11.5).color(p.accent));
                });
                row.col(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(money_rich(p, fmt, t.amount, doc.sym(t.account))));
                });
                row.col(|ui| {
                    let open = ui.small_button("↗").on_hover_text(crate::i18n::t("Show in its register"));
                    let open = open.accessible_name(crate::i18n::t("Show in register"));
                    if open.clicked() {
                        action = Some(Action::Reveal(t.account, id));
                    }
                });
                if editable && row.response().clicked() {
                    let on = !st.selected.contains(&id);
                    toggle(&mut st.selected, id, on);
                }
            });
        });
    action
}

fn toggle(set: &mut HashSet<TxnId>, id: TxnId, on: bool) {
    if on {
        set.insert(id);
    } else {
        set.remove(&id);
    }
}
