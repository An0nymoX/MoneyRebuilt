//! Loans: a loan's progress and amortization schedule, and the dialog that
//! creates a loan (account, terms and payment series) or changes its terms.

use chrono::{Months, NaiveDate};
use eframe::egui::{self, Align, Layout, RichText, Ui};
use egui_extras::{Column, TableBuilder};
use mny_model::loan::{Installment, LoanInput, LoanTerms, amortize, payment_for};
use mny_model::{AccountId, AccountKind, Amount, CategoryId, CategoryKind, Frequency};

use crate::app::{Action, Doc, Outcome};
use crate::forms;
use crate::theme::pal;
use crate::views::{Nav, header, weak_text};
use crate::widgets::{card, money_rich, section_title, stat_tile, weak};

/// Payment frequencies offered for a loan: (label, code, multiplier).
const FREQUENCIES: [(&str, i32, f64); 6] =
    [("Monthly", 3, 1.0), ("Quarterly", 4, 1.0), ("Every 6 months", 3, 6.0), ("Yearly", 5, 1.0), ("Weekly", 2, 1.0), ("Every 2 weeks", 2, 2.0)];

fn frequency_label(f: Frequency) -> String {
    FREQUENCIES
        .iter()
        .find(|(_, c, n)| *c == f.code && (*n - f.count).abs() < 1e-9)
        .map_or_else(|| crate::trf!("every {} × {}", f.count, f.label()), |(l, _, _)| crate::i18n::t(l).to_string())
}

#[derive(Default)]
pub struct LoanState {
    dialog: Option<LoanDialog>,
}

/// The new-loan / loan-terms dialog.
pub struct LoanDialog {
    /// The loan whose terms are changed; `None` for a new loan.
    editing: Option<AccountId>,
    name: String,
    lender: String,
    principal: String,
    rate: String,
    payments: String,
    balloon: String,
    frequency: Frequency,
    start: NaiveDate,
    first: NaiveDate,
    pay_from: Option<AccountId>,
    interest: Option<CategoryId>,
    error: Option<String>,
}

impl LoanDialog {
    pub fn new(doc: &Doc) -> Self {
        let book = &doc.book;
        let start = doc.as_of;
        let pay_from = book.accounts.iter().find(|a| !a.closed && a.kind == AccountKind::Bank).map(|a| a.id);
        LoanDialog {
            editing: None,
            name: String::new(),
            lender: String::new(),
            principal: String::new(),
            rate: String::new(),
            payments: "12".into(),
            balloon: String::new(),
            frequency: Frequency::MONTHLY,
            start,
            first: start.checked_add_months(Months::new(1)).unwrap_or(start),
            pay_from,
            interest: interest_category(doc),
            error: None,
        }
    }

    fn edit(doc: &Doc, acct: AccountId) -> Option<Self> {
        let book = &doc.book;
        let a = book.account(acct)?;
        let t = a.loan.as_ref()?;
        let st = book.loan_status(acct, doc.as_of)?;
        let series = st.series.and_then(|s| book.scheduled.iter().find(|x| x.id == s));
        Some(LoanDialog {
            editing: Some(acct),
            name: a.name.clone(),
            lender: series.map(|s| book.payee_name(s.template.payee).to_string()).unwrap_or_default(),
            principal: doc.fmt.amount_input(st.principal),
            rate: format!("{}", t.rate).replace('.', &doc.fmt.decimal().to_string()),
            payments: t.payments.to_string(),
            balloon: if t.balloon.is_zero() { String::new() } else { doc.fmt.amount_input(t.balloon) },
            frequency: t.frequency,
            start: a.opened.unwrap_or(doc.as_of),
            first: st.plan.first().map_or(doc.as_of, |p| p.date),
            pay_from: series.map(|s| s.template.account),
            interest: t.interest_category,
            error: None,
        })
    }

    /// Terms from the fields (the payment computed), with the principal.
    fn terms(&self) -> Result<(Amount, LoanTerms), String> {
        let principal =
            Amount::parse(&self.principal).map(Amount::abs).filter(|a| !a.is_zero()).ok_or(crate::i18n::t("Enter the amount borrowed."))?;
        let rate = if self.rate.trim().is_empty() {
            0.0
        } else {
            crate::views::register::parse_number(&self.rate)
                .filter(|r| (0.0..100.0).contains(r))
                .ok_or(crate::i18n::t("Enter the interest rate, e.g. 3,5."))?
        };
        let payments =
            self.payments.trim().parse::<i32>().ok().filter(|n| (1..=1200).contains(n)).ok_or(crate::i18n::t("Enter the number of payments."))?;
        let balloon = if self.balloon.trim().is_empty() { Amount::ZERO } else { Amount::parse(&self.balloon).map(Amount::abs).unwrap_or_default() };
        let mut t = LoanTerms {
            rate,
            frequency: self.frequency,
            compounding: self.frequency,
            payments,
            payment: Amount::ZERO,
            total_payment: Amount::ZERO,
            balloon,
            interest_category: self.interest,
            lent: false,
        };
        t.payment = payment_for(principal, t.periodic_rate(), payments, balloon);
        t.total_payment = t.payment;
        Ok((principal, t))
    }
}

/// The expense category for loan interest: one named after interest
/// (preferably a loan's), if the file has it.
fn interest_category(doc: &Doc) -> Option<CategoryId> {
    let book = &doc.book;
    let mut best: Option<(i32, CategoryId)> = None;
    for c in book.categories.iter().filter(|c| c.kind == CategoryKind::Expense && !c.hidden) {
        let path = forms::fold(&book.category_path(c.id));
        let name = forms::fold(&c.name);
        let score = match (
            name.contains("interet") || name.contains("interest"),
            path.contains("pret") || path.contains("loan") || path.contains("credit"),
        ) {
            (true, true) => 2,
            (true, false) => 1,
            _ => continue,
        };
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, c.id));
        }
    }
    best.map(|(_, c)| c)
}

/// A loan: what is owed, what is left to pay, and the schedule.
pub fn show(ui: &mut Ui, doc: &mut Doc, acct: AccountId, st: &mut LoanState) -> Option<Action> {
    let mut action = None;
    let mut edit = false;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = pal(ui);
        let a = book.account(acct)?;
        let sym = doc.sym(acct);
        let Some(status) = book.loan_status(acct, doc.as_of) else {
            header(ui, &a.name, crate::i18n::t("This account has no loan terms."));
            return None;
        };
        let t = &status.terms;
        let lender = status.series.and_then(|s| book.scheduled.iter().find(|x| x.id == s)).map(|s| book.payee_name(s.template.payee).to_string());
        let subtitle = match &lender {
            Some(l) if !l.is_empty() => crate::trf!("Loan from {} · {} at {}", l, fmt.money(status.principal, sym), fmt.percent(t.rate, 2)),
            _ => crate::trf!("Loan of {} at {}", fmt.money(status.principal, sym), fmt.percent(t.rate, 2)),
        };
        header(ui, &a.name, &subtitle);
        ui.horizontal(|ui| {
            if ui.link(crate::i18n::t("← Register")).clicked() {
                action = Some(Action::Nav(Nav::Register(acct)));
            }
            if doc.editable {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(crate::i18n::t("✏ Change the terms…")).clicked() {
                        edit = true;
                    }
                });
            }
        });
        ui.add_space(8.0);
        ui.columns(4, |c| {
            stat_tile(
                &mut c[0],
                crate::i18n::t("Owed today"),
                money_rich(p, fmt, status.owed, sym),
                Some(weak_text(p, crate::trf!("of {} borrowed", fmt.money(status.principal, sym)))),
            );
            stat_tile(
                &mut c[1],
                crate::i18n::t("Installment"),
                money_rich(p, fmt, t.payment, sym),
                Some(weak_text(p, frequency_label(t.frequency).to_lowercase())),
            );
            let left = status.remaining.len();
            let payoff = status.payoff().map_or_else(|| "—".to_string(), |d| fmt.date(d));
            let foot = if left == 1 { crate::i18n::t("1 payment left").to_string() } else { crate::trf!("{} payments left", left) };
            stat_tile(&mut c[2], crate::i18n::t("Paid off on"), RichText::new(payoff), Some(weak_text(p, foot)));
            stat_tile(
                &mut c[3],
                crate::i18n::t("Interest left to pay"),
                money_rich(p, fmt, status.interest_left(), sym),
                Some(weak_text(p, crate::trf!("{} over the whole loan", fmt.money(status.interest_planned(), sym)))),
            );
        });
        ui.add_space(12.0);
        if status.series.is_none() && doc.editable {
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(weak(ui, crate::i18n::t("No scheduled payment pays this loan: payments are entered by hand as transfers to it.")));
            });
            ui.add_space(12.0);
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if status.remaining.len() > 1 {
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    section_title(ui, crate::i18n::t("Balance owed"));
                    let mut pts = vec![(doc.as_of, status.owed.to_f64())];
                    pts.extend(status.remaining.iter().map(|i| (i.date, i.balance.to_f64())));
                    crate::charts::balance_line(ui, "loan_balance", &pts, fmt, sym, 180.0);
                });
                ui.add_space(14.0);
            }
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                section_title(ui, crate::i18n::t("Payments to come"));
                if status.remaining.is_empty() {
                    ui.label(weak(ui, crate::i18n::t("This loan is paid off.")));
                } else {
                    schedule(ui, doc, "loan_remaining", &status.remaining, sym);
                }
            });
            ui.add_space(14.0);
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::CollapsingHeader::new(RichText::new(crate::i18n::t("Original schedule")).strong())
                    .id_salt("loan_plan")
                    .show(ui, |ui| schedule(ui, doc, "loan_plan_tbl", &status.plan, sym));
            });
        });
    }
    if edit {
        st.dialog = LoanDialog::edit(doc, acct);
    }
    if let Some(a) = dialog(ui.ctx(), doc, &mut st.dialog) {
        action = Some(a);
    }
    action
}

fn schedule(ui: &mut Ui, doc: &Doc, id: &str, rows: &[Installment], sym: &str) {
    let fmt = &doc.fmt;
    let p = pal(ui);
    let money_col = Column::exact(120.0);
    TableBuilder::new(ui)
        .id_salt(id)
        .striped(true)
        .resizable(false)
        .vscroll(false)
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::exact(44.0))
        .column(Column::exact(100.0))
        .columns(money_col, 4)
        .header(22.0, |mut h| {
            for (title, right) in [
                (crate::i18n::t("No."), false),
                (crate::i18n::t("Date"), false),
                (crate::i18n::t("Installment"), true),
                (crate::i18n::t("Principal"), true),
                (crate::i18n::t("Interest"), true),
                (crate::i18n::t("Balance"), true),
            ] {
                h.col(|ui| cell(ui, weak(ui, title).size(12.0).strong(), right));
            }
        })
        .body(|body| {
            body.rows(22.0, rows.len(), |mut row| {
                let i = rows[row.index()];
                let past = i.date < doc.as_of;
                let text = |s: String| if past { RichText::new(s).color(p.weak) } else { RichText::new(s) };
                row.col(|ui| cell(ui, text(i.n.to_string()), false));
                row.col(|ui| cell(ui, text(fmt.date(i.date)), false));
                for v in [i.payment, i.principal, i.interest, i.balance] {
                    row.col(|ui| cell(ui, text(fmt.money(v, sym)), true));
                }
            });
        });
}

fn cell(ui: &mut Ui, text: RichText, right: bool) {
    if right {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(text));
    } else {
        ui.label(text);
    }
}

/// Shows the new-loan / terms dialog held in `slot`.
pub fn dialog(ctx: &egui::Context, doc: &mut Doc, slot: &mut Option<LoanDialog>) -> Option<Action> {
    let d = slot.as_mut()?;
    let mut save = false;
    let mut cancel = false;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let title = if d.editing.is_some() { crate::i18n::t("Loan terms") } else { crate::i18n::t("New loan") };
        let res = forms::dialog(ctx, "loan_dialog", title, 620.0, |ui| {
            let p = pal(ui);
            egui::Grid::new("loan_grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                if d.editing.is_none() {
                    ui.label(weak(ui, crate::i18n::t("Account name")));
                    ui.add(egui::TextEdit::singleline(&mut d.name).hint_text(crate::i18n::t("e.g. Car loan")).desired_width(260.0))
                        .accessible_name(crate::i18n::t("Account name"));
                    ui.end_row();
                    ui.label(weak(ui, crate::i18n::t("Lender")));
                    let _ =
                        forms::payee_edit(ui, "loan_lender", crate::i18n::t("Lender"), book, &mut d.lender, 260.0, crate::i18n::t("Bank or person"));
                    ui.end_row();
                }
                ui.label(weak(ui, crate::i18n::t("Amount borrowed")));
                ui.add(egui::TextEdit::singleline(&mut d.principal).desired_width(140.0)).accessible_name(crate::i18n::t("Amount borrowed"));
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Annual interest rate (%)")));
                ui.add(egui::TextEdit::singleline(&mut d.rate).desired_width(80.0)).accessible_name(crate::i18n::t("Interest rate"));
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Payments")));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.payments).desired_width(60.0)).accessible_name(crate::i18n::t("Number of payments"));
                    if d.editing.is_none() {
                        forms::combo(ui, "loan_freq", crate::i18n::t("Frequency"), frequency_label(d.frequency), 160.0, |ui| {
                            for (label, code, count) in FREQUENCIES {
                                let f = Frequency { code, count };
                                if ui.selectable_label(d.frequency == f, crate::i18n::t(label)).clicked() {
                                    d.frequency = f;
                                }
                            }
                        });
                    } else {
                        ui.label(frequency_label(d.frequency).to_lowercase());
                    }
                });
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Loan date")));
                forms::date_edit(ui, "loan_start", crate::i18n::t("Loan date"), &mut d.start, fmt);
                ui.end_row();
                if d.editing.is_none() {
                    ui.label(weak(ui, crate::i18n::t("First payment")));
                    forms::date_edit(ui, "loan_first", crate::i18n::t("First payment"), &mut d.first, fmt);
                    ui.end_row();
                    ui.label(weak(ui, crate::i18n::t("Paid from")));
                    let from = d.pay_from.and_then(|a| book.account(a)).map_or(crate::i18n::t("Payments entered by hand"), |a| a.name.as_str());
                    forms::combo(ui, "loan_from", crate::i18n::t("Paid from"), from, 260.0, |ui| {
                        ui.selectable_value(&mut d.pay_from, None, crate::i18n::t("Payments entered by hand"));
                        for a in forms::transfer_accounts(book, 0) {
                            ui.selectable_value(&mut d.pay_from, Some(a.id), &a.name);
                        }
                    });
                    ui.end_row();
                }
                ui.label(weak(ui, crate::i18n::t("Interest category")));
                let cats = forms::category_choices(book, Some(CategoryKind::Expense));
                let text = d.interest.map_or_else(|| crate::i18n::t("Choose…").to_string(), |c| book.category_path(c));
                if let Some(c) = forms::picker(ui, "loan_interest", crate::i18n::t("Interest category"), &text, &cats, 260.0) {
                    d.interest = Some(c);
                }
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Balloon (optional)")));
                ui.add(egui::TextEdit::singleline(&mut d.balloon).desired_width(140.0).hint_text(crate::i18n::t("paid with the last payment")))
                    .accessible_name(crate::i18n::t("Balloon payment"));
                ui.end_row();
            });
            ui.add_space(10.0);
            // What the terms come to.
            if let Ok((principal, t)) = d.terms() {
                let plan = amortize(principal, d.first, &t, t.payments);
                let interest: Amount = plan.iter().map(|i| i.interest).sum();
                let sym = doc.default_sym();
                egui::Frame::new().fill(p.accent.gamma_multiply(0.08)).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                    ui.set_min_width(ui.available_width() - 20.0);
                    ui.label(
                        RichText::new(crate::trf!("Payment: {} {}", fmt.money(t.payment, sym), frequency_label(t.frequency).to_lowercase())).strong(),
                    );
                    ui.label(weak(
                        ui,
                        crate::trf!(
                            "Total interest {} · last payment on {}",
                            fmt.money(interest, sym),
                            plan.last().map_or_else(|| "—".to_string(), |i| fmt.date(i.date))
                        ),
                    ));
                    if d.editing.is_none() && d.pay_from.is_some() {
                        ui.label(
                            weak(ui, crate::i18n::t("Each payment is scheduled, split between principal and interest when it is recorded."))
                                .size(11.5),
                        );
                    }
                });
            }
            forms::error_line(ui, &d.error);
            let ok = if d.editing.is_some() { crate::i18n::t("Save") } else { crate::i18n::t("Create the loan") };
            let (s, c) = forms::dialog_buttons(ui, ok);
            save = s;
            cancel = c;
        });
        cancel |= res.dismissed;
    }
    if cancel {
        *slot = None;
        return None;
    }
    if !save {
        return None;
    }
    let (principal, terms) = match d.terms() {
        Ok(v) => v,
        Err(e) => {
            d.error = Some(e);
            return None;
        }
    };
    let result = match d.editing {
        Some(acct) => {
            let start = d.start;
            doc.apply(crate::i18n::t("change loan terms"), |b| b.update_loan(acct, principal, start, &terms).map(|_| Outcome::Account(acct)))
        }
        None => {
            if d.name.trim().is_empty() {
                d.error = Some(crate::i18n::t("Give the loan a name.").into());
                return None;
            }
            let input = LoanInput {
                name: d.name.trim().to_string(),
                lender: d.lender.clone(),
                principal,
                start: d.start,
                first_payment: d.first,
                terms,
                pay_from: d.pay_from,
            };
            doc.apply(crate::i18n::t("new loan"), |b| b.add_loan(&input).map(|(a, _)| Outcome::Account(a)))
        }
    };
    match result {
        Ok(Outcome::Account(a)) => {
            *slot = None;
            Some(Action::Nav(Nav::Loan(a)))
        }
        Ok(_) => {
            *slot = None;
            None
        }
        Err(e) => {
            d.error = Some(e);
            None
        }
    }
}
