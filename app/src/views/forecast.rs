//! Cash-flow forecast: the projected balance of the everyday accounts from
//! bills, deposits and transactions already entered with a future date.

use chrono::{Months, NaiveDate};
use eframe::egui::{self, Align, Layout, RichText, Ui};
use mny_model::AccountId;
use mny_model::forecast::{Forecast, default_accounts, forecast};

use crate::app::{Action, Doc};
use crate::forms;
use crate::theme::pal;
use crate::views::{Nav, header, weak_text};
use crate::widgets::{card, money_rich, pill, section_title, stat_tile, weak};

/// Horizons offered, in months.
const HORIZONS: [u32; 4] = [1, 3, 6, 12];

pub struct ForecastState {
    /// `None`: every open bank, cash and credit card account.
    selection: Option<AccountId>,
    months: u32,
    cache: Option<(Key, Forecast)>,
}

impl Default for ForecastState {
    fn default() -> Self {
        ForecastState { selection: None, months: 3, cache: None }
    }
}

#[derive(PartialEq, Clone, Copy)]
struct Key {
    revision: u64,
    as_of: NaiveDate,
    selection: Option<AccountId>,
    months: u32,
}

fn horizon_label(months: u32) -> String {
    if months == 1 { crate::i18n::t("1 month").into() } else { crate::trf!("{} months", months) }
}

pub fn show(ui: &mut Ui, doc: &mut Doc, st: &mut ForecastState) -> Option<Action> {
    let mut action = None;
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let choices = default_accounts(book);
    if st.selection.is_some_and(|a| !choices.contains(&a)) {
        st.selection = None;
    }
    let start = doc.as_of;
    let end = start.checked_add_months(Months::new(st.months)).unwrap_or(start);
    let key = Key { revision: doc.revision, as_of: start, selection: st.selection, months: st.months };
    if st.cache.as_ref().is_none_or(|(k, _)| *k != key) {
        let accounts = st.selection.map_or_else(|| choices.clone(), |a| vec![a]);
        st.cache = Some((key, forecast(book, &accounts, start, end)));
    }
    let f = &st.cache.as_ref().expect("computed above").1;
    let sym = f.currency.and_then(|c| book.currency(c)).map_or("", |c| c.symbol());
    let all = crate::i18n::t("All bank, cash and card accounts");
    let scope = st.selection.and_then(|a| book.account(a)).map_or(all, |a| a.name.as_str());

    header(ui, crate::i18n::t("Cash-flow forecast"), &crate::trf!("{} · from {} to {}", scope, fmt.date(start), fmt.date(end)));
    if choices.is_empty() {
        card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(weak(ui, crate::i18n::t("Add a bank, cash or credit card account to see its forecast.")));
        });
        return None;
    }

    ui.horizontal(|ui| {
        ui.label(weak(ui, crate::i18n::t("Accounts")));
        forms::combo(ui, "forecast_accounts", crate::i18n::t("Accounts"), scope, 260.0, |ui| {
            if ui.selectable_label(st.selection.is_none(), all).clicked() {
                st.selection = None;
            }
            for &a in &choices {
                let name = book.account(a).map_or("?", |a| a.name.as_str());
                if ui.selectable_label(st.selection == Some(a), name).clicked() {
                    st.selection = Some(a);
                }
            }
        });
        ui.add_space(16.0);
        ui.label(weak(ui, crate::i18n::t("Horizon")));
        forms::combo(ui, "forecast_horizon", crate::i18n::t("Horizon"), horizon_label(st.months), 120.0, |ui| {
            for m in HORIZONS {
                if ui.selectable_label(st.months == m, horizon_label(m)).clicked() {
                    st.months = m;
                }
            }
        });
    });
    ui.add_space(12.0);

    let today = f.balance_on(start);
    let (low_day, low) = f.lowest;
    let at_end = f.balance_on(end);
    ui.columns(3, |c| {
        stat_tile(&mut c[0], crate::i18n::t("Balance today"), money_rich(p, fmt, today, sym), Some(weak_text(p, overdue_note(f))));
        stat_tile(
            &mut c[1],
            crate::i18n::t("Lowest balance"),
            money_rich(p, fmt, low, sym),
            Some(weak_text(p, crate::trf!("on {}", fmt.date(low_day)))),
        );
        let change = at_end - f.opening;
        stat_tile(
            &mut c[2],
            crate::i18n::t("Balance at the end"),
            money_rich(p, fmt, at_end, sym),
            Some(weak_text(p, crate::trf!("{} over the period", fmt.money(change, sym)))),
        );
    });
    ui.add_space(12.0);

    if let Some(day) = f.first_negative {
        card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                pill(ui, crate::i18n::t("Warning"), p.warning.gamma_multiply(0.18), p.warning);
                ui.label(RichText::new(crate::trf!("The balance goes below zero on {}.", fmt.date(day))).color(p.warning).strong());
            });
            ui.label(weak(ui, crate::i18n::t("Move money in before that date, or postpone a payment.")));
        });
        ui.add_space(12.0);
    }

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            section_title(ui, crate::i18n::t("Projected balance"));
            crate::charts::forecast(ui, "forecast_chart", &f.daily, end, fmt, sym, 240.0);
        });
        ui.add_space(14.0);
        card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                section_title(ui, crate::i18n::t("Expected movements"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.link(crate::i18n::t("Manage bills & deposits")).clicked() {
                        action = Some(Action::Nav(Nav::Bills));
                    }
                });
            });
            if f.events.is_empty() {
                ui.label(weak(ui, crate::i18n::t("Nothing is scheduled in this period.")));
                return;
            }
            egui::Grid::new("forecast_events").num_columns(5).striped(true).spacing([20.0, 7.0]).min_col_width(60.0).show(ui, |ui| {
                for h in [crate::i18n::t("Date"), crate::i18n::t("Account"), crate::i18n::t("Description")] {
                    ui.label(weak(ui, h).size(12.0).strong());
                }
                for h in [crate::i18n::t("Amount"), crate::i18n::t("Balance")] {
                    right(ui, weak(ui, h).size(12.0).strong());
                }
                ui.end_row();
                for (e, after) in &f.events {
                    if e.overdue {
                        ui.label(RichText::new(crate::i18n::t("overdue")).color(p.warning))
                            .on_hover_text(crate::i18n::t("Due before today and not recorded yet: counted today."));
                    } else {
                        ui.label(fmt.date(e.date));
                    }
                    let acct = book.account(e.account).map_or("?", |a| a.name.as_str());
                    if ui.link(acct).clicked() {
                        action = Some(Action::Nav(Nav::Register(e.account)));
                    }
                    let what = if e.bill.is_some() { crate::i18n::tr_dyn(&e.label) } else { crate::trf!("{} (entered)", e.label) };
                    ui.label(what);
                    right(ui, money_rich(p, fmt, e.amount, sym));
                    right(ui, money_rich(p, fmt, *after, sym));
                    ui.end_row();
                }
            });
        });
    });
    action
}

fn overdue_note(f: &Forecast) -> String {
    match f.events.iter().filter(|(e, _)| e.overdue).count() {
        0 => crate::i18n::t("after today's entries").into(),
        1 => crate::i18n::t("including 1 overdue bill").into(),
        n => crate::trf!("including {} overdue bills", n),
    }
}

/// A right-aligned cell of fixed width (money columns).
fn right(ui: &mut Ui, text: RichText) {
    ui.allocate_ui_with_layout(egui::vec2(120.0, ui.spacing().interact_size.y), Layout::right_to_left(Align::Center), |ui| ui.label(text));
}
