//! Overview dashboard.

use std::collections::HashMap;

use chrono::{Datelike, Duration, NaiveDate};
use eframe::egui::{self, Align, Layout, RichText, Ui};
use mny_model::report::{self, AccountFilter, Period, add_months, month_end};
use mny_model::{AccountGroup, Amount, CategoryId, CategoryKind};

use crate::app::{Action, Doc};
use crate::charts;
use crate::theme::pal;
use crate::views::{Nav, group_name, header, two_cols, weak_text};
use crate::widgets::{self, Slice, card, money_rich, section_title, stat_tile, weak};

pub fn show(ui: &mut Ui, doc: &Doc) -> Option<Action> {
    let mut action = None;
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let sym = doc.default_sym();

    // Totals per group, in the default currency.
    let mut by_group: HashMap<AccountGroup, Amount> = HashMap::new();
    let mut unconverted = 0;
    // Top-level accounts only: an investment account already includes its cash.
    for a in book.top_level_accounts() {
        if a.is_watch_list() {
            continue;
        }
        match book.account_value_default(a.id, doc.as_of) {
            Some(v) => *by_group.entry(a.kind.group()).or_default() += v,
            None => unconverted += 1,
        }
    }
    let g = |k| by_group.get(&k).copied().unwrap_or_default();
    let net_worth: Amount = by_group.values().copied().sum();
    let debts = g(AccountGroup::Credit) + g(AccountGroup::Liabilities);

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let open_accounts = book.top_level_accounts().iter().filter(|a| !a.closed && !a.is_watch_list()).count();
        header(
            ui,
            crate::i18n::t("Overview"),
            &crate::trf!("As of {}  ·  {} accounts  ·  {} transactions", fmt.date(doc.as_of), open_accounts, book.transactions.len()),
        );

        ui.columns(4, |cols| {
            let foot = if unconverted > 0 {
                RichText::new(crate::trf!("{unconverted} account(s) without exchange rate")).color(p.warning)
            } else {
                weak_text(p, crate::i18n::t("all accounts"))
            };
            stat_tile(&mut cols[0], crate::i18n::t("Net worth"), money_rich(p, fmt, net_worth, sym), Some(foot));
            stat_tile(
                &mut cols[1],
                crate::i18n::t("Cash & bank"),
                money_rich(p, fmt, g(AccountGroup::Banking), sym),
                Some(weak_text(p, crate::i18n::t("checking & savings"))),
            );
            stat_tile(
                &mut cols[2],
                crate::i18n::t("Investments & assets"),
                money_rich(p, fmt, g(AccountGroup::Investments) + g(AccountGroup::Assets), sym),
                Some(weak_text(p, crate::i18n::t("market value where priced"))),
            );
            stat_tile(
                &mut cols[3],
                crate::i18n::t("Debts"),
                money_rich(p, fmt, debts, sym),
                Some(weak_text(p, crate::i18n::t("credit cards & loans"))),
            );
        });
        ui.add_space(16.0);

        let first_of = NaiveDate::from_ymd_opt(doc.as_of.year(), doc.as_of.month(), 1).expect("valid");
        let year_period = Period { start: add_months(first_of, -11), end: month_end(doc.as_of) };
        let flow = report::monthly_cash_flow(book, year_period, &AccountFilter::default());

        two_cols(
            ui,
            0.62,
            &mut action,
            |ui, _| {
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    section_title(ui, crate::i18n::t("Cash flow — last 12 months"));
                    let inc: Amount = flow.iter().map(|m| m.income).sum();
                    let exp: Amount = flow.iter().map(|m| m.expense).sum();
                    ui.horizontal(|ui| {
                        ui.label(weak(ui, crate::i18n::t("Income")));
                        ui.label(RichText::new(fmt.money(inc, sym)).color(p.positive).strong());
                        ui.add_space(12.0);
                        ui.label(weak(ui, crate::i18n::t("Expenses")));
                        ui.label(RichText::new(fmt.money(exp, sym)).color(p.negative).strong());
                        ui.add_space(12.0);
                        ui.label(weak(ui, crate::i18n::t("Net")));
                        ui.label(money_rich(p, fmt, inc - exp, sym).strong());
                    });
                    ui.add_space(6.0);
                    charts::cash_flow(ui, "home_flow", &flow, fmt, sym, 230.0, false);
                });
            },
            |ui, _| {
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    // This month, or the previous one if nothing was spent yet.
                    let mut period = Period::month(doc.as_of.year(), doc.as_of.month());
                    let mut cats = report::by_category(book, period, &AccountFilter::default(), CategoryKind::Expense, true);
                    if cats.iter().all(|c| c.total.cents() <= 0) {
                        let prev = add_months(first_of, -1);
                        period = Period::month(prev.year(), prev.month());
                        cats = report::by_category(book, period, &AccountFilter::default(), CategoryKind::Expense, true);
                    }
                    section_title(ui, &crate::trf!("Spending — {}", fmt.month_year(period.start.year(), period.start.month())));
                    spending_donut(ui, doc, &cats, false);
                });
            },
        );
        ui.add_space(16.0);

        two_cols(
            ui,
            0.5,
            &mut action,
            |ui, action| {
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    section_title(ui, crate::i18n::t("Accounts"));
                    for group in AccountGroup::ALL {
                        let accts: Vec<_> =
                            book.top_level_accounts().into_iter().filter(|a| a.kind.group() == group && !a.closed && !a.is_watch_list()).collect();
                        if accts.is_empty() {
                            continue;
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(weak(ui, group_name(group).to_uppercase()).size(11.0).strong());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(weak(ui, fmt.money(g(group), sym)).size(11.5));
                            });
                        });
                        for a in accts {
                            ui.horizontal(|ui| {
                                if ui.link(&a.name).clicked() {
                                    *action = Some(Action::Nav(Nav::Register(a.id)));
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(money_rich(p, fmt, book.account_value(a.id, doc.as_of), doc.sym(a.id)));
                                });
                            });
                        }
                    }
                });
            },
            |ui, action| {
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    section_title(ui, crate::i18n::t("Upcoming bills & deposits"));
                    let horizon = doc.as_of + Duration::days(45);
                    let upcoming: Vec<_> = book.scheduled.iter().filter(|s| s.next_date.is_some_and(|d| d <= horizon)).take(10).collect();
                    if upcoming.is_empty() {
                        ui.label(weak(ui, crate::i18n::t("Nothing scheduled in the next 45 days.")));
                    }
                    for s in upcoming {
                        let t = &s.template;
                        let d = s.next_date.expect("filtered");
                        ui.horizontal(|ui| {
                            let overdue = d < doc.as_of;
                            ui.label(RichText::new(fmt.date(d)).color(if overdue { p.warning } else { p.weak }).size(13.0));
                            let name =
                                if t.payee.is_some() { book.payee_name(t.payee).to_string() } else { crate::i18n::tr_dyn(&book.category_label(t)) };
                            ui.label(name);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(money_rich(p, fmt, t.amount, doc.sym(t.account)));
                            });
                        });
                    }
                    if !book.scheduled.is_empty() && ui.link(crate::i18n::t("See all scheduled transactions →")).clicked() {
                        *action = Some(Action::Nav(Nav::Bills));
                    }
                });
            },
        );
        ui.add_space(16.0);

        card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            section_title(ui, crate::i18n::t("Net worth over time"));
            if let Some((first, _)) = book.date_range() {
                let period = Period { start: first, end: doc.as_of };
                let series = report::net_worth_series(book, period, book.info.default_currency);
                let pts: Vec<(NaiveDate, f64)> = series.iter().map(|(d, a)| (*d, a.to_f64())).collect();
                charts::balance_line(ui, "home_nw", &pts, fmt, sym, 220.0);
                ui.label(weak(ui, crate::trf!("Accounts in {sym} only; investments at the price in effect each month.")).size(11.5));
            }
        });
    });
    action
}

/// Categories shown as their own slice; the rest make "Other".
const DONUT_TOP: usize = 7;

/// A slice of the spending donut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DonutSlice {
    Category(Option<CategoryId>),
    /// The smaller categories together.
    Other,
}

/// The categories of the "Other" slice.
pub fn other_categories(cats: &[report::CategoryTotal]) -> Vec<Option<CategoryId>> {
    cats.iter().filter(|c| c.total.cents() > 0).skip(DONUT_TOP).map(|c| c.category).collect()
}

/// Draws the donut and its legend; returns the slice clicked, if `clickable`.
pub fn spending_donut(ui: &mut Ui, doc: &Doc, cats: &[report::CategoryTotal], clickable: bool) -> Option<DonutSlice> {
    let p = pal(ui);
    let fmt = &doc.fmt;
    let sym = doc.default_sym();
    let positive: Vec<_> = cats.iter().filter(|c| c.total.cents() > 0).collect();
    let total: Amount = positive.iter().map(|c| c.total).sum();
    let mut slices: Vec<Slice> = Vec::new();
    for (i, c) in positive.iter().take(DONUT_TOP).enumerate() {
        slices.push(Slice { label: c.label.clone(), value: c.total.to_f64(), color: p.series[i % p.series.len()] });
    }
    if positive.len() > DONUT_TOP {
        let rest: Amount = positive.iter().skip(DONUT_TOP).map(|c| c.total).sum();
        slices.push(Slice { label: crate::i18n::t("Other").into(), value: rest.to_f64(), color: p.series[9] });
    }
    if slices.is_empty() {
        ui.label(weak(ui, crate::i18n::t("No spending recorded.")));
        return None;
    }
    let mut picked = None;
    ui.horizontal_top(|ui| {
        let (hovered, clicked) = widgets::donut(ui, &slices, 150.0, &fmt.compact(total.to_f64()), sym, clickable);
        picked = clicked.map(|i| positive.get(i).filter(|_| i < DONUT_TOP).map_or(DonutSlice::Other, |c| DonutSlice::Category(c.category)));
        ui.add_space(8.0);
        ui.vertical(|ui| {
            for (i, s) in slices.iter().enumerate() {
                let pct = if total.is_zero() { 0.0 } else { s.value / total.to_f64() * 100.0 };
                widgets::legend_row(ui, s.color, &s.label, weak(ui, fmt.percent(pct, 0)), hovered == Some(i));
            }
        });
    });
    picked
}
