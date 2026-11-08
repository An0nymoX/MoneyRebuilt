//! Reports: spending/income by category, cash flow, net worth.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, Align, CornerRadius, Layout, RichText, Sense, Ui};
use mny_model::report::{self, AccountFilter, Period, add_months, month_end};
use mny_model::{Amount, CategoryKind};

use crate::app::{Action, Doc};
use crate::charts;
use crate::theme::pal;
use crate::views::home::spending_donut;
use crate::views::{header, two_cols};
use crate::widgets::{card, money_rich, section_title, weak};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    #[default]
    Spending,
    Income,
    CashFlow,
    NetWorth,
}

impl ReportKind {
    const ALL: [ReportKind; 4] = [Self::Spending, Self::Income, Self::CashFlow, Self::NetWorth];
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Spending => ("🧾", crate::i18n::t("Spending by category")),
            Self::Income => ("💶", crate::i18n::t("Income by category")),
            Self::CashFlow => ("📈", crate::i18n::t("Income vs. expenses")),
            Self::NetWorth => ("🏦", crate::i18n::t("Net worth over time")),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PeriodPreset {
    ThisMonth,
    LastMonth,
    #[default]
    ThisYear,
    LastYear,
    Last12,
    All,
}

impl PeriodPreset {
    const ALL: [PeriodPreset; 6] = [Self::ThisMonth, Self::LastMonth, Self::ThisYear, Self::LastYear, Self::Last12, Self::All];
    fn label(self) -> &'static str {
        match self {
            Self::ThisMonth => crate::i18n::t("This month"),
            Self::LastMonth => crate::i18n::t("Last month"),
            Self::ThisYear => crate::i18n::t("This year"),
            Self::LastYear => crate::i18n::t("Last year"),
            Self::Last12 => crate::i18n::t("Last 12 months"),
            Self::All => crate::i18n::t("All dates"),
        }
    }
    fn period(self, doc: &Doc) -> Period {
        let a = doc.as_of;
        let first = NaiveDate::from_ymd_opt(a.year(), a.month(), 1).expect("valid");
        match self {
            Self::ThisMonth => Period::month(a.year(), a.month()),
            Self::LastMonth => {
                let d = add_months(first, -1);
                Period::month(d.year(), d.month())
            }
            Self::ThisYear => Period { start: NaiveDate::from_ymd_opt(a.year(), 1, 1).expect("valid"), end: a },
            Self::LastYear => Period::year(a.year() - 1),
            Self::Last12 => Period { start: add_months(first, -11), end: month_end(a) },
            Self::All => match doc.book.date_range() {
                Some((s, e)) => Period { start: s, end: e.max(a) },
                None => Period::year(a.year()),
            },
        }
    }
}

pub struct ReportsState {
    kind: ReportKind,
    preset: PeriodPreset,
    rollup: bool,
}

impl Default for ReportsState {
    fn default() -> Self {
        ReportsState { kind: ReportKind::default(), preset: PeriodPreset::default(), rollup: true }
    }
}

pub fn show(ui: &mut Ui, doc: &Doc, st: &mut ReportsState) -> Option<Action> {
    let p = pal(ui);
    header(ui, crate::i18n::t("Reports"), "");
    two_cols(
        ui,
        0.23,
        st,
        |ui, st| {
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                for k in ReportKind::ALL {
                    let (icon, label) = k.label();
                    let sel = st.kind == k;
                    let text = RichText::new(crate::trf!("{icon}  {label}")).color(if sel { p.accent } else { p.text });
                    if ui.add_sized([ui.available_width(), 30.0], egui::Button::selectable(sel, text)).clicked() {
                        st.kind = k;
                    }
                }
            });
        },
        |ui, st| {
            ui.horizontal(|ui| {
                if st.kind != ReportKind::NetWorth {
                    crate::forms::combo(ui, "rep_period", crate::i18n::t("Period"), st.preset.label(), 150.0, |ui| {
                        for pr in PeriodPreset::ALL {
                            ui.selectable_value(&mut st.preset, pr, pr.label());
                        }
                    });
                    let per = st.preset.period(doc);
                    ui.label(weak(ui, crate::trf!("{} – {}", doc.fmt.date(per.start), doc.fmt.date(per.end))));
                }
                if matches!(st.kind, ReportKind::Spending | ReportKind::Income) {
                    ui.add_space(10.0);
                    ui.checkbox(&mut st.rollup, crate::i18n::t("Group subcategories"));
                }
            });
            ui.add_space(10.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match st.kind {
                ReportKind::Spending => by_category(ui, doc, st, CategoryKind::Expense),
                ReportKind::Income => by_category(ui, doc, st, CategoryKind::Income),
                ReportKind::CashFlow => cash_flow(ui, doc, st),
                ReportKind::NetWorth => net_worth(ui, doc),
            });
        },
    );
    None
}

fn by_category(ui: &mut Ui, doc: &Doc, st: &ReportsState, kind: CategoryKind) {
    let p = pal(ui);
    let fmt = &doc.fmt;
    let sym = doc.default_sym();
    let period = st.preset.period(doc);
    let cats = report::by_category(&doc.book, period, &AccountFilter::default(), kind, st.rollup);
    let total: Amount = cats.iter().map(|c| c.total).filter(|a| a.cents() > 0).sum();

    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, &crate::trf!("Total {}", fmt.money(total, sym)));
        spending_donut(ui, doc, &cats);
    });
    ui.add_space(14.0);
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let max = cats.first().map_or(0.0, |c| c.total.to_f64()).max(1.0);
        let bar_w = (ui.available_width() * 0.32).clamp(100.0, 360.0);
        egui::Grid::new("rep_cats").num_columns(5).striped(true).spacing([18.0, 6.0]).show(ui, |ui| {
            for h in [crate::i18n::t("Category"), "", crate::i18n::t("Amount"), crate::i18n::t("Share"), crate::i18n::t("Lines")] {
                ui.label(weak(ui, h).size(12.0).strong());
            }
            ui.end_row();
            for (i, c) in cats.iter().enumerate() {
                ui.label(&c.label);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(bar_w, 10.0), Sense::hover());
                let w = (c.total.to_f64().max(0.0) / max) as f32 * rect.width();
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(rect.min, egui::vec2(w.max(1.0), rect.height())),
                    CornerRadius::same(3),
                    p.series[i.min(9)],
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(money_rich(p, fmt, c.total, sym).strong()));
                let pct = if total.is_zero() { 0.0 } else { c.total.to_f64() / total.to_f64() * 100.0 };
                ui.label(weak(ui, fmt.percent(pct, 1)));
                ui.label(weak(ui, c.count.to_string()));
                ui.end_row();
            }
        });
    });
}

fn cash_flow(ui: &mut Ui, doc: &Doc, st: &ReportsState) {
    let p = pal(ui);
    let fmt = &doc.fmt;
    let sym = doc.default_sym();
    let period = st.preset.period(doc);
    let months = report::monthly_cash_flow(&doc.book, period, &AccountFilter::default());
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, crate::i18n::t("Monthly income and expenses"));
        charts::cash_flow(ui, "rep_flow", &months, fmt, sym, 300.0, true);
    });
    ui.add_space(14.0);
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        egui::Grid::new("rep_flow_tbl").num_columns(4).striped(true).spacing([30.0, 6.0]).show(ui, |ui| {
            for h in [crate::i18n::t("Month"), crate::i18n::t("Income"), crate::i18n::t("Expenses"), crate::i18n::t("Net")] {
                ui.label(weak(ui, h).size(12.0).strong());
            }
            ui.end_row();
            let (mut ti, mut te) = (Amount::ZERO, Amount::ZERO);
            for m in &months {
                ui.label(fmt.month_year(m.year, m.month));
                ui.label(RichText::new(fmt.money(m.income, sym)).color(p.positive));
                ui.label(RichText::new(fmt.money(m.expense, sym)).color(p.negative));
                ui.label(money_rich(p, fmt, m.net(), sym).strong());
                ui.end_row();
                ti += m.income;
                te += m.expense;
            }
            ui.label(RichText::new(crate::i18n::t("Total")).strong());
            ui.label(RichText::new(fmt.money(ti, sym)).color(p.positive).strong());
            ui.label(RichText::new(fmt.money(te, sym)).color(p.negative).strong());
            ui.label(money_rich(p, fmt, ti - te, sym).strong());
            ui.end_row();
        });
    });
}

fn net_worth(ui: &mut Ui, doc: &Doc) {
    let fmt = &doc.fmt;
    let sym = doc.default_sym();
    let book = &doc.book;
    let Some((first, _)) = book.date_range() else { return };
    let series = report::net_worth_series(book, Period { start: first, end: doc.as_of }, book.info.default_currency);
    let pts: Vec<(NaiveDate, f64)> = series.iter().map(|(d, a)| (*d, a.to_f64())).collect();
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, crate::i18n::t("Net worth (month end)"));
        charts::balance_line(ui, "rep_nw", &pts, fmt, sym, 320.0);
    });
    ui.add_space(14.0);
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        egui::Grid::new("rep_nw_tbl").num_columns(3).striped(true).spacing([30.0, 6.0]).show(ui, |ui| {
            for h in [crate::i18n::t("Month end"), crate::i18n::t("Net worth"), crate::i18n::t("Change")] {
                ui.label(weak(ui, h).size(12.0).strong());
            }
            ui.end_row();
            let p = pal(ui);
            let mut prev: Option<Amount> = None;
            let rows: Vec<_> = series.iter().map(|(d, a)| (*d, *a)).collect();
            let mut out = Vec::new();
            for (d, a) in rows {
                out.push((d, a, prev.map(|pv| a - pv)));
                prev = Some(a);
            }
            for (d, a, ch) in out.into_iter().rev() {
                ui.label(fmt.date(d));
                ui.label(money_rich(p, fmt, a, sym).strong());
                match ch {
                    Some(c) => ui.label(RichText::new(fmt.money(c, sym)).color(crate::widgets::signed_color(p, c))),
                    None => ui.label(""),
                };
                ui.end_row();
            }
        });
    });
}
