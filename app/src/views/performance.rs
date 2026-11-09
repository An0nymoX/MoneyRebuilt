//! Investment performance: gains, income and annualized return of every
//! position, lots and sales of the one selected, and results per year.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use eframe::egui::{self, Align, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use mny_model::performance::{Position, Totals, by_year, portfolio, positions, totals, valuation_day};
use mny_model::{AccountId, AccountKind, Amount, SecurityId};

use crate::app::{Action, Doc};
use crate::forms;
use crate::theme::pal;
use crate::views::{Nav, header, weak_text};
use crate::widgets::{card, money_rich, section_title, signed_color, stat_tile, weak};

#[derive(Default)]
pub struct PerformanceState {
    /// `None`: every investment account.
    account: Option<AccountId>,
    show_sold: bool,
    selected: Option<(AccountId, SecurityId)>,
    cache: Option<Cached>,
}

/// Results for one revision, day and account choice.
struct Cached {
    key: (u64, NaiveDate, Option<AccountId>),
    positions: Vec<Position>,
    totals: Totals,
    years: BTreeMap<i32, (Amount, Amount)>,
}

/// An amount for `units` of a price.
fn priced(units: f64, price: f64) -> Amount {
    Amount((units * price * Amount::SCALE as f64).round() as i64)
}

fn pct(fmt: &crate::fmt::Fmt, v: Option<f64>) -> String {
    v.filter(|v| v.is_finite()).map_or_else(|| "—".to_string(), |v| fmt.percent(v * 100.0, 1))
}

/// Gain as a share of cost.
fn ratio(gain: Amount, cost: Amount) -> Option<f64> {
    (cost > Amount::ZERO).then(|| gain.to_f64() / cost.to_f64())
}

pub fn show(ui: &mut Ui, doc: &mut Doc, st: &mut PerformanceState) -> Option<Action> {
    let mut action = None;
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    // A file not updated for a while is valued with its latest quotes.
    let day = if doc.stale { valuation_day(book, doc.as_of) } else { doc.as_of };
    let accounts: Vec<AccountId> =
        book.accounts_sorted().iter().filter(|a| a.kind == AccountKind::Investment && !a.is_watch_list()).map(|a| a.id).collect();
    header(ui, crate::i18n::t("Investment performance"), &crate::trf!("Valued on {} with the latest prices", fmt.date(day)));
    if accounts.is_empty() {
        card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(weak(ui, crate::i18n::t("No investment account yet.")));
        });
        return None;
    }
    if st.account.is_some_and(|a| !accounts.contains(&a)) {
        st.account = None;
    }
    let key = (doc.revision, day, st.account);
    if st.cache.as_ref().is_none_or(|c| c.key != key) {
        let ps = match st.account {
            Some(a) => positions(book, a, day),
            None => portfolio(book, day),
        };
        st.cache = Some(Cached { key, totals: totals(book, &ps), years: by_year(book, &ps), positions: ps });
    }
    let Cached { positions: all, totals: t, years, .. } = st.cache.as_ref().expect("computed above");
    let sym = doc.default_sym();

    ui.horizontal(|ui| {
        let name = st.account.and_then(|a| book.account(a)).map_or(crate::i18n::t("All investment accounts"), |a| a.name.as_str());
        forms::combo(ui, "perf_account", crate::i18n::t("Account"), name, 240.0, |ui| {
            ui.selectable_value(&mut st.account, None, crate::i18n::t("All investment accounts"));
            for &a in &accounts {
                ui.selectable_value(&mut st.account, Some(a), book.account(a).map_or("?", |a| a.name.as_str()));
            }
        });
        ui.checkbox(&mut st.show_sold, crate::i18n::t("Show sold positions"));
    });
    ui.add_space(12.0);

    ui.columns(5, |c| {
        stat_tile(
            &mut c[0],
            crate::i18n::t("Market value"),
            money_rich(p, fmt, t.value, sym),
            Some(weak_text(p, crate::trf!("cost {}", fmt.money(t.cost, sym)))),
        );
        stat_tile(
            &mut c[1],
            crate::i18n::t("Unrealized gain"),
            RichText::new(fmt.money(t.unrealized, sym)).color(signed_color(p, t.unrealized)),
            Some(weak_text(p, pct(fmt, ratio(t.unrealized, t.priced_cost)))),
        );
        stat_tile(
            &mut c[2],
            crate::i18n::t("Realized gains"),
            RichText::new(fmt.money(t.realized, sym)).color(signed_color(p, t.realized)),
            Some(weak_text(p, crate::i18n::t("shares sold, all years"))),
        );
        stat_tile(
            &mut c[3],
            crate::i18n::t("Dividends & interest"),
            money_rich(p, fmt, t.income, sym),
            Some(weak_text(p, crate::i18n::t("received or reinvested"))),
        );
        stat_tile(
            &mut c[4],
            crate::i18n::t("Annual return"),
            RichText::new(pct(fmt, t.xirr)).color(t.xirr.map_or(p.text, |r| if r < 0.0 { p.negative } else { p.positive })),
            Some(weak_text(p, crate::i18n::t("money-weighted (XIRR)"))),
        );
    });
    if t.unpriced > 0 {
        ui.add_space(6.0);
        ui.label(weak(ui, crate::trf!("{} position(s) without a price are counted at cost.", t.unpriced)).size(12.0));
    }
    if t.unconverted > 0 {
        ui.add_space(6.0);
        ui.label(
            RichText::new(crate::trf!("{} position(s) in a currency without an exchange rate are counted without conversion.", t.unconverted))
                .size(12.0)
                .color(p.warning),
        );
    }
    ui.add_space(12.0);

    let rows: Vec<&Position> = all.iter().filter(|x| st.show_sold || x.is_open()).collect();
    // A position no longer shown (sold, other account) loses the selection.
    if st.selected.is_some_and(|sel| !rows.iter().any(|x| (x.account, x.security) == sel)) {
        st.selected = None;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            section_title(ui, crate::i18n::t("Positions"));
            if rows.is_empty() {
                ui.label(weak(ui, crate::i18n::t("No position held.")));
            } else if let Some(sel) = positions_table(ui, doc, &rows, st.selected) {
                st.selected = if st.selected == Some(sel) { None } else { Some(sel) };
            }
        });
        if let Some(sel) = st.selected
            && let Some(pos) = rows.iter().find(|x| (x.account, x.security) == sel)
        {
            ui.add_space(14.0);
            if let Some(a) = details(ui, doc, pos) {
                action = Some(a);
            }
        }
        if !years.is_empty() {
            ui.add_space(14.0);
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                section_title(ui, crate::i18n::t("Per year"));
                egui::Grid::new("perf_years").num_columns(4).striped(true).spacing([28.0, 6.0]).min_col_width(80.0).show(ui, |ui| {
                    for h in
                        [crate::i18n::t("Year"), crate::i18n::t("Realized gains"), crate::i18n::t("Dividends & interest"), crate::i18n::t("Total")]
                    {
                        ui.label(weak(ui, h).size(12.0).strong());
                    }
                    ui.end_row();
                    for (y, (gain, income)) in years.iter().rev() {
                        ui.label(y.to_string());
                        ui.label(RichText::new(fmt.money(*gain, sym)).color(signed_color(p, *gain)));
                        ui.label(money_rich(p, fmt, *income, sym));
                        ui.label(RichText::new(fmt.money(*gain + *income, sym)).strong());
                        ui.end_row();
                    }
                });
            });
        }
    });
    action
}

/// Returns the row clicked.
fn positions_table(ui: &mut Ui, doc: &Doc, rows: &[&Position], selected: Option<(AccountId, SecurityId)>) -> Option<(AccountId, SecurityId)> {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let mut clicked = None;
    ui.style_mut().interaction.selectable_labels = false;
    let avail = ui.available_width();
    let fixed = 70.0 + 6.0 * 104.0 + 64.0 + 10.0 * 8.0;
    let flex = (avail - fixed).max(200.0);
    let money = Column::exact(104.0);
    TableBuilder::new(ui)
        .id_salt("perf_positions")
        .striped(true)
        .resizable(false)
        .vscroll(false)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::exact((flex * 0.6).floor()).clip(true))
        .column(Column::exact((flex * 0.4).floor()).clip(true))
        .column(Column::exact(70.0))
        .columns(money, 3)
        .column(Column::exact(64.0))
        .columns(money, 3)
        .header(22.0, |mut h| {
            for (title, right) in [
                (crate::i18n::t("Security"), false),
                (crate::i18n::t("Account"), false),
                (crate::i18n::t("Shares"), true),
                (crate::i18n::t("Cost"), true),
                (crate::i18n::t("Value"), true),
                (crate::i18n::t("Unrealized"), true),
                ("%", true),
                (crate::i18n::t("Realized"), true),
                (crate::i18n::t("Income"), true),
                (crate::i18n::t("Annual"), true),
            ] {
                h.col(|ui| cell(ui, weak(ui, title).size(12.0).strong(), right));
            }
        })
        .body(|body| {
            body.rows(24.0, rows.len(), |mut row| {
                let x = rows[row.index()];
                let sym = doc.sym(x.account);
                let is_sel = selected == Some((x.account, x.security));
                row.set_selected(is_sel);
                let name = book.security(x.security).map_or("?", |s| s.name.as_str());
                let mut pick = false;
                row.col(|ui| {
                    pick =
                        ui.selectable_label(is_sel, RichText::new(name).strong()).on_hover_text(crate::i18n::t("Show its lots and sales")).clicked();
                });
                row.col(|ui| cell(ui, weak(ui, book.account(x.account).map_or("?", |a| a.name.as_str())), false));
                row.col(|ui| cell(ui, RichText::new(crate::views::register::trim_qty(x.quantity)), true));
                row.col(|ui| cell(ui, RichText::new(fmt.money(x.cost(), sym)), true));
                row.col(|ui| cell(ui, x.value().map_or_else(|| weak(ui, "—"), |v| RichText::new(fmt.money(v, sym))), true));
                let un = x.unrealized();
                row.col(|ui| cell(ui, un.map_or_else(|| weak(ui, "—"), |g| RichText::new(fmt.money(g, sym)).color(signed_color(p, g))), true));
                row.col(|ui| cell(ui, weak(ui, pct(fmt, un.and_then(|g| ratio(g, x.cost())))), true));
                let r = x.realized();
                row.col(|ui| cell(ui, RichText::new(fmt.money(r, sym)).color(signed_color(p, r)), true));
                row.col(|ui| cell(ui, RichText::new(fmt.money(x.income_total(), sym)), true));
                row.col(|ui| cell(ui, RichText::new(pct(fmt, x.xirr())), true));
                if pick || row.response().clicked() {
                    clicked = Some((x.account, x.security));
                }
            });
        });
    clicked
}

fn cell(ui: &mut Ui, text: RichText, right: bool) {
    if right {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(text));
    } else {
        ui.label(text);
    }
}

/// Lots held and sales of one position.
fn details(ui: &mut Ui, doc: &Doc, x: &Position) -> Option<Action> {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let sym = doc.sym(x.account);
    let mut action = None;
    let price = x.price.map(|(_, pr)| pr);
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            let name = book.security(x.security).map_or("?", |s| s.name.as_str());
            section_title(ui, &crate::trf!("{} — lots and sales", name));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.link(crate::i18n::t("Open the account")).clicked() {
                    action = Some(Action::Nav(Nav::Register(x.account)));
                }
            });
        });
        if let Some((d, pr)) = x.price {
            ui.label(weak(ui, crate::trf!("Price {} on {}", fmt.money(priced(1.0, pr), sym), fmt.date(d))).size(12.0));
        }
        ui.add_space(6.0);
        if !x.lots.is_empty() {
            ui.label(RichText::new(crate::i18n::t("Lots held (oldest sold first)")).strong());
            egui::Grid::new("perf_lots").num_columns(6).striped(true).spacing([24.0, 5.0]).min_col_width(70.0).show(ui, |ui| {
                for h in [
                    crate::i18n::t("Bought"),
                    crate::i18n::t("Shares"),
                    crate::i18n::t("Cost"),
                    crate::i18n::t("Cost per share"),
                    crate::i18n::t("Value"),
                    crate::i18n::t("Gain"),
                ] {
                    ui.label(weak(ui, h).size(12.0).strong());
                }
                ui.end_row();
                for l in &x.lots {
                    ui.label(fmt.date(l.date));
                    ui.label(crate::views::register::trim_qty(l.quantity));
                    ui.label(fmt.money(l.cost, sym));
                    let per = if l.quantity > 0.0 { Amount((l.cost.0 as f64 / l.quantity).round() as i64) } else { Amount::ZERO };
                    ui.label(weak(ui, fmt.money(per, sym)));
                    match price {
                        Some(pr) => {
                            let v = priced(l.quantity, pr);
                            ui.label(fmt.money(v, sym));
                            ui.label(RichText::new(fmt.money(v - l.cost, sym)).color(signed_color(p, v - l.cost)));
                        }
                        None => {
                            ui.label(weak(ui, "—"));
                            ui.label(weak(ui, "—"));
                        }
                    }
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
        }
        if !x.sales.is_empty() {
            ui.label(RichText::new(crate::i18n::t("Sales")).strong());
            egui::Grid::new("perf_sales").num_columns(6).striped(true).spacing([24.0, 5.0]).min_col_width(70.0).show(ui, |ui| {
                for h in [
                    crate::i18n::t("Date"),
                    crate::i18n::t("Shares"),
                    crate::i18n::t("Received"),
                    crate::i18n::t("Cost"),
                    crate::i18n::t("Gain"),
                    crate::i18n::t("Held since"),
                ] {
                    ui.label(weak(ui, h).size(12.0).strong());
                }
                ui.end_row();
                for s in &x.sales {
                    ui.label(fmt.date(s.date));
                    ui.label(crate::views::register::trim_qty(s.quantity));
                    ui.label(fmt.money(s.proceeds, sym));
                    ui.label(fmt.money(s.basis, sym));
                    ui.label(RichText::new(fmt.money(s.gain(), sym)).color(signed_color(p, s.gain())));
                    ui.label(weak(ui, fmt.date(s.bought)));
                    ui.end_row();
                }
            });
        }
        if x.lots.is_empty() && x.sales.is_empty() {
            ui.label(weak(ui, crate::i18n::t("Only income so far.")));
        }
    });
    action
}
