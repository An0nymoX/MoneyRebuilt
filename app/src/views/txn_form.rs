//! The transaction form: payment, deposit or transfer, with splits. Used by
//! the register (new entries and edits) and by bills (recording, templates).

use chrono::NaiveDate;
use eframe::egui::{self, Align, Key, Layout, RichText, Ui};
use mny_model::{AccountId, Amount, Book, LineInput, Status, Target, TxnId, TxnInput};

use crate::fmt::Fmt;
use crate::forms::{self, caption};
use crate::theme::pal;
use crate::widgets::weak;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Payment,
    Deposit,
    Transfer,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Payment => crate::i18n::t("Payment"),
            Kind::Deposit => crate::i18n::t("Deposit"),
            Kind::Transfer => crate::i18n::t("Transfer"),
        }
    }

    /// Sign of an entered (positive) amount in the account.
    fn sign(self) -> i64 {
        if self == Kind::Deposit { 1 } else { -1 }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LineForm {
    pub target: Target,
    pub amount: String,
    pub memo: String,
}

#[derive(Debug, Clone)]
pub struct TxnForm {
    /// The transaction being edited; `None` for a new one.
    pub editing: Option<TxnId>,
    pub kind: Kind,
    pub account: AccountId,
    pub date: NaiveDate,
    pub number: String,
    pub payee: String,
    pub amount: String,
    pub target: Target,
    pub from: AccountId,
    pub to: AccountId,
    /// Amount arriving in the other account of a transfer between currencies.
    pub received: String,
    pub memo: String,
    pub status: Status,
    pub split: bool,
    pub lines: Vec<LineForm>,
    pub error: Option<String>,
    pub focus_payee: bool,
}

/// What the user asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum FormAction {
    None,
    Submit(TxnInput),
    Cancel,
    Delete,
}

impl TxnForm {
    pub fn new(account: AccountId, date: NaiveDate) -> Self {
        TxnForm {
            editing: None,
            kind: Kind::Payment,
            account,
            date,
            number: String::new(),
            payee: String::new(),
            amount: String::new(),
            target: Target::None,
            from: account,
            to: 0,
            received: String::new(),
            memo: String::new(),
            status: Status::Uncleared,
            split: false,
            lines: Vec::new(),
            error: None,
            focus_payee: false,
        }
    }

    /// Fills the form from an existing entry (or a template), shown from the
    /// point of view of `register` when it is one side of a transfer.
    pub fn from_input(editing: Option<TxnId>, input: &TxnInput, fmt: &Fmt) -> Self {
        let mut f = TxnForm::new(input.account, input.date);
        f.editing = editing;
        f.number = input.number.clone();
        f.payee = input.payee.clone();
        f.memo = input.memo.clone();
        f.status = input.status;
        if !input.lines.is_empty() {
            f.split = true;
            f.kind = if input.amount.is_negative() { Kind::Payment } else { Kind::Deposit };
            let sign = f.kind.sign();
            f.lines = input
                .lines
                .iter()
                .map(|l| LineForm { target: l.target.clone(), amount: fmt.amount_input(Amount(l.amount.0 * sign)), memo: l.memo.clone() })
                .collect();
            f.amount = fmt.amount_input(input.amount.abs());
        } else if let Target::Transfer(other) = input.target {
            f.kind = Kind::Transfer;
            (f.from, f.to) = if input.amount.is_negative() { (input.account, other) } else { (other, input.account) };
            f.amount = fmt.amount_input(input.amount.abs());
            if let Some(r) = input.transfer_amount {
                f.received = fmt.amount_input(r.abs());
            }
        } else {
            f.kind = if input.amount.is_negative() || input.amount.is_zero() { Kind::Payment } else { Kind::Deposit };
            f.target = input.target.clone();
            f.amount = fmt.amount_input(input.amount.abs());
        }
        f
    }

    fn split_total(&self) -> Result<Amount, String> {
        let mut total = Amount::ZERO;
        for l in &self.lines {
            if l.amount.trim().is_empty() {
                continue;
            }
            total += Amount::parse(&l.amount).ok_or_else(|| crate::trf!("“{}” is not an amount", l.amount.trim()))?;
        }
        Ok(total)
    }

    /// Validates and converts the form, from the point of view of `register`.
    pub fn to_input(&self, register: AccountId) -> Result<TxnInput, String> {
        let parse = |s: &str, what: &str| -> Result<Amount, String> {
            if s.trim().is_empty() {
                return Err(crate::trf!("Enter {what}."));
            }
            Amount::parse(s).ok_or_else(|| crate::trf!("“{}” is not an amount.", s.trim()))
        };
        let mut input = TxnInput::new(self.account, self.date, Amount::ZERO);
        input.number = self.number.trim().to_string();
        input.payee = self.payee.trim().to_string();
        input.memo = self.memo.trim().to_string();
        input.status = self.status;
        match self.kind {
            Kind::Transfer => {
                if self.from == 0 || self.to == 0 {
                    return Err(crate::i18n::t("Choose both accounts of the transfer.").into());
                }
                if self.from == self.to {
                    return Err(crate::i18n::t("A transfer needs two different accounts.").into());
                }
                let amt = parse(&self.amount, crate::i18n::t("the amount"))?;
                let received =
                    if self.received.trim().is_empty() { None } else { Some(parse(&self.received, crate::i18n::t("the amount received"))?) };
                if self.to == register || (self.to == self.account && self.from != register) {
                    input.account = self.to;
                    input.amount = amt;
                    input.target = Target::Transfer(self.from);
                    input.transfer_amount = received.map(|r| -r);
                } else {
                    input.account = self.from;
                    input.amount = -amt;
                    input.target = Target::Transfer(self.to);
                    input.transfer_amount = received;
                }
            }
            Kind::Payment | Kind::Deposit => {
                let sign = self.kind.sign();
                if self.split {
                    for l in &self.lines {
                        if l.amount.trim().is_empty() {
                            if l.target != Target::None || !l.memo.trim().is_empty() {
                                return Err(crate::i18n::t("Every split line needs an amount.").into());
                            }
                            continue;
                        }
                        let a = parse(&l.amount, crate::i18n::t("an amount"))?;
                        input.lines.push(LineInput { target: l.target.clone(), amount: Amount(a.0 * sign), memo: l.memo.trim().to_string() });
                    }
                    if input.lines.is_empty() {
                        return Err(crate::i18n::t("A split needs at least one line.").into());
                    }
                    input.amount = input.lines.iter().map(|l| l.amount).sum();
                } else {
                    let a = parse(&self.amount, crate::i18n::t("the amount"))?;
                    input.amount = Amount(a.0 * sign);
                    input.target = self.target.clone();
                }
            }
        }
        Ok(input)
    }

    /// AutoComplete: copies the last entry for the payee (new entries only).
    fn autofill(&mut self, book: &Book, fmt: &Fmt) {
        if self.editing.is_some() {
            return;
        }
        let Some(last) = book.last_for_payee(&self.payee, self.account) else { return };
        let keep = (self.date, self.number.clone(), self.account, self.amount.clone());
        let mut f = TxnForm::from_input(None, &last, fmt);
        f.date = keep.0;
        f.number = keep.1;
        f.account = keep.2;
        if f.kind == Kind::Transfer && f.from != keep.2 && f.to != keep.2 {
            f.from = keep.2;
        }
        if !keep.3.trim().is_empty() {
            f.amount = keep.3;
        }
        f.payee = self.payee.clone();
        *self = f;
    }

    pub fn reset(&mut self) {
        let keep = (self.account, self.date, self.kind);
        *self = TxnForm::new(keep.0, keep.1);
        if keep.2 != Kind::Transfer {
            self.kind = keep.2;
        }
        self.focus_payee = true;
    }
}

/// Where the form is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    /// Below a register: the account is the register's, with action buttons.
    Register,
    /// In a dialog (bills): with an account picker; the dialog draws its own
    /// buttons (Enter still submits).
    Dialog,
}

/// Draws the form. `register` is the account whose register hosts it.
pub fn show(ui: &mut Ui, book: &Book, fmt: &Fmt, f: &mut TxnForm, register: AccountId, id: &str, host: Host) -> FormAction {
    let show_account = host == Host::Dialog;
    let buttons = host == Host::Register;
    let p = pal(ui);
    let mut action = FormAction::None;
    let mut enter = false;
    let mut committed = |r: &egui::Response, ui: &Ui| {
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            enter = true;
        }
    };

    // Kind tabs.
    ui.horizontal(|ui| {
        for k in [Kind::Payment, Kind::Deposit, Kind::Transfer] {
            let selected = f.kind == k;
            let text = RichText::new(k.label()).size(13.5);
            if ui.add(egui::Button::selectable(selected, if selected { text.strong().color(p.accent) } else { text })).clicked() && !selected {
                if k == Kind::Transfer {
                    f.split = false;
                    if f.from == 0 {
                        f.from = f.account;
                    }
                    if f.to == f.from || f.to == 0 {
                        f.to = forms::transfer_accounts(book, f.from).first().map_or(0, |a| a.id);
                    }
                }
                f.kind = k;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(tid) = f.editing {
                let root_acct = book.editable_root(tid).and_then(|r| book.txn(r)).map(|t| t.account);
                let note = match root_acct {
                    Some(a) if a != register && f.kind != Kind::Transfer => {
                        crate::trf!("Editing a split entry of “{}”", book.account(a).map_or("?", |a| a.name.as_str()))
                    }
                    _ => crate::i18n::t("Editing the selected transaction").to_string(),
                };
                ui.label(RichText::new(note).size(12.0).color(p.warning));
            }
        });
    });
    ui.add_space(6.0);

    let w = ui.available_width();
    let gap = ui.spacing().item_spacing.x;
    let date_w = 128.0;
    let num_w = 64.0;
    let amt_w = 120.0;
    let status_w = 132.0;

    // Row 1: account (templates), date, number, payee / accounts, amount.
    ui.horizontal_top(|ui| {
        if show_account {
            ui.vertical(|ui| {
                caption(ui, crate::i18n::t("Account"));
                let accounts: Vec<_> = book.accounts().iter().filter(|a| !a.closed && a.kind != mny_model::AccountKind::Investment).collect();
                let mut acct = f.account;
                if forms::account_combo(ui, (id, "acct"), crate::i18n::t("Account"), book, &mut acct, &accounts, 150.0) {
                    if f.from == f.account {
                        f.from = acct;
                    }
                    f.account = acct;
                }
            });
        }
        ui.vertical(|ui| {
            ui.set_width(date_w);
            caption(ui, crate::i18n::t("Date"));
            forms::date_edit(ui, (id, "date"), crate::i18n::t("Date"), &mut f.date, fmt);
        });
        ui.vertical(|ui| {
            caption(ui, crate::i18n::t("N°"));
            let r = ui.add(egui::TextEdit::singleline(&mut f.number).desired_width(num_w)).accessible_name(crate::i18n::t("Number"));
            committed(&r, ui);
        });
        let rest = (ui.available_width() - amt_w - gap * 2.0).max(160.0);
        ui.vertical(|ui| {
            caption(ui, if f.kind == Kind::Transfer { crate::i18n::t("Payee (optional)") } else { crate::i18n::t("Payee") });
            let (r, picked) = forms::payee_edit(
                ui,
                (id, "payee"),
                crate::i18n::t("Payee"),
                book,
                &mut f.payee,
                rest,
                crate::i18n::t("Who was paid / who paid you"),
            );
            if f.focus_payee {
                r.request_focus();
                f.focus_payee = false;
            }
            if picked.is_some() {
                f.autofill(book, fmt);
            }
            committed(&r, ui);
        });
        ui.vertical(|ui| {
            caption(ui, crate::i18n::t("Amount"));
            if f.split && f.kind != Kind::Transfer {
                let total = f.split_total().unwrap_or_default();
                ui.add_sized([amt_w, 20.0], egui::Label::new(RichText::new(fmt.amount(total)).strong()));
            } else {
                let r = ui
                    .add(egui::TextEdit::singleline(&mut f.amount).desired_width(amt_w).align(egui::Align2::RIGHT_CENTER).hint_text("0,00"))
                    .accessible_name(crate::i18n::t("Amount"));
                committed(&r, ui);
            }
        });
    });
    ui.add_space(4.0);

    // Row 2: category / transfer accounts, memo, status.
    ui.horizontal_top(|ui| {
        let left_w = ((w - status_w) * 0.45).max(220.0);
        match f.kind {
            Kind::Transfer => {
                let accts: Vec<_> = book.accounts().iter().filter(|a| !a.closed && a.kind != mny_model::AccountKind::Investment).collect();
                let half = (left_w - gap) / 2.0 - 4.0;
                ui.vertical(|ui| {
                    caption(ui, crate::i18n::t("From"));
                    forms::account_combo(ui, (id, "from"), crate::i18n::t("From"), book, &mut f.from, &accts, half);
                });
                ui.vertical(|ui| {
                    caption(ui, crate::i18n::t("To"));
                    forms::account_combo(ui, (id, "to"), crate::i18n::t("To"), book, &mut f.to, &accts, half);
                });
            }
            _ => {
                ui.vertical(|ui| {
                    caption(ui, crate::i18n::t("Category"));
                    ui.horizontal(|ui| {
                        if f.split {
                            ui.allocate_ui_with_layout(egui::vec2(left_w - 70.0, 22.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_min_width(left_w - 70.0);
                                ui.label(RichText::new(crate::trf!("Split into {} lines — see below", f.lines.len())).italics());
                            });
                        } else {
                            let choices = forms::target_choices(book, Some(f.account), None);
                            if let Some(t) = forms::picker(
                                ui,
                                (id, "cat"),
                                crate::i18n::t("Category"),
                                &forms::target_label(book, &f.target),
                                &choices,
                                left_w - 70.0,
                            ) {
                                f.target = t;
                            }
                        }
                        let split_btn = ui
                            .add(egui::Button::selectable(f.split, crate::i18n::t("Split…")))
                            .on_hover_text(crate::i18n::t("Divide this entry among several categories"));
                        if split_btn.clicked() {
                            f.split = !f.split;
                            if f.split && f.lines.is_empty() {
                                f.lines.push(LineForm { target: f.target.clone(), amount: f.amount.clone(), memo: String::new() });
                                f.lines.push(LineForm::default());
                            } else if !f.split {
                                // Back to a single category: keep the total.
                                if let Ok(t) = f.split_total() {
                                    f.amount = fmt.amount_input(t);
                                }
                                f.target = f.lines.first().map(|l| l.target.clone()).unwrap_or_default();
                                f.lines.clear();
                            }
                        }
                    });
                });
            }
        }
        let memo_w = (ui.available_width() - status_w - gap).max(120.0);
        ui.vertical(|ui| {
            caption(ui, crate::i18n::t("Memo"));
            let r = ui.add(egui::TextEdit::singleline(&mut f.memo).desired_width(memo_w)).accessible_name(crate::i18n::t("Memo"));
            committed(&r, ui);
        });
        ui.vertical(|ui| {
            caption(ui, crate::i18n::t("Status"));
            let text = match f.status {
                Status::Uncleared => crate::i18n::t("Not cleared"),
                Status::Cleared => crate::i18n::t("Cleared"),
                Status::Reconciled => crate::i18n::t("Reconciled"),
            };
            forms::combo(ui, (id, "status"), crate::i18n::t("Status"), text, status_w - 8.0, |ui| {
                ui.selectable_value(&mut f.status, Status::Uncleared, crate::i18n::t("Not cleared"));
                ui.selectable_value(&mut f.status, Status::Cleared, crate::i18n::t("Cleared"));
                ui.selectable_value(&mut f.status, Status::Reconciled, crate::i18n::t("Reconciled"));
            });
        });
    });

    // Cross-currency transfer: amount received.
    if f.kind == Kind::Transfer {
        let (ca, cb) = (book.account_currency(f.from).map(|c| c.id), book.account_currency(f.to).map(|c| c.id));
        if ca.is_some() && cb.is_some() && ca != cb {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let sym = book.account_currency(f.to).map_or("", |c| c.symbol());
                ui.label(weak(ui, crate::trf!("Amount received in “{}” ({sym})", book.account(f.to).map_or("?", |a| a.name.as_str()))));
                let r = ui
                    .add(egui::TextEdit::singleline(&mut f.received).desired_width(amt_w).align(egui::Align2::RIGHT_CENTER).hint_text("converted"))
                    .accessible_name(crate::i18n::t("Amount received"));
                committed(&r, ui);
            });
        }
    }

    // Split lines.
    if f.split && f.kind != Kind::Transfer {
        ui.add_space(6.0);
        let choices = forms::target_choices(book, Some(f.account), None);
        let cat_w = ((w - amt_w - 40.0) * 0.5).max(200.0);
        let mut remove = None;
        egui::Grid::new((id, "lines")).num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label(weak(ui, crate::i18n::t("Category")).size(11.5));
            ui.label(weak(ui, crate::i18n::t("Memo")).size(11.5));
            ui.label(weak(ui, crate::i18n::t("Amount")).size(11.5));
            ui.label("");
            ui.end_row();
            for (i, l) in f.lines.iter_mut().enumerate() {
                if let Some(t) = forms::picker(
                    ui,
                    (id, "line", i),
                    &crate::trf!("Line {} category", i + 1),
                    &forms::target_label(book, &l.target),
                    &choices,
                    cat_w,
                ) {
                    l.target = t;
                }
                let r = ui
                    .add_sized([(w - cat_w - amt_w - 80.0).max(100.0), 22.0], egui::TextEdit::singleline(&mut l.memo))
                    .accessible_name(crate::trf!("Line {} memo", i + 1));
                committed(&r, ui);
                let r = ui
                    .add_sized([amt_w, 22.0], egui::TextEdit::singleline(&mut l.amount).align(egui::Align2::RIGHT_CENTER))
                    .accessible_name(crate::trf!("Line {} amount", i + 1));
                committed(&r, ui);
                if ui.small_button("✕").on_hover_text(crate::i18n::t("Remove line")).clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            f.lines.remove(i);
        }
        ui.horizontal(|ui| {
            if ui.small_button(crate::i18n::t("+ Add line")).clicked() {
                f.lines.push(LineForm::default());
            }
            ui.label(
                weak(ui, crate::i18n::t("Lines with the opposite sign (e.g. a refund within a payment) are entered as negative amounts.")).size(11.0),
            );
        });
    }

    forms::error_line(ui, &f.error);
    if buttons {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if f.editing.is_some() && forms::danger(ui, crate::i18n::t("🗑 Delete")).clicked() {
                action = FormAction::Delete;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if f.editing.is_some() { crate::i18n::t("Save changes") } else { crate::i18n::t("Enter") };
                if forms::primary(ui, label).on_hover_text(crate::i18n::t("Enter ⏎")).clicked() {
                    enter = true;
                }
                if ui.button(if f.editing.is_some() { crate::i18n::t("Cancel") } else { crate::i18n::t("Clear") }).clicked() {
                    action = FormAction::Cancel;
                }
            });
        });
    }

    if enter && action == FormAction::None {
        match f.to_input(register) {
            Ok(input) => action = FormAction::Submit(input),
            Err(e) => f.error = Some(e),
        }
    }
    action
}
