//! Account register: virtualised transaction table with running balance, the
//! entry form, reconciliation, and the investment account view.

use chrono::NaiveDate;
use eframe::egui::{self, Align, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use mny_model::edit::EditError;
use mny_model::performance::open_positions;
use mny_model::reconcile::Reconciliation;
use mny_model::report::PeriodPreset;
use mny_model::{AccountId, AccountKind, Amount, Book, InvestAction, SecurityId, Status, Transaction, TxnId, TxnInput};

use crate::app::{Action, Doc, Outcome};
use crate::forms;
use crate::theme::pal;
use crate::views::txn_form::{self, FormAction, TxnForm};
use crate::widgets::{self, card, money_rich, section_title, weak};

/// The date presets the register offers.
const RANGES: [PeriodPreset; 4] = [PeriodPreset::AllDates, PeriodPreset::Last12Months, PeriodPreset::ThisYear, PeriodPreset::LastYear];

pub struct RegisterState {
    filter: String,
    range: PeriodPreset,
    selected: Option<TxnId>,
    cache: Option<Cache>,
    scrolled_for: Option<AccountId>,
    form: Option<TxnForm>,
    form_h: f32,
    scroll_to: Option<TxnId>,
    reconcile: Option<Reconcile>,
    trade: Option<TradeForm>,
    import: Option<crate::views::import::ImportDialog>,
    unreconcile: Option<Unreconcile>,
}

/// An Unreconcile waiting for the user's confirmation.
enum Unreconcile {
    /// Asked for from the row's context menu or its R marker.
    Only(TxnId),
    /// An edit refused because a Leg is Reconciled: Unreconcile, then save it.
    Edit(TxnId, Box<TxnInput>),
    /// A delete refused for the same reason.
    Delete(TxnId),
}

impl Default for RegisterState {
    fn default() -> Self {
        RegisterState {
            filter: String::new(),
            range: PeriodPreset::AllDates,
            selected: None,
            cache: None,
            scrolled_for: None,
            form: None,
            form_h: 0.0,
            scroll_to: None,
            reconcile: None,
            trade: None,
            import: None,
            unreconcile: None,
        }
    }
}

impl RegisterState {
    /// Shows transaction `id` of `acct`: filters cleared, scrolled to and
    /// selected (in the form when the file is editable).
    pub fn reveal(&mut self, doc: &Doc, acct: AccountId, id: TxnId) {
        self.filter.clear();
        self.range = PeriodPreset::AllDates;
        self.reconcile = None;
        self.trade = None;
        self.unreconcile = None;
        self.scrolled_for = Some(acct);
        self.selected = Some(id);
        self.scroll_to = Some(id);
        self.form = Some(match doc.book.input_for(id) {
            Ok(input) if doc.editable => TxnForm::from_input(Some(id), &input, &doc.fmt),
            _ => TxnForm::new(acct, doc.as_of),
        });
    }

    /// Opens the import preview (statement dropped on the window).
    pub fn open_import(&mut self, d: crate::views::import::ImportDialog) {
        self.import = Some(d);
    }
}

struct Cache {
    key: (AccountId, String, PeriodPreset, u64),
    /// (transaction id, running balance after it); read through `Book::txn`,
    /// so an edit that reorders the book cannot shift the rows.
    rows: Vec<(TxnId, Amount)>,
    total: usize,
}

impl Cache {
    /// The register lines of `acct` that fall in `range` and match `needle`.
    fn build(doc: &Doc, acct: AccountId, needle: &str, range: PeriodPreset, key: (AccountId, String, PeriodPreset, u64)) -> Cache {
        let book = &doc.book;
        let all = book.register(acct);
        let total = all.len();
        let period = range.period(doc.as_of, book);
        let rows = all.into_iter().filter(|(id, _)| book.txn(*id).is_some_and(|t| period.contains(t.date) && matches(doc, t, needle))).collect();
        Cache { key, rows, total }
    }

    /// Row `i`: its transaction and the running balance after it.
    fn row<'b>(&self, book: &'b Book, i: usize) -> Option<(&'b Transaction, Amount)> {
        let (id, bal) = *self.rows.get(i)?;
        Some((book.txn(id)?, bal))
    }
}

fn matches(doc: &Doc, t: &Transaction, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let book = &doc.book;
    let hay = [
        book.payee_name(t.payee).to_lowercase(),
        crate::i18n::tr_dyn(&book.category_label(t)).to_lowercase(),
        t.memo.to_lowercase(),
        t.number.to_lowercase(),
        doc.fmt.amount(t.amount.abs()),
    ];
    hay.iter().any(|h| h.contains(needle))
        || t.splits
            .iter()
            .any(|s| s.memo.to_lowercase().contains(needle) || s.category.is_some_and(|c| book.category_path(c).to_lowercase().contains(needle)))
}

/// What happened in the register this frame, applied once drawing is done.
enum Pending {
    Form(FormAction),
    ToggleCleared(TxnId),
    Select(TxnId),
    Deselect,
    New,
    /// Finish the open Reconciliation (`true`) or postpone it (`false`).
    Reconcile(bool),
    AskUnreconcile(TxnId),
    ConfirmUnreconcile,
    Import,
    Export,
}

pub fn show(ui: &mut Ui, doc: &mut Doc, acct_id: AccountId, st: &mut RegisterState) -> Option<Action> {
    let Some(acct) = doc.book.account(acct_id).cloned() else {
        ui.label(crate::i18n::t("Unknown account."));
        return None;
    };
    let p = pal(ui);
    let editable = doc.editable;

    // A new account: start with an empty form.
    if st.form.as_ref().is_none_or(|f| f.account != acct_id && f.editing.is_none()) || st.scrolled_for != Some(acct_id) {
        if st.scrolled_for != Some(acct_id) {
            st.selected = None;
            st.reconcile = None;
        }
        st.form = Some(TxnForm::new(acct_id, doc.as_of));
    }

    let mut pending: Vec<Pending> = Vec::new();
    if header(ui, doc, &acct) {
        return Some(Action::Nav(crate::views::Nav::Loan(acct_id)));
    }
    ui.add_space(12.0);

    if acct.kind == AccountKind::Investment {
        return investment(ui, doc, acct_id, st);
    }

    // Toolbar.
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut st.filter).hint_text(crate::i18n::t("🔍  Search payee, category, memo, amount…")).desired_width(300.0),
        )
        .accessible_name(crate::i18n::t("Search transactions"));
        if !st.filter.is_empty() && ui.small_button("✕").clicked() {
            st.filter.clear();
        }
        forms::combo(ui, "reg_range", crate::i18n::t("Date range"), forms::preset_label(st.range), 140.0, |ui| {
            for r in RANGES {
                ui.selectable_value(&mut st.range, r, forms::preset_label(r));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(crate::i18n::t("⬆ Export…")).on_hover_text(crate::i18n::t("Save this register as CSV (spreadsheets) or QIF")).clicked() {
                pending.push(Pending::Export);
            }
            if editable {
                if ui.button(crate::i18n::t("⬇ Import…")).on_hover_text(crate::i18n::t("Add the entries of a bank statement (QIF, OFX)")).clicked()
                {
                    pending.push(Pending::Import);
                }
                if ui.button(crate::i18n::t("⚖ Reconcile…")).on_hover_text(crate::i18n::t("Check this account against a bank statement")).clicked()
                {
                    st.reconcile = Some(Reconcile::new(doc, acct_id));
                }
                if ui.button(crate::i18n::t("+ New transaction")).clicked() {
                    pending.push(Pending::New);
                }
            }
        });
    });
    ui.add_space(8.0);

    // Filtered rows (cached).
    let book = &doc.book;
    let needle = st.filter.trim().to_lowercase();
    let key = (acct_id, needle.clone(), st.range, doc.revision);
    if st.cache.as_ref().is_none_or(|c| c.key != key) {
        st.cache = Some(Cache::build(doc, acct_id, &needle, st.range, key));
        if st.selected.is_some_and(|s| book.txn(s).is_none_or(|t| t.account != acct_id)) {
            st.selected = None;
        }
    }
    let cache = st.cache.as_ref().expect("just built");
    let selected_txn = st.selected.and_then(|id| book.txn(id));

    let below = if editable {
        st.form_h + 16.0
    } else if selected_txn.is_some() {
        210.0
    } else {
        0.0
    };
    let table_h = (ui.available_height() - below - 94.0).max(140.0); // card margins, header row, footer
    let scroll_to_end = st.scrolled_for != Some(acct_id);
    st.scrolled_for = Some(acct_id);
    let scroll_row = st.scroll_to.take().and_then(|id| cache.rows.iter().position(|(row, _)| *row == id));

    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        // Cell text must not capture clicks meant for the row.
        ui.style_mut().interaction.selectable_labels = false;
        // Widths are derived from the space available on every frame, so the
        // amount columns can never be pushed out of view. Narrow windows use a
        // compact layout: one signed amount column, no number/memo columns.
        let avail = ui.available_width();
        let compact = avail < 900.0;
        let cols: Vec<Col> = if compact {
            vec![Col::Date, Col::Payee, Col::Category, Col::Status, Col::Amount, Col::Balance]
        } else {
            vec![Col::Date, Col::Num, Col::Payee, Col::Category, Col::Memo, Col::Status, Col::Payment, Col::Deposit, Col::Balance]
        };
        let fixed: f32 = cols.iter().filter_map(|c| c.fixed_width()).sum();
        let spacing = ui.spacing().item_spacing.x * cols.len() as f32 + 14.0; // + scrollbar
        let flex = (avail - fixed - spacing).max(160.0);
        let flex_share: f32 = cols.iter().filter_map(|c| c.flex_share()).sum();
        if scroll_to_end || scroll_row.is_some() {
            // Jump straight to the row: an animated scroll across thousands
            // of rows would visibly crawl. (Scoped to this card.)
            ui.style_mut().scroll_animation = egui::style::ScrollAnimation::none();
        }
        let mut tb = TableBuilder::new(ui)
            .id_salt(("register", acct_id))
            .striped(true)
            .resizable(false)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .min_scrolled_height(0.0)
            .max_scroll_height(table_h);
        for c in &cols {
            let w = c.fixed_width().unwrap_or_else(|| (flex * c.flex_share().unwrap_or(0.0) / flex_share).floor());
            tb = tb.column(Column::exact(w).clip(true));
        }
        if let Some(r) = scroll_row {
            tb = tb.scroll_to_row(r, Some(Align::Center));
        } else if scroll_to_end && !cache.rows.is_empty() {
            tb = tb.scroll_to_row(cache.rows.len() - 1, Some(Align::BOTTOM));
        }
        tb.header(24.0, |mut h| {
            for c in &cols {
                h.col(|ui| {
                    let text = RichText::new(c.title()).size(12.0).strong().color(p.weak);
                    if c.right_aligned() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(text));
                    } else {
                        ui.label(text);
                    }
                });
            }
        })
        .body(|body| {
            body.rows(24.0, cache.rows.len(), |mut row| {
                let Some((t, bal)) = cache.row(book, row.index()) else { return };
                row.set_selected(st.selected == Some(t.id));
                for c in &cols {
                    row.col(|ui| {
                        if cell(ui, doc, t, bal, *c, editable) {
                            pending.push(Pending::ToggleCleared(t.id));
                        }
                    });
                }
                let resp = row.response();
                if resp.clicked() {
                    pending.push(if st.selected == Some(t.id) { Pending::Deselect } else { Pending::Select(t.id) });
                }
                if editable && t.status == Status::Reconciled {
                    resp.context_menu(|ui| {
                        if ui.button(crate::i18n::t("Unreconcile…")).clicked() {
                            pending.push(Pending::AskUnreconcile(t.id));
                            ui.close();
                        }
                    });
                }
            });
        });
    });
    ui.add_space(4.0);
    ui.label(
        weak(
            ui,
            if cache.rows.len() == cache.total {
                crate::trf!("{} transactions", cache.total)
            } else {
                crate::trf!("{} of {} transactions", cache.rows.len(), cache.total)
            },
        )
        .size(11.5),
    );

    let mut action = None;
    if editable {
        ui.add_space(6.0);
        let form = st.form.as_mut().expect("form exists");
        let locked = selected_txn.and_then(|t| trade_owner(doc, t));
        let r = card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(inv) = locked {
                ui.horizontal(|ui| {
                    ui.label(weak(ui, crate::trf!("This entry comes from an investment transaction in “{}”.", inv.1)));
                    if ui.button(crate::i18n::t("Open the investment account →")).clicked() {
                        action = Some(Action::Nav(crate::views::Nav::Register(inv.0)));
                    }
                });
                return FormAction::None;
            }
            txn_form::show(ui, &doc.book, &doc.fmt, form, acct_id, "reg_form", txn_form::Host::Register)
        });
        let h = r.response.rect.height();
        if (h - st.form_h).abs() > 0.5 {
            st.form_h = h;
            ui.ctx().request_repaint();
        }
        pending.push(Pending::Form(r.inner));
    } else if let Some(t) = selected_txn {
        ui.add_space(6.0);
        details(ui, doc, t);
    }

    reconcile_dialog(ui.ctx(), doc, acct_id, st, &mut pending);
    unreconcile_dialog(ui.ctx(), st, &mut pending);
    if let Some(d) = &mut st.import
        && let Some(done) = crate::views::import::dialog(ui.ctx(), doc, acct_id, d)
    {
        st.import = None;
        if let Some(msg) = done {
            action = Some(Action::Toast(msg));
        }
    }

    // Apply what happened.
    for pend in pending {
        match pend {
            Pending::Form(FormAction::None) => {}
            Pending::Form(FormAction::Cancel) | Pending::Deselect => {
                st.selected = None;
                st.form.as_mut().expect("form").reset();
            }
            Pending::New => {
                st.selected = None;
                let f = st.form.as_mut().expect("form");
                *f = TxnForm::new(acct_id, doc.as_of);
                f.focus_payee = true;
            }
            Pending::Select(id) => {
                st.selected = Some(id);
                if editable {
                    let f = st.form.as_mut().expect("form");
                    match doc.book.input_for(id) {
                        Ok(input) => *f = TxnForm::from_input(Some(id), &input, &doc.fmt),
                        Err(e) => f.error = Some(e.to_string()),
                    }
                }
            }
            Pending::Form(FormAction::Submit(input)) => {
                let f = st.form.as_mut().expect("form");
                let mut refused = false;
                let result = match f.editing {
                    Some(id) => doc.apply(crate::i18n::t("edit transaction"), |b| {
                        b.update_transaction(id, &input).inspect_err(|e| refused = *e == EditError::Reconciled).map(|_| Outcome::Txn(id))
                    }),
                    None => doc.apply(crate::i18n::t("new transaction"), |b| b.add_transaction(&input).map(Outcome::Txn)),
                };
                match (result, f.editing) {
                    (Ok(Outcome::Txn(id)), _) => {
                        st.selected = None;
                        f.reset();
                        f.date = input.date;
                        st.scroll_to = Some(id);
                    }
                    (Ok(_), _) => f.reset(),
                    (Err(_), Some(id)) if refused => st.unreconcile = Some(Unreconcile::Edit(id, Box::new(input))),
                    (Err(e), _) => f.error = Some(e),
                }
            }
            Pending::Form(FormAction::Delete) => {
                let f = st.form.as_mut().expect("form");
                if let Some(id) = f.editing {
                    let mut refused = false;
                    match doc.apply(crate::i18n::t("delete transaction"), |b| {
                        b.delete_transaction(id).inspect_err(|e| refused = *e == EditError::Reconciled).map(|_| Outcome::Done)
                    }) {
                        Ok(_) => {
                            st.selected = None;
                            f.reset();
                            action = Some(Action::Toast(crate::i18n::t("Transaction deleted — Ctrl+Z to undo.").into()));
                        }
                        Err(_) if refused => st.unreconcile = Some(Unreconcile::Delete(id)),
                        Err(e) => f.error = Some(e),
                    }
                }
            }
            Pending::ToggleCleared(id) => {
                if let Some(t) = doc.book.txn(id) {
                    let next = if t.status == Status::Uncleared { Status::Cleared } else { Status::Uncleared };
                    let mut refused = false;
                    let _ = doc.apply(crate::i18n::t("mark cleared"), |b| {
                        b.set_status(id, next).inspect_err(|e| refused = *e == EditError::Reconciled).map(|_| Outcome::Done)
                    });
                    if refused {
                        st.unreconcile = Some(Unreconcile::Only(id));
                    }
                }
            }
            Pending::AskUnreconcile(id) => st.unreconcile = Some(Unreconcile::Only(id)),
            Pending::ConfirmUnreconcile => {
                let Some(u) = st.unreconcile.take() else { continue };
                let f = st.form.as_mut().expect("form");
                // Every Reconciled Leg of the group goes back to Cleared, and
                // the refused change is made, in one undo step.
                let unreconcile_all = |b: &mut mny_model::Book, id: TxnId| b.reconciled_legs(id).into_iter().try_for_each(|l| b.unreconcile(l));
                match u {
                    Unreconcile::Only(id) => {
                        match doc.apply(crate::i18n::t("unreconcile"), |b| b.unreconcile(id).map(|_| Outcome::Done)) {
                            Ok(_) => action = Some(Action::Toast(crate::i18n::t("Transaction unreconciled — Ctrl+Z to undo.").into())),
                            Err(e) => action = Some(Action::Toast(e)),
                        }
                        // A form showing it must show its new status.
                        if f.editing == Some(id)
                            && let Ok(input) = doc.book.input_for(id)
                        {
                            *f = TxnForm::from_input(Some(id), &input, &doc.fmt);
                        }
                    }
                    Unreconcile::Edit(id, mut input) => {
                        let result = doc.apply(crate::i18n::t("edit transaction"), |b| {
                            unreconcile_all(b, id)?;
                            if input.status == Status::Reconciled {
                                input.status = Status::Cleared;
                            }
                            b.update_transaction(id, &input).map(|_| Outcome::Txn(id))
                        });
                        match result {
                            Ok(_) => {
                                st.selected = None;
                                f.reset();
                                f.date = input.date;
                                st.scroll_to = Some(id);
                            }
                            Err(e) => f.error = Some(e),
                        }
                    }
                    Unreconcile::Delete(id) => {
                        match doc.apply(crate::i18n::t("delete transaction"), |b| {
                            unreconcile_all(b, id)?;
                            b.delete_transaction(id).map(|_| Outcome::Done)
                        }) {
                            Ok(_) => {
                                st.selected = None;
                                f.reset();
                                action = Some(Action::Toast(crate::i18n::t("Transaction deleted — Ctrl+Z to undo.").into()));
                            }
                            Err(e) => f.error = Some(e),
                        }
                    }
                }
            }
            Pending::Reconcile(finish) => {
                let Some(rec) = st.reconcile.as_ref().map(|r| r.rec.clone()) else { continue };
                let mut n = 0;
                let label = if finish { "reconcile" } else { crate::i18n::t("mark cleared") };
                match doc.apply(label, |b| {
                    n = if finish { rec.finish(b)? } else { rec.postpone(b)? };
                    Ok(Outcome::Done)
                }) {
                    Ok(_) => {
                        st.reconcile = None;
                        action = Some(Action::Toast(if finish {
                            crate::trf!("Account reconciled: {n} transactions marked R.")
                        } else {
                            crate::i18n::t("Reconciliation postponed; checked transactions are marked cleared.").to_string()
                        }));
                    }
                    Err(e) => {
                        if let Some(r) = &mut st.reconcile {
                            r.error = Some(e);
                        }
                    }
                }
            }
            Pending::Import => match crate::views::import::pick(doc, acct_id) {
                Ok(Some(d)) => st.import = Some(d),
                Ok(None) => {}
                Err(e) => action = Some(Action::Toast(e)),
            },
            Pending::Export => {
                if let Some(msg) = crate::views::import::export(doc, acct_id) {
                    action = Some(Action::Toast(msg));
                }
            }
        }
    }
    action
}

/// For a cash-side leg of an investment trade: (investment account, name).
fn trade_owner(doc: &Doc, t: &Transaction) -> Option<(AccountId, String)> {
    let other = doc.book.account(t.transfer?)?;
    let trade = doc.book.txn(t.other_leg?)?;
    (other.kind == AccountKind::Investment && trade.trade.is_some()).then(|| (other.id, other.name.clone()))
}

/// Returns whether the loan details were asked for.
fn header(ui: &mut Ui, doc: &Doc, acct: &mny_model::Account) -> bool {
    let mut loan = false;
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let acct_id = acct.id;
    let sym = doc.sym(acct_id);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(&acct.name).size(24.0).strong());
            ui.horizontal(|ui| {
                widgets::pill(ui, kind_label(acct.kind), p.accent_soft, p.accent);
                if let Some(c) = book.account_currency(acct_id) {
                    ui.label(weak(ui, &c.name).size(12.0));
                }
                if acct.closed {
                    widgets::pill(ui, "closed", p.card_hover, p.weak);
                }
                if let Some(rel) = acct.related.and_then(|r| book.account(r)) {
                    ui.label(weak(ui, crate::i18n::t("linked to")).size(12.0));
                    ui.label(RichText::new(&rel.name).size(12.0));
                }
                if acct.loan.is_some() && ui.link(crate::i18n::t("📉 Loan details")).clicked() {
                    loan = true;
                }
            });
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            ui.vertical(|ui| {
                // An ordinary register ends on its last running balance, future
                // lines included; an investment account is valued as of the day.
                let value = if acct.kind == AccountKind::Investment { book.account_value(acct_id, doc.as_of) } else { book.balance(acct_id) };
                ui.with_layout(Layout::top_down(Align::Max), |ui| {
                    if acct.is_watch_list() {
                        ui.label(weak(ui, crate::i18n::t("Securities followed, no money held")).size(12.0));
                        return;
                    }
                    let caption =
                        if acct.kind == AccountKind::Investment { crate::i18n::t("Value (securities + cash)") } else { crate::i18n::t("Balance") };
                    ui.label(weak(ui, caption).size(12.0));
                    ui.label(money_rich(p, fmt, value, sym).size(24.0).strong());
                    if acct.kind != AccountKind::Investment {
                        let cleared = book.balances(acct_id).cleared;
                        ui.label(weak(ui, crate::trf!("Cleared: {}", fmt.money(cleared, sym))).size(12.0));
                    }
                });
            });
        });
    });
    loan
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
    Date,
    Num,
    Payee,
    Category,
    Memo,
    Status,
    Payment,
    Deposit,
    /// Signed amount (compact layout).
    Amount,
    Balance,
}

impl Col {
    fn title(self) -> &'static str {
        match self {
            Col::Date => crate::i18n::t("Date"),
            Col::Num => crate::i18n::t("N°"),
            Col::Payee => crate::i18n::t("Payee"),
            Col::Category => crate::i18n::t("Category"),
            Col::Memo => crate::i18n::t("Memo"),
            Col::Status => "",
            Col::Payment => crate::i18n::t("Payment"),
            Col::Deposit => crate::i18n::t("Deposit"),
            Col::Amount => crate::i18n::t("Amount"),
            Col::Balance => crate::i18n::t("Balance"),
        }
    }

    fn fixed_width(self) -> Option<f32> {
        match self {
            Col::Date => Some(86.0),
            Col::Num => Some(62.0),
            Col::Status => Some(20.0),
            Col::Payment | Col::Deposit | Col::Amount => Some(104.0),
            Col::Balance => Some(112.0),
            Col::Payee | Col::Category | Col::Memo => None,
        }
    }

    fn flex_share(self) -> Option<f32> {
        match self {
            Col::Payee => Some(0.30),
            Col::Category => Some(0.38),
            Col::Memo => Some(0.32),
            _ => None,
        }
    }

    fn right_aligned(self) -> bool {
        matches!(self, Col::Payment | Col::Deposit | Col::Amount | Col::Balance)
    }
}

/// Draws a cell; returns true when the status marker was clicked.
fn cell(ui: &mut Ui, doc: &Doc, t: &Transaction, balance: Amount, col: Col, editable: bool) -> bool {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let right = |ui: &mut Ui, text: RichText| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(text));
    };
    match col {
        Col::Date => {
            ui.label(RichText::new(fmt.date(t.date)).size(13.0));
        }
        Col::Num => {
            ui.label(weak(ui, &t.number).size(12.5));
        }
        Col::Payee => {
            ui.label(book.payee_name(t.payee));
        }
        Col::Category => {
            let label = crate::i18n::tr_dyn(&book.category_label(t));
            if t.is_split() || t.is_transfer() {
                ui.label(RichText::new(label).italics().color(p.weak));
            } else {
                ui.label(label);
            }
        }
        Col::Memo => {
            ui.label(weak(ui, &t.memo));
        }
        Col::Status => {
            let m = t.status.marker();
            let text = if m.is_empty() {
                RichText::new("·").color(p.weak)
            } else {
                RichText::new(m).strong().color(if m == crate::i18n::t("R") { p.positive } else { p.accent })
            };
            let sense = if editable { Sense::click() } else { Sense::hover() };
            let r = ui.add(egui::Label::new(text.size(11.5)).sense(sense));
            if editable {
                let hint = if t.status == Status::Reconciled {
                    crate::i18n::t("Reconciled: click to unreconcile")
                } else {
                    crate::i18n::t("Click to mark cleared / not cleared")
                };
                return r.on_hover_text(hint).clicked();
            }
        }
        Col::Payment if t.amount.cents() < 0 => right(ui, RichText::new(fmt.amount(t.amount.abs()))),
        Col::Deposit if t.amount.cents() > 0 => right(ui, RichText::new(fmt.amount(t.amount)).color(p.positive)),
        Col::Payment | Col::Deposit => {}
        Col::Amount => {
            let color = if t.amount.cents() > 0 { p.positive } else { p.text };
            right(ui, RichText::new(fmt.amount(t.amount)).color(color));
        }
        Col::Balance => right(ui, money_rich(p, fmt, balance, "").strong()),
    }
    false
}

pub fn kind_label(k: AccountKind) -> &'static str {
    match k {
        AccountKind::Bank => crate::i18n::t("Bank"),
        AccountKind::CreditCard => crate::i18n::t("Credit card"),
        AccountKind::Cash => crate::i18n::t("Cash"),
        AccountKind::Asset => crate::i18n::t("Asset"),
        AccountKind::Liability => crate::i18n::t("Liability"),
        AccountKind::Investment => crate::i18n::t("Investment"),
        AccountKind::Loan => crate::i18n::t("Loan"),
        AccountKind::Other(_) => crate::i18n::t("Other"),
    }
}

fn details(ui: &mut Ui, doc: &Doc, t: &Transaction) {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let sym = doc.sym(t.account);
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(320.0);
                egui::Grid::new("txn_details").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                    let row = |ui: &mut Ui, k: &str, v: RichText| {
                        ui.label(weak(ui, k));
                        ui.label(v);
                        ui.end_row();
                    };
                    row(ui, crate::i18n::t("Date"), RichText::new(fmt.date(t.date)));
                    row(ui, crate::i18n::t("Amount"), money_rich(p, fmt, t.amount, sym).strong());
                    row(ui, crate::i18n::t("Payee"), RichText::new(book.payee_name(t.payee)));
                    row(ui, crate::i18n::t("Category"), RichText::new(crate::i18n::tr_dyn(&book.category_label(t))));
                    if !t.number.is_empty() {
                        row(ui, crate::i18n::t("Number"), RichText::new(&t.number));
                    }
                    let status = match t.status {
                        Status::Uncleared => crate::i18n::t("Not cleared"),
                        Status::Cleared => crate::i18n::t("Cleared"),
                        Status::Reconciled => crate::i18n::t("Reconciled"),
                    };
                    row(ui, crate::i18n::t("Status"), RichText::new(status));
                    if !t.memo.is_empty() {
                        row(ui, crate::i18n::t("Memo"), RichText::new(&t.memo));
                    }
                });
            });
            if t.is_split() {
                ui.separator();
                ui.vertical(|ui| {
                    section_title(ui, &crate::trf!("Split into {} lines", t.splits.len()));
                    egui::Grid::new("txn_splits").num_columns(3).striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
                        for s in &t.splits {
                            let label = match (s.category, s.transfer) {
                                (_, Some(a)) => crate::trf!(
                                    "Transfer {} {}",
                                    if s.amount.is_negative() { "to" } else { "from" },
                                    book.account(a).map_or("?", |a| a.name.as_str())
                                ),
                                (Some(c), None) => book.category_path(c),
                                (None, None) => crate::i18n::t("(uncategorised)").into(),
                            };
                            ui.label(label);
                            ui.label(weak(ui, &s.memo));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(money_rich(p, fmt, s.amount, sym)));
                            ui.end_row();
                        }
                    });
                });
            }
        });
    });
}

// ---- reconciliation --------------------------------------------------------

/// The reconcile dialog's state: the model's Reconciliation, plus the ending
/// balance as typed.
struct Reconcile {
    rec: Reconciliation,
    /// Statement ending balance, as typed.
    ending: String,
    error: Option<String>,
}

impl Reconcile {
    fn new(doc: &Doc, acct: AccountId) -> Self {
        Reconcile { rec: Reconciliation::start(&doc.book, acct, doc.as_of, Amount::ZERO), ending: String::new(), error: None }
    }
}

fn reconcile_dialog(ctx: &egui::Context, doc: &Doc, acct: AccountId, st: &mut RegisterState, pending: &mut Vec<Pending>) {
    let Some(r) = &mut st.reconcile else { return };
    let book = &doc.book;
    let fmt = &doc.fmt;
    let sym = doc.sym(acct);
    let p = crate::theme::palette(ctx.global_style().visuals.dark_mode);
    let opening = r.rec.opening_balance(book);
    let open_items: Vec<&Transaction> = r.rec.open_items(book).collect();
    let cleared = r.rec.cleared_total(book);
    let mut close = false;
    let res = forms::dialog(ctx, ("reconcile", acct), crate::i18n::t("⚖ Reconcile with a statement"), 640.0, |ui| {
        ui.label(weak(
            ui,
            crate::i18n::t("Tick every transaction that appears on your statement. When the difference is zero, finish to mark them reconciled (R)."),
        ));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                forms::caption(ui, crate::i18n::t("Statement date"));
                forms::date_edit(ui, "rec_date", crate::i18n::t("Statement date"), &mut r.rec.date, fmt);
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                forms::caption(ui, crate::i18n::t("Statement ending balance"));
                ui.add(
                    egui::TextEdit::singleline(&mut r.ending)
                        .desired_width(140.0)
                        .align(egui::Align2::RIGHT_CENTER)
                        .hint_text(fmt.amount_input(cleared)),
                )
                .accessible_name(crate::i18n::t("Statement ending balance"));
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                forms::caption(ui, crate::i18n::t("Previously reconciled"));
                ui.label(RichText::new(fmt.money(opening, sym)).strong());
            });
        });
        ui.add_space(8.0);
        let target = Amount::parse(&r.ending);
        if let Some(t) = target {
            r.rec.ending = t;
        }
        ui.horizontal(|ui| {
            if ui.small_button(crate::i18n::t("Tick all up to the statement date")).clicked() {
                let date = r.rec.date;
                for t in open_items.iter().filter(|t| t.date <= date) {
                    // Every open item of the account can be ticked.
                    let _ = r.rec.tick(book, t.id);
                }
            }
            if ui.small_button(crate::i18n::t("Untick all")).clicked() {
                open_items.iter().for_each(|t| r.rec.untick(t.id));
            }
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("rec_items").num_columns(5).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
                let shown: Vec<&Transaction> = open_items.iter().filter(|t| t.date <= r.rec.date || r.rec.is_ticked(t.id)).copied().collect();
                for t in shown {
                    let mut on = r.rec.is_ticked(t.id);
                    if ui
                        .checkbox(&mut on, "")
                        .accessible_name(crate::trf!("On statement: {} {}", fmt.date(t.date), book.payee_name(t.payee)))
                        .changed()
                    {
                        if on {
                            // Only open items of the account are listed: the tick is accepted.
                            let _ = r.rec.tick(book, t.id);
                        } else {
                            r.rec.untick(t.id);
                        }
                    }
                    ui.label(fmt.date(t.date));
                    ui.label(book.payee_name(t.payee));
                    ui.label(weak(ui, &t.number));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(money_rich(p, fmt, t.amount, sym)));
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
        ui.separator();
        let cleared = r.rec.cleared_total(book);
        let diff = target.map(|_| r.rec.difference(book));
        ui.horizontal(|ui| {
            ui.label(weak(ui, crate::i18n::t("Cleared balance")));
            ui.label(RichText::new(fmt.money(cleared, sym)).strong());
            ui.add_space(16.0);
            ui.label(weak(ui, crate::i18n::t("Difference")));
            match diff {
                Some(d) => ui.label(RichText::new(fmt.money(d, sym)).strong().color(if d.cents() == 0 { p.positive } else { p.negative })),
                None => ui.label(weak(ui, crate::i18n::t("enter the ending balance"))),
            };
        });
        forms::error_line(ui, &r.error);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button(crate::i18n::t("Postpone")).on_hover_text(crate::i18n::t("Keep the ticks as 'cleared' and finish later")).clicked() {
                pending.push(Pending::Reconcile(false));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = target.is_some() && r.rec.matches(book);
                if ui.add_enabled(ready, egui::Button::new(RichText::new(crate::i18n::t("Finish")).strong()).fill(p.accent_soft)).clicked() {
                    pending.push(Pending::Reconcile(true));
                }
                close = ui.button(crate::i18n::t("Cancel")).clicked();
            });
        });
    });
    if res.dismissed || close {
        st.reconcile = None;
    }
}

/// Asks before an Unreconcile: alone, or to let a refused edit or delete through.
fn unreconcile_dialog(ctx: &egui::Context, st: &mut RegisterState, pending: &mut Vec<Pending>) {
    let Some(u) = &st.unreconcile else { return };
    let (title, text, ok_text) = match u {
        Unreconcile::Only(_) => (
            crate::i18n::t("Unreconcile this transaction?"),
            crate::i18n::t("It goes back to Cleared, so the balance you reconciled against your statement no longer includes it."),
            crate::i18n::t("Unreconcile"),
        ),
        Unreconcile::Edit(..) => (
            crate::i18n::t("Unreconcile and edit?"),
            crate::i18n::t(
                "This change would alter a reconciled transaction's amount, account or status. Unreconcile it (back to Cleared) and save the change?",
            ),
            crate::i18n::t("Unreconcile and save"),
        ),
        Unreconcile::Delete(_) => (
            crate::i18n::t("Unreconcile and delete?"),
            crate::i18n::t("This transaction is reconciled. Unreconcile it and delete it?"),
            crate::i18n::t("Unreconcile and delete"),
        ),
    };
    let mut answer = (false, false);
    let res = forms::dialog(ctx, "unreconcile_dialog", title, 440.0, |ui| {
        ui.label(text);
        answer = forms::dialog_buttons(ui, ok_text);
    });
    if answer.0 {
        pending.push(Pending::ConfirmUnreconcile);
    } else if answer.1 || res.dismissed {
        st.unreconcile = None;
    }
}

// ---- investments -----------------------------------------------------------

const TRADE_ACTIONS: [InvestAction; 8] = [
    InvestAction::Buy,
    InvestAction::Sell,
    InvestAction::Dividend,
    InvestAction::Interest,
    InvestAction::ReturnOfCapital,
    InvestAction::ReinvestDividend,
    InvestAction::AddShares,
    InvestAction::RemoveShares,
];

#[derive(Clone)]
struct TradeForm {
    editing: Option<TxnId>,
    account: AccountId,
    action: InvestAction,
    date: NaiveDate,
    security: SecurityId,
    new_security: String,
    quantity: String,
    price: String,
    commission: String,
    amount: String,
    memo: String,
    error: Option<String>,
}

impl TradeForm {
    fn new(account: AccountId, date: NaiveDate) -> Self {
        TradeForm {
            editing: None,
            account,
            action: InvestAction::Buy,
            date,
            security: 0,
            new_security: String::new(),
            quantity: String::new(),
            price: String::new(),
            commission: String::new(),
            amount: String::new(),
            memo: String::new(),
            error: None,
        }
    }

    fn from_input(id: TxnId, i: &mny_model::TradeInput, fmt: &crate::fmt::Fmt) -> Self {
        let num = |v: f64| if v == 0.0 { String::new() } else { trim_qty(v).replace('.', &fmt.decimal().to_string()) };
        TradeForm {
            editing: Some(id),
            account: i.account,
            action: i.action,
            date: i.date,
            security: i.security,
            new_security: String::new(),
            quantity: num(i.quantity),
            price: num(i.price),
            commission: if i.commission.is_zero() { String::new() } else { fmt.amount_input(i.commission) },
            amount: i.amount.map(|a| fmt.amount_input(a)).unwrap_or_default(),
            memo: i.memo.clone(),
            error: None,
        }
    }

    fn uses_shares(&self) -> bool {
        !matches!(self.action, InvestAction::Dividend | InvestAction::Interest | InvestAction::ReturnOfCapital)
    }
}

/// Parses a typed number such as `1 234,5678` or `12.5`.
pub fn parse_number(s: &str) -> Option<f64> {
    let t: String = s.chars().filter(|c| !c.is_whitespace() && *c != '\u{a0}' && *c != '\u{202f}').collect();
    if t.is_empty() {
        return None;
    }
    let t = match (t.rfind(','), t.rfind('.')) {
        (Some(c), Some(d)) if c > d => t.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => t.replace(',', ""),
        (Some(_), None) => t.replace(',', "."),
        _ => t,
    };
    t.parse().ok().filter(|v: &f64| v.is_finite())
}

fn investment(ui: &mut Ui, doc: &mut Doc, acct_id: AccountId, st: &mut RegisterState) -> Option<Action> {
    let editable = doc.editable;
    let mut action = None;
    let mut edit_trade: Option<TxnId> = None;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = pal(ui);
        let sym = doc.sym(acct_id);
        if editable && book.account(acct_id).is_some_and(|a| !a.is_watch_list()) {
            ui.horizontal(|ui| {
                if forms::primary(ui, crate::i18n::t("+ Investment entry…"))
                    .on_hover_text(crate::i18n::t("Buy, sell, dividend, interest, reinvestment…"))
                    .clicked()
                {
                    st.trade = Some(TradeForm::new(acct_id, doc.as_of));
                }
            });
            ui.add_space(10.0);
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if let Some(cash) = book.investment_cash(acct_id).and_then(|c| book.account(c)) {
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(weak(ui, crate::i18n::t("Securities")).size(12.0));
                            ui.label(money_rich(p, fmt, book.securities_value(acct_id, doc.as_of), sym).size(18.0).strong());
                        });
                        ui.add_space(40.0);
                        ui.vertical(|ui| {
                            ui.label(weak(ui, crate::trf!("Cash — {}", cash.name)).size(12.0));
                            ui.label(money_rich(p, fmt, book.balance_on(cash.id, doc.as_of), doc.sym(cash.id)).size(18.0).strong());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(crate::i18n::t("Open cash register →")).clicked() {
                                action = Some(Action::Nav(crate::views::Nav::Register(cash.id)));
                            }
                        });
                    });
                });
                ui.add_space(14.0);
            }
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                section_title(ui, crate::i18n::t("Holdings"));
                let holdings = open_positions(book, acct_id, doc.as_of);
                if holdings.is_empty() {
                    ui.label(weak(ui, crate::i18n::t("No open positions.")));
                    return;
                }
                egui::Grid::new("holdings").num_columns(6).striped(true).spacing([22.0, 6.0]).show(ui, |ui| {
                    for h in [
                        crate::i18n::t("Security"),
                        crate::i18n::t("Quantity"),
                        crate::i18n::t("Last price"),
                        crate::i18n::t("Market value"),
                        crate::i18n::t("Cost"),
                        crate::i18n::t("Gain / loss"),
                    ] {
                        ui.label(weak(ui, h).size(12.0).strong());
                    }
                    ui.end_row();
                    for h in &holdings {
                        let name = book.security(h.security).map_or("?".to_string(), |s| s.name.clone());
                        ui.label(RichText::new(name).strong());
                        ui.label(trim_qty(h.quantity));
                        match h.price {
                            Some((d, px)) => ui.label(crate::trf!("{}  ({})", fmt.amount(Amount::of_shares(1.0, px)), fmt.date(d))),
                            None => ui.label(weak(ui, "—")),
                        };
                        let mv = h.market_value();
                        match mv {
                            Some(v) => ui.label(money_rich(p, fmt, v, sym).strong()),
                            None => ui.label(weak(ui, crate::i18n::t("no price"))),
                        };
                        let cost = h.cost();
                        ui.label(fmt.money(cost, sym));
                        match mv {
                            Some(v) => {
                                let gain = v - cost;
                                let pct = if cost.is_zero() { 0.0 } else { gain.to_f64() / cost.to_f64() * 100.0 };
                                ui.label(RichText::new(crate::trf!("{}  ({pct:+.1} %)", fmt.money(gain, sym))).color(widgets::signed_color(p, gain)))
                            }
                            None => ui.label(""),
                        };
                        ui.end_row();
                    }
                });
            });
            ui.add_space(14.0);
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                section_title(ui, crate::i18n::t("Activity"));
                if book.transactions_for(acct_id).next().is_none() {
                    let cash = book.account(acct_id).and_then(|a| a.related).and_then(|r| book.account(r));
                    ui.label(weak(
                        ui,
                        match cash {
                            Some(c) => crate::trf!("No trades recorded. Cash is held in “{}”.", c.name),
                            None => crate::i18n::t("No trades recorded.").to_string(),
                        },
                    ));
                    return;
                }
                if editable {
                    ui.label(weak(ui, crate::i18n::t("Click an entry to change or delete it.")).size(11.5));
                }
                egui::Grid::new("inv_trades").num_columns(7).striped(true).spacing([20.0, 5.0]).show(ui, |ui| {
                    for h in [
                        crate::i18n::t("Date"),
                        crate::i18n::t("Action"),
                        crate::i18n::t("Security"),
                        crate::i18n::t("Quantity"),
                        crate::i18n::t("Price"),
                        crate::i18n::t("Amount"),
                        crate::i18n::t("Memo"),
                    ] {
                        ui.label(weak(ui, h).size(12.0).strong());
                    }
                    ui.end_row();
                    for t in book.transactions_for(acct_id) {
                        let date = ui.add(egui::Label::new(RichText::new(fmt.date(t.date)).size(13.0)).sense(Sense::click()));
                        let (label, qty, px) = match t.trade {
                            Some(tr) => (action_label(tr.action), Some(tr.quantity), Some(tr.price)),
                            None => (if t.is_transfer() { crate::i18n::t("Transfer") } else { crate::i18n::t("Cash") }, None, None),
                        };
                        let act = ui.add(egui::Label::new(label).sense(Sense::click()));
                        ui.label(t.security.and_then(|s| book.security(s)).map_or("", |s| s.name.as_str()));
                        ui.label(qty.filter(|q| *q != 0.0).map(trim_qty).unwrap_or_default());
                        ui.label(px.filter(|x| *x != 0.0).map(|x| fmt.amount(Amount::of_shares(1.0, x))).unwrap_or_default());
                        // The action names the direction; show the cash amount unsigned.
                        ui.label(fmt.money(t.amount.abs(), sym));
                        ui.label(weak(ui, &t.memo));
                        ui.end_row();
                        if editable && t.trade.is_some() && (date.clicked() || act.clicked()) {
                            edit_trade = Some(t.id);
                        }
                        if editable && t.trade.is_some() {
                            date.on_hover_cursor(egui::CursorIcon::PointingHand);
                            act.on_hover_cursor(egui::CursorIcon::PointingHand);
                        }
                    }
                });
            });
        });
    }
    if let Some(id) = edit_trade
        && let Ok(input) = doc.book.trade_input(id)
    {
        st.trade = Some(TradeForm::from_input(id, &input, &doc.fmt));
    }
    if let Some(a) = trade_dialog(ui.ctx(), doc, st) {
        action = Some(a);
    }
    action
}

fn trade_dialog(ctx: &egui::Context, doc: &mut Doc, st: &mut RegisterState) -> Option<Action> {
    let f = st.trade.as_mut()?;
    let mut submit = false;
    let mut cancel = false;
    let mut delete = false;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let title = if f.editing.is_some() { crate::i18n::t("Edit investment entry") } else { crate::i18n::t("New investment entry") };
        let res = forms::dialog(ctx, "trade_form", title, 520.0, |ui| {
            egui::Grid::new("trade_grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label(weak(ui, crate::i18n::t("Action")));
                forms::combo(ui, "trade_action", crate::i18n::t("Action"), action_label(f.action), 220.0, |ui| {
                    for a in TRADE_ACTIONS {
                        ui.selectable_value(&mut f.action, a, action_label(a));
                    }
                });
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Date")));
                forms::date_edit(ui, "trade_date", crate::i18n::t("Date"), &mut f.date, fmt);
                ui.end_row();
                ui.label(weak(ui, crate::i18n::t("Security")));
                ui.horizontal(|ui| {
                    let mut secs: Vec<_> = book.securities().iter().collect();
                    secs.sort_by_key(|s| s.name.to_lowercase());
                    let text = book.security(f.security).map_or(crate::i18n::t("New security…").to_string(), |s| s.name.clone());
                    forms::combo(ui, "trade_sec", crate::i18n::t("Security"), text, 220.0, |ui| {
                        ui.selectable_value(&mut f.security, 0, crate::i18n::t("New security…"));
                        for s in secs {
                            ui.selectable_value(&mut f.security, s.id, &s.name);
                        }
                    });
                    if f.security == 0 {
                        ui.add(
                            egui::TextEdit::singleline(&mut f.new_security)
                                .hint_text(crate::i18n::t("Name of the new security"))
                                .desired_width(180.0),
                        )
                        .accessible_name(crate::i18n::t("New security name"));
                    }
                });
                ui.end_row();
                if f.uses_shares() {
                    ui.label(weak(ui, crate::i18n::t("Quantity")));
                    ui.add(egui::TextEdit::singleline(&mut f.quantity).desired_width(120.0).align(egui::Align2::RIGHT_CENTER))
                        .accessible_name(crate::i18n::t("Quantity"));
                    ui.end_row();
                    ui.label(weak(ui, crate::i18n::t("Price per share")));
                    ui.add(egui::TextEdit::singleline(&mut f.price).desired_width(120.0).align(egui::Align2::RIGHT_CENTER))
                        .accessible_name(crate::i18n::t("Price per share"));
                    ui.end_row();
                    if matches!(f.action, InvestAction::Buy | InvestAction::Sell) {
                        ui.label(weak(ui, crate::i18n::t("Commission")));
                        ui.add(egui::TextEdit::singleline(&mut f.commission).desired_width(120.0).align(egui::Align2::RIGHT_CENTER))
                            .accessible_name(crate::i18n::t("Commission"));
                        ui.end_row();
                    }
                    let q = parse_number(&f.quantity).unwrap_or(0.0);
                    let px = parse_number(&f.price).unwrap_or(0.0);
                    let gross = Amount::of_shares(q, px);
                    let com = Amount::parse(&f.commission).unwrap_or_default();
                    let total = match f.action {
                        InvestAction::Buy => gross + com,
                        InvestAction::Sell => gross - com,
                        _ => gross,
                    };
                    ui.label(weak(ui, crate::i18n::t("Total")));
                    ui.label(RichText::new(fmt.money(total, doc.sym(f.account))).strong());
                    ui.end_row();
                } else {
                    ui.label(weak(ui, crate::i18n::t("Amount received")));
                    ui.add(egui::TextEdit::singleline(&mut f.amount).desired_width(120.0).align(egui::Align2::RIGHT_CENTER))
                        .accessible_name(crate::i18n::t("Amount received"));
                    ui.end_row();
                }
                ui.label(weak(ui, crate::i18n::t("Memo")));
                ui.add(egui::TextEdit::singleline(&mut f.memo).desired_width(300.0)).accessible_name(crate::i18n::t("Memo"));
                ui.end_row();
            });
            if matches!(
                f.action,
                InvestAction::Buy | InvestAction::Sell | InvestAction::Dividend | InvestAction::Interest | InvestAction::ReturnOfCapital
            ) {
                let cash = book.investment_cash(f.account).and_then(|c| book.account(c)).map(|a| a.name.clone());
                if let Some(c) = cash {
                    ui.label(weak(ui, crate::trf!("The cash moves through “{c}”.")).size(11.5));
                }
            }
            forms::error_line(ui, &f.error);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if f.editing.is_some() && forms::danger(ui, crate::i18n::t("🗑 Delete")).clicked() {
                    delete = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    submit = forms::primary(ui, if f.editing.is_some() { crate::i18n::t("Save") } else { crate::i18n::t("Enter") }).clicked();
                    cancel = ui.button(crate::i18n::t("Cancel")).clicked();
                });
            });
        });
        cancel |= res.dismissed;
    }
    if cancel {
        st.trade = None;
        return None;
    }
    if delete {
        let id = f.editing?;
        return match doc.apply(crate::i18n::t("delete investment entry"), |b| b.delete_transaction(id).map(|_| Outcome::Done)) {
            Ok(_) => {
                st.trade = None;
                Some(Action::Toast(crate::i18n::t("Entry deleted — Ctrl+Z to undo.").into()))
            }
            Err(e) => {
                f.error = Some(e);
                None
            }
        };
    }
    if !submit {
        return None;
    }
    // Validate.
    let quantity = if f.uses_shares() { parse_number(&f.quantity) } else { Some(0.0) };
    let price = if f.uses_shares() { parse_number(&f.price) } else { Some(0.0) };
    let (Some(quantity), Some(price)) = (quantity, price) else {
        f.error = Some(crate::i18n::t("Enter the quantity and the price.").into());
        return None;
    };
    let commission = if f.commission.trim().is_empty() { Some(Amount::ZERO) } else { Amount::parse(&f.commission) };
    let Some(commission) = commission else {
        f.error = Some(crate::i18n::t("The commission is not an amount.").into());
        return None;
    };
    let amount = if f.uses_shares() {
        None
    } else {
        match Amount::parse(&f.amount) {
            Some(a) => Some(a),
            None => {
                f.error = Some(crate::i18n::t("Enter the amount received.").into());
                return None;
            }
        }
    };
    if f.security == 0 && f.new_security.trim().is_empty() {
        f.error = Some(crate::i18n::t("Choose a security or name a new one.").into());
        return None;
    }
    let form = f.clone();
    let result =
        doc.apply(if form.editing.is_some() { crate::i18n::t("edit investment entry") } else { crate::i18n::t("new investment entry") }, |b| {
            let security = if form.security == 0 { b.add_security(&form.new_security, "")? } else { form.security };
            let input = mny_model::TradeInput {
                account: form.account,
                date: form.date,
                security,
                action: form.action,
                quantity,
                price,
                commission,
                amount,
                category: None,
                memo: form.memo.clone(),
            };
            if price > 0.0 {
                b.set_price(security, form.date, price)?;
            }
            match form.editing {
                Some(id) => b.update_trade(id, &input).map(|_| Outcome::Txn(id)),
                None => b.add_trade(&input).map(Outcome::Txn),
            }
        });
    match result {
        Ok(_) => st.trade = None,
        Err(e) => {
            if let Some(f) = &mut st.trade {
                f.error = Some(e);
            }
        }
    }
    None
}

pub fn action_label(a: InvestAction) -> &'static str {
    match a {
        InvestAction::Buy => crate::i18n::t("Buy"),
        InvestAction::Sell => crate::i18n::t("Sell"),
        InvestAction::Dividend => crate::i18n::t("Dividend"),
        InvestAction::Interest => crate::i18n::t("Interest"),
        InvestAction::ReturnOfCapital => crate::i18n::t("Return of capital"),
        InvestAction::ReinvestDividend => crate::i18n::t("Reinvest dividend"),
        InvestAction::ReinvestInterest => crate::i18n::t("Reinvest interest"),
        InvestAction::RemoveShares => crate::i18n::t("Remove shares"),
        InvestAction::AddShares => crate::i18n::t("Add shares"),
        InvestAction::Other(_) => crate::i18n::t("Other"),
    }
}

pub fn trim_qty(q: f64) -> String {
    let s = crate::trf!("{q:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use mny_model::{AccountInput, Book, NaiveDate};

    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn add(doc: &mut Doc, acct: AccountId, date: NaiveDate, units: i64, memo: &str) {
        let mut input = TxnInput::new(acct, date, Amount::from_units(units));
        input.memo = memo.into();
        doc.apply("txn", |b| b.add_transaction(&input).map(Outcome::Txn)).unwrap();
    }

    /// The register's cached rows name transactions, not places in the
    /// book: rows cached before an edit that reorders the book still read
    /// the transactions they were built from.
    #[test]
    fn cached_rows_keep_their_transactions_when_an_older_one_is_entered() {
        let dir = std::env::temp_dir().join(format!("mrb-register-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut doc = Doc::create(&dir.join("Finances.mrb"), Book::new_empty(0x040C), None).unwrap();
        let input = AccountInput::new("Compte courant", AccountKind::Bank);
        let Ok(Outcome::Account(acct)) = doc.apply("account", |b| b.add_account(&input).map(Outcome::Account)) else { panic!("account") };
        add(&mut doc, acct, d(2026, 3, 1), -40, "March");
        add(&mut doc, acct, d(2026, 4, 1), -60, "April");
        let cache = Cache::build(&doc, acct, "", PeriodPreset::AllDates, (acct, String::new(), PeriodPreset::AllDates, doc.revision));

        add(&mut doc, acct, d(2026, 1, 1), -10, "January");

        let rows: Vec<(String, Amount)> =
            (0..cache.rows.len()).filter_map(|i| cache.row(&doc.book, i)).map(|(t, bal)| (t.memo.clone(), bal)).collect();
        assert_eq!(rows, [("March".to_string(), Amount::from_units(-40)), ("April".to_string(), Amount::from_units(-100))]);
        drop(doc);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
