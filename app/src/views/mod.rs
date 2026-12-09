//! Screens.

pub mod accounts;
pub mod bills;
pub mod budget;
pub mod forecast;
pub mod home;
pub mod import;
pub mod inspector;
pub mod lists;
pub mod loans;
pub mod performance;
pub mod register;
pub mod reminders;
pub mod reports;
pub mod search;
pub mod securities;
pub mod txn_form;
pub mod welcome;

use eframe::egui::Ui;
use mny_model::{AccountGroup, AccountId};

use crate::app::{Action, Doc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Home,
    Accounts,
    Register(AccountId),
    /// A loan's progress and schedule.
    Loan(AccountId),
    Bills,
    Forecast,
    Search,
    Budget,
    Reports,
    Categories,
    Payees,
    Securities,
    Performance,
    Inspector,
}

/// Per-view UI state that survives navigation.
#[derive(Default)]
pub struct State {
    pub register: register::RegisterState,
    pub reports: reports::ReportsState,
    pub budget: budget::BudgetState,
    pub accounts: accounts::AccountsState,
    pub bills: bills::BillsState,
    pub forecast: forecast::ForecastState,
    pub search: search::SearchState,
    pub loans: loans::LoanState,
    pub performance: performance::PerformanceState,
    pub lists: lists::ListsState,
    pub securities: securities::SecuritiesState,
    pub inspector: inspector::InspectorState,
}

pub fn show(ui: &mut Ui, doc: &mut Doc, nav: Nav, state: &mut State) -> Option<Action> {
    match nav {
        Nav::Home if doc.book.accounts().is_empty() => empty_file(ui),
        Nav::Home => home::show(ui, doc),
        Nav::Accounts => accounts::show(ui, doc, &mut state.accounts),
        Nav::Register(id) => register::show(ui, doc, id, &mut state.register),
        Nav::Loan(id) => loans::show(ui, doc, id, &mut state.loans),
        Nav::Bills => bills::show(ui, doc, &mut state.bills),
        Nav::Forecast => forecast::show(ui, doc, &mut state.forecast),
        Nav::Search => search::show(ui, doc, &mut state.search),
        Nav::Budget => budget::show(ui, doc, &mut state.budget),
        Nav::Reports => reports::show(ui, doc, &mut state.reports),
        Nav::Categories => lists::categories(ui, doc, &mut state.lists),
        Nav::Payees => lists::payees(ui, doc, &mut state.lists),
        Nav::Securities => securities::show(ui, doc, &mut state.securities),
        Nav::Performance => performance::show(ui, doc, &mut state.performance),
        Nav::Inspector => inspector::show(ui, doc, &mut state.inspector),
    }
}

/// Overview of a file without accounts.
fn empty_file(ui: &mut Ui) -> Option<Action> {
    let mut action = None;
    header(ui, crate::i18n::t("Welcome"), crate::i18n::t("This file is empty"));
    crate::widgets::card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(eframe::egui::RichText::new(crate::i18n::t("Start by adding your accounts")).size(16.0).strong());
        ui.label(crate::widgets::weak(ui, crate::i18n::t("Add your checking account first, then savings, credit cards, investments and loans. Each register then takes payments, deposits and transfers.")));
        ui.add_space(10.0);
        if crate::forms::primary(ui, crate::i18n::t("+ New account")).clicked() {
            action = Some(Action::NewAccount);
        }
    });
    action
}

pub fn group_name(g: AccountGroup) -> &'static str {
    match g {
        AccountGroup::Banking => crate::i18n::t("Banking"),
        AccountGroup::Credit => crate::i18n::t("Credit cards"),
        AccountGroup::Investments => crate::i18n::t("Investments"),
        AccountGroup::Assets => crate::i18n::t("Assets"),
        AccountGroup::Liabilities => crate::i18n::t("Loans & liabilities"),
        AccountGroup::Other => crate::i18n::t("Other"),
    }
}

/// Page header: title plus optional subtitle.
pub fn header(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(eframe::egui::RichText::new(title).size(24.0).strong());
    if !subtitle.is_empty() {
        ui.label(crate::widgets::weak(ui, subtitle));
    }
    ui.add_space(14.0);
}

/// Lays out two columns with a width ratio for the left one. Both closures
/// get mutable access to `s` (they run one after the other).
pub fn two_cols<S>(ui: &mut Ui, ratio: f32, s: &mut S, left: impl FnOnce(&mut Ui, &mut S), right: impl FnOnce(&mut Ui, &mut S)) {
    let gap = 16.0;
    let w = ui.available_width();
    let lw = ((w - gap) * ratio).floor();
    let rw = w - gap - lw;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.vertical(|ui| {
            ui.set_width(lw);
            left(ui, s);
        });
        ui.vertical(|ui| {
            ui.set_width(rw);
            right(ui, s);
        });
    });
}

/// Weak (secondary) text without needing a `Ui` borrow.
pub fn weak_text(p: &crate::theme::Palette, text: impl Into<String>) -> eframe::egui::RichText {
    eframe::egui::RichText::new(text.into()).color(p.weak)
}
