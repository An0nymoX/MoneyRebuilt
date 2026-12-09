//! All accounts, grouped, with the account dialog (create, edit, close,
//! delete).

use chrono::NaiveDate;
use eframe::egui::{self, Align, Layout, RichText, Ui};
use mny_model::{AccountGroup, AccountId, AccountInput, AccountKind, Amount, CurrencyId};

use crate::app::{Action, Doc, Outcome};
use crate::forms;
use crate::theme::pal;
use crate::views::register::kind_label;
use crate::views::{Nav, group_name, header};
use crate::widgets::{card, money_rich, weak};

#[derive(Default)]
pub struct AccountsState {
    show_closed: bool,
    dialog: Option<AccountDialog>,
    loan: Option<crate::views::loans::LoanDialog>,
}

impl AccountsState {
    pub fn open_new(&mut self) {
        self.dialog = Some(AccountDialog::new());
    }
}

struct AccountDialog {
    editing: Option<AccountId>,
    name: String,
    kind: AccountKind,
    currency: Option<CurrencyId>,
    opening: String,
    opened: Option<NaiveDate>,
    number: String,
    limit: String,
    comment: String,
    favorite: bool,
    related: Option<AccountId>,
    closed: bool,
    error: Option<String>,
    confirm_delete: bool,
}

const KINDS: [AccountKind; 7] = [
    AccountKind::Bank,
    AccountKind::CreditCard,
    AccountKind::Cash,
    AccountKind::Investment,
    AccountKind::Asset,
    AccountKind::Loan,
    AccountKind::Liability,
];

fn kind_help(k: AccountKind) -> &'static str {
    match k {
        AccountKind::Bank => crate::i18n::t("Checking or savings account"),
        AccountKind::CreditCard => crate::i18n::t("Card with a statement to pay off"),
        AccountKind::Cash => crate::i18n::t("Wallet, petty cash"),
        AccountKind::Investment => crate::i18n::t("Brokerage, PEA, retirement: shares and their cash"),
        AccountKind::Asset => crate::i18n::t("House, car, valuables"),
        AccountKind::Loan => crate::i18n::t("Mortgage or loan you repay"),
        AccountKind::Liability => crate::i18n::t("Other money you owe"),
        AccountKind::Other(_) => "",
    }
}

impl AccountDialog {
    fn new() -> Self {
        AccountDialog {
            editing: None,
            name: String::new(),
            kind: AccountKind::Bank,
            currency: None,
            opening: String::new(),
            opened: None,
            number: String::new(),
            limit: String::new(),
            comment: String::new(),
            favorite: false,
            related: None,
            closed: false,
            error: None,
            confirm_delete: false,
        }
    }

    fn edit(doc: &Doc, id: AccountId) -> Option<Self> {
        let a = doc.book.account(id)?;
        let i = AccountInput::from_account(a);
        Some(AccountDialog {
            editing: Some(id),
            name: i.name,
            kind: i.kind,
            currency: i.currency,
            opening: if i.opening_balance.is_zero() { String::new() } else { doc.fmt.amount_input(i.opening_balance) },
            opened: i.opened,
            number: i.number,
            limit: i.credit_limit.map(|l| doc.fmt.amount_input(l)).unwrap_or_default(),
            comment: i.comment,
            favorite: i.favorite,
            related: i.related,
            closed: a.closed,
            error: None,
            confirm_delete: false,
        })
    }

    fn input(&self) -> Result<AccountInput, String> {
        let mut i = AccountInput::new(&self.name, self.kind);
        i.currency = self.currency;
        i.opening_balance = if self.opening.trim().is_empty() {
            Amount::ZERO
        } else {
            Amount::parse(&self.opening).ok_or(crate::i18n::t("The opening balance is not an amount."))?
        };
        i.opened = self.opened;
        i.number = self.number.clone();
        i.comment = self.comment.clone();
        i.favorite = self.favorite;
        i.related = if matches!(self.kind, AccountKind::Loan | AccountKind::Liability) { self.related } else { None };
        i.credit_limit = if self.kind == AccountKind::CreditCard && !self.limit.trim().is_empty() {
            Some(Amount::parse(&self.limit).ok_or(crate::i18n::t("The credit limit is not an amount."))?)
        } else {
            None
        };
        Ok(i)
    }
}

pub fn show(ui: &mut Ui, doc: &mut Doc, st: &mut AccountsState) -> Option<Action> {
    let mut action = None;
    let mut edit: Option<AccountId> = None;
    let mut new_loan = false;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = pal(ui);
        header(ui, crate::i18n::t("Accounts"), &crate::trf!("{} accounts", book.top_level_accounts().len()));
        ui.horizontal(|ui| {
            ui.checkbox(&mut st.show_closed, crate::i18n::t("Show closed accounts"));
            if doc.editable {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if forms::primary(ui, crate::i18n::t("+ New account")).clicked() {
                        st.open_new();
                    }
                    if ui.button(crate::i18n::t("+ New loan")).clicked() {
                        new_loan = true;
                    }
                });
            }
        });
        ui.add_space(10.0);
        if book.accounts().is_empty() {
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new(crate::i18n::t("No accounts yet")).size(16.0).strong());
                ui.label(weak(ui, crate::i18n::t("Create your first account — usually your main checking account — with “+ New account”.")));
            });
        }

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for group in AccountGroup::ALL {
                let accts: Vec<_> =
                    book.top_level_accounts().into_iter().filter(|a| a.kind.group() == group && (st.show_closed || !a.closed)).collect();
                if accts.is_empty() {
                    continue;
                }
                let total: Amount = accts.iter().filter(|a| !a.is_watch_list()).filter_map(|a| book.account_value_default(a.id, doc.as_of)).sum();
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(group_name(group)).size(16.0).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(money_rich(p, fmt, total, doc.default_sym()).size(16.0).strong());
                        });
                    });
                    ui.add_space(6.0);
                    let ncols = if doc.editable { 6 } else { 5 };
                    egui::Grid::new(("accts", group_name(group))).num_columns(ncols).striped(true).spacing([24.0, 7.0]).show(ui, |ui| {
                        for h in [
                            crate::i18n::t("Account"),
                            crate::i18n::t("Transactions"),
                            crate::i18n::t("Last activity"),
                            crate::i18n::t("Currency"),
                            crate::i18n::t("Balance"),
                        ] {
                            ui.label(weak(ui, h).size(12.0).strong());
                        }
                        if doc.editable {
                            ui.label("");
                        }
                        ui.end_row();
                        for a in accts {
                            ui.horizontal(|ui| {
                                if ui.link(RichText::new(&a.name).strong()).clicked() {
                                    action = Some(Action::Nav(Nav::Register(a.id)));
                                }
                                if a.favorite {
                                    ui.label(RichText::new("★").color(p.warning).size(12.0));
                                }
                                if a.closed {
                                    ui.label(weak(ui, crate::i18n::t("(closed)")));
                                }
                            });
                            let n = book.transactions_for(a.id).count();
                            ui.label(weak(ui, n.to_string()));
                            let last = book.transactions_for(a.id).last().map(|t| fmt.date(t.date)).unwrap_or_else(|| "—".into());
                            ui.label(weak(ui, last));
                            ui.label(weak(ui, book.account_currency(a.id).map_or("", |c| c.iso.as_str())));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if a.is_watch_list() {
                                    ui.label(weak(ui, crate::i18n::t("watch list")));
                                } else {
                                    ui.label(money_rich(p, fmt, book.account_value(a.id, doc.as_of), doc.sym(a.id)));
                                }
                            });
                            if doc.editable && ui.small_button(crate::i18n::t("✏ Edit")).clicked() {
                                edit = Some(a.id);
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(12.0);
            }
        });
    }
    if let Some(id) = edit {
        st.dialog = AccountDialog::edit(doc, id);
    }
    if new_loan {
        st.loan = Some(crate::views::loans::LoanDialog::new(doc));
    }
    if let Some(a) = dialog(ui.ctx(), doc, st) {
        action = Some(a);
    }
    if let Some(a) = crate::views::loans::dialog(ui.ctx(), doc, &mut st.loan) {
        action = Some(a);
    }
    action
}

fn dialog(ctx: &egui::Context, doc: &mut Doc, st: &mut AccountsState) -> Option<Action> {
    let d = st.dialog.as_mut()?;
    #[derive(PartialEq)]
    enum Do {
        Nothing,
        Save,
        Cancel,
        ToggleClosed,
        Delete,
    }
    let mut what = Do::Nothing;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let title = if d.editing.is_some() { crate::i18n::t("Account settings") } else { crate::i18n::t("New account") };
        let res = forms::dialog(ctx, "account_dialog", title, 480.0, |ui| {
            egui::Grid::new("acct_grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label(weak(ui, crate::i18n::t("Name")));
                ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(300.0).hint_text(crate::i18n::t("e.g. Main checking")))
                    .accessible_name(crate::i18n::t("Account name"));
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Type")));
                let investment_locked = d.editing.is_some() && d.kind == AccountKind::Investment;
                ui.add_enabled_ui(!investment_locked, |ui| {
                    forms::combo(ui, "acct_kind", crate::i18n::t("Account type"), kind_label(d.kind), 300.0, |ui| {
                        for k in KINDS {
                            if d.editing.is_some() && k == AccountKind::Investment {
                                continue;
                            }
                            ui.selectable_value(&mut d.kind, k, crate::trf!("{} — {}", kind_label(k), kind_help(k)));
                        }
                    });
                });
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Currency")));
                let cur_name = |c: Option<CurrencyId>| {
                    c.or(book.info().default_currency)
                        .and_then(|c| book.currency(c))
                        .map_or(crate::i18n::t("(default)").to_string(), |c| crate::trf!("{} ({})", c.name, c.iso))
                };
                forms::combo(ui, "acct_cur", crate::i18n::t("Currency"), cur_name(d.currency), 300.0, |ui| {
                    let mut list: Vec<_> = book.currencies().iter().filter(|c| !c.hidden || Some(c.id) == d.currency).collect();
                    list.sort_by_key(|c| (Some(c.id) != book.info().default_currency, c.name.to_lowercase()));
                    for c in list {
                        ui.selectable_value(&mut d.currency, Some(c.id), crate::trf!("{} ({})", c.name, c.iso));
                    }
                });
                ui.end_row();
                if d.kind != AccountKind::Investment {
                    let label = match d.kind {
                        AccountKind::Loan | AccountKind::Liability | AccountKind::CreditCard => crate::i18n::t("Opening balance (owed: negative)"),
                        _ => crate::i18n::t("Opening balance"),
                    };
                    ui.label(weak(ui, label));
                    ui.add(egui::TextEdit::singleline(&mut d.opening).desired_width(140.0).align(egui::Align2::RIGHT_CENTER).hint_text("0,00"))
                        .accessible_name(crate::i18n::t("Opening balance"));
                    ui.end_row();
                }
                ui.label(weak(ui, crate::i18n::t("Opened on")));
                ui.horizontal(|ui| {
                    let mut has = d.opened.is_some();
                    if ui.checkbox(&mut has, "").accessible_name(crate::i18n::t("Has an opening date")).changed() {
                        d.opened = if has { Some(doc.as_of) } else { None };
                    }
                    if let Some(date) = &mut d.opened {
                        forms::date_edit(ui, "acct_opened", crate::i18n::t("Opened on"), date, fmt);
                    } else {
                        ui.label(weak(ui, crate::i18n::t("not set")));
                    }
                });
                ui.end_row();
                if d.kind == AccountKind::CreditCard {
                    ui.label(weak(ui, crate::i18n::t("Credit limit")));
                    ui.add(egui::TextEdit::singleline(&mut d.limit).desired_width(140.0).align(egui::Align2::RIGHT_CENTER))
                        .accessible_name(crate::i18n::t("Credit limit"));
                    ui.end_row();
                }
                if matches!(d.kind, AccountKind::Loan | AccountKind::Liability) {
                    ui.label(weak(ui, crate::i18n::t("Financed asset")));
                    let assets: Vec<_> = book.accounts().iter().filter(|a| a.kind == AccountKind::Asset).collect();
                    let text = d.related.and_then(|r| book.account(r)).map_or(crate::i18n::t("(none)").to_string(), |a| a.name.clone());
                    forms::combo(ui, "acct_rel", crate::i18n::t("Financed asset"), text, 300.0, |ui| {
                        ui.selectable_value(&mut d.related, None, crate::i18n::t("(none)"));
                        for a in assets {
                            ui.selectable_value(&mut d.related, Some(a.id), &a.name);
                        }
                    });
                    ui.end_row();
                }
                ui.label(weak(ui, crate::i18n::t("Account number")));
                ui.add(egui::TextEdit::singleline(&mut d.number).desired_width(300.0)).accessible_name(crate::i18n::t("Account number"));
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Comment")));
                ui.add(egui::TextEdit::multiline(&mut d.comment).desired_width(300.0).desired_rows(2)).accessible_name(crate::i18n::t("Comment"));
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut d.favorite, crate::i18n::t("Favourite account ★"));
                ui.end_row();
            });
            if d.kind == AccountKind::Investment && d.editing.is_none() {
                ui.label(
                    weak(ui, crate::i18n::t("A linked cash account is created to hold the money of purchases, sales and dividends.")).size(11.5),
                );
            }
            forms::error_line(ui, &d.error);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if d.editing.is_some() {
                    if ui
                        .button(if d.closed { crate::i18n::t("Reopen account") } else { crate::i18n::t("Close account") })
                        .on_hover_text(crate::i18n::t("Closed accounts are hidden from lists but keep their history"))
                        .clicked()
                    {
                        what = Do::ToggleClosed;
                    }
                    if d.confirm_delete {
                        if forms::danger(ui, crate::i18n::t("Really delete?")).clicked() {
                            what = Do::Delete;
                        }
                    } else if forms::danger(ui, crate::i18n::t("Delete")).clicked() {
                        d.confirm_delete = true;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if forms::primary(ui, if d.editing.is_some() { crate::i18n::t("Save") } else { crate::i18n::t("Create account") }).clicked() {
                        what = Do::Save;
                    }
                    if ui.button(crate::i18n::t("Cancel")).clicked() {
                        what = Do::Cancel;
                    }
                });
            });
        });
        if res.dismissed {
            what = Do::Cancel;
        }
    }
    match what {
        Do::Nothing => None,
        Do::Cancel => {
            st.dialog = None;
            None
        }
        Do::ToggleClosed => {
            let id = d.editing?;
            let closed = !d.closed;
            match doc.apply(if closed { crate::i18n::t("close account") } else { crate::i18n::t("reopen account") }, |b| {
                b.set_account_closed(id, closed).map(|_| Outcome::Done)
            }) {
                Ok(_) => {
                    st.dialog = None;
                    None
                }
                Err(e) => {
                    d.error = Some(e);
                    None
                }
            }
        }
        Do::Delete => {
            let id = d.editing?;
            match doc.apply(crate::i18n::t("delete account"), |b| b.delete_account(id).map(|_| Outcome::Done)) {
                Ok(_) => {
                    st.dialog = None;
                    Some(Action::Nav(Nav::Accounts))
                }
                Err(e) => {
                    d.error = Some(e);
                    d.confirm_delete = false;
                    None
                }
            }
        }
        Do::Save => {
            let input = match d.input() {
                Ok(i) => i,
                Err(e) => {
                    d.error = Some(e);
                    return None;
                }
            };
            let result = match d.editing {
                Some(id) => doc.apply(crate::i18n::t("edit account"), |b| b.update_account(id, &input).map(|_| Outcome::Account(id))),
                None => doc.apply(crate::i18n::t("new account"), |b| b.add_account(&input).map(Outcome::Account)),
            };
            match result {
                Ok(Outcome::Account(id)) => {
                    let new = d.editing.is_none();
                    st.dialog = None;
                    new.then_some(Action::Nav(Nav::Register(id)))
                }
                Ok(_) => {
                    st.dialog = None;
                    None
                }
                Err(e) => {
                    d.error = Some(e);
                    None
                }
            }
        }
    }
}
