//! Reports: spending/income by category, cash flow, net worth.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, Align, CornerRadius, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use mny_model::report::{self, AccountFilter, CategoryLine, CategoryTotal, Period, add_months, month_end};
use mny_model::{Amount, CategoryKind};

use crate::app::{Action, Doc};
use crate::charts;
use crate::theme::pal;
use crate::views::home::{DonutSlice, other_categories, spending_donut};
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
    /// The category whose transactions are listed instead of the chart
    /// (Money's zoom on a report). It stays open when the period changes.
    detail: Option<DonutSlice>,
}

impl Default for ReportsState {
    fn default() -> Self {
        ReportsState { kind: ReportKind::default(), preset: PeriodPreset::default(), rollup: true, detail: None }
    }
}

pub fn show(ui: &mut Ui, doc: &Doc, st: &mut ReportsState) -> Option<Action> {
    let p = pal(ui);
    let mut action = None;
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
                        st.detail = None;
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
                    // The categories listed change: back to the chart.
                    if ui.checkbox(&mut st.rollup, crate::i18n::t("Group subcategories")).changed() {
                        st.detail = None;
                    }
                }
            });
            ui.add_space(10.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match st.kind {
                ReportKind::Spending => action = by_category(ui, doc, st, CategoryKind::Expense),
                ReportKind::Income => action = by_category(ui, doc, st, CategoryKind::Income),
                ReportKind::CashFlow => cash_flow(ui, doc, st),
                ReportKind::NetWorth => net_worth(ui, doc),
            });
        },
    );
    action
}

fn by_category(ui: &mut Ui, doc: &Doc, st: &mut ReportsState, kind: CategoryKind) -> Option<Action> {
    let p = pal(ui);
    let fmt = &doc.fmt;
    let sym = doc.default_sym();
    let period = st.preset.period(doc);
    let cats = report::by_category(&doc.book, period, &AccountFilter::default(), kind, st.rollup);
    if let Some(detail) = st.detail {
        return category_detail(ui, doc, st, kind, period, &cats, detail);
    }
    let total: Amount = cats.iter().map(|c| c.total).filter(|a| a.cents() > 0).sum();

    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, &crate::trf!("Total {}", fmt.money(total, sym)));
        if let Some(slice) = spending_donut(ui, doc, &cats, true) {
            st.detail = Some(slice);
        }
        if !cats.is_empty() {
            ui.add_space(6.0);
            ui.label(weak(ui, crate::i18n::t("Click a category to see its transactions.")).size(12.0));
        }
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
                let name = ui.selectable_label(false, crate::i18n::tr_dyn(&c.label)).on_hover_text(crate::i18n::t("Show its transactions"));
                if name.clicked() {
                    st.detail = Some(DonutSlice::Category(c.category));
                }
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
    None
}

/// The transactions behind one category of the chart, or behind its
/// "Other" slice, in the period chosen.
fn category_detail(
    ui: &mut Ui,
    doc: &Doc,
    st: &mut ReportsState,
    kind: CategoryKind,
    period: Period,
    cats: &[CategoryTotal],
    detail: DonutSlice,
) -> Option<Action> {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let (keys, label) = match detail {
        DonutSlice::Category(c) => {
            let label = cats.iter().find(|x| x.category == c).map(|x| x.label.clone());
            (vec![c], label.unwrap_or_else(|| c.map_or_else(|| "(uncategorised)".to_string(), |c| book.category_path(c))))
        }
        DonutSlice::Other => (other_categories(cats), crate::i18n::t("Other").to_string()),
    };
    let lines = report::category_detail(book, period, &AccountFilter::default(), kind, st.rollup, &keys);
    let total: Amount = lines.iter().map(|l| l.amount).sum();
    let mut action = None;
    if ui.button(crate::i18n::t("← All categories")).clicked() {
        st.detail = None;
    }
    ui.add_space(8.0);
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            section_title(ui, &crate::i18n::tr_dyn(&label));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(money_rich(p, fmt, total, doc.default_sym()).size(15.0).strong());
            });
        });
        ui.label(weak(ui, crate::trf!("{} line(s) · {} – {}", lines.len(), fmt.date(period.start), fmt.date(period.end))).size(12.0));
        ui.add_space(8.0);
        if lines.is_empty() {
            ui.label(weak(ui, crate::i18n::t("Nothing in this category for this period.")));
        } else {
            // Grouped or "Other": each line's own category tells them apart,
            // under a category without its name repeated.
            let show_category = st.rollup || detail == DonutSlice::Other;
            let parent = match detail {
                DonutSlice::Category(Some(c)) => Some(book.category_path(c)),
                _ => None,
            };
            action = detail_table(ui, doc, &lines, show_category, parent.as_deref());
        }
    });
    action
}

/// One row per line; a click opens the transaction in its register.
fn detail_table(ui: &mut Ui, doc: &Doc, lines: &[CategoryLine], show_category: bool, parent: Option<&str>) -> Option<Action> {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let p = pal(ui);
    let mut action = None;
    let show_memo = lines.iter().any(|l| !l.memo.is_empty());
    // Payee, category and memo share the width left, by weight.
    let weights = [0.3, if show_category { 0.42 } else { 0.0 }, if show_memo { 0.28 } else { 0.0 }];
    let columns = 4 + weights.iter().filter(|w| **w > 0.0).count();
    // The spacing between columns is inherited (wider inside two columns).
    let fixed = 86.0 + 140.0 + 110.0 + 30.0 + columns as f32 * ui.spacing().item_spacing.x;
    let flex = (ui.available_width() - fixed).max(240.0);
    let width = |w: f32| (flex * w / weights.iter().sum::<f32>()).floor();
    let mut table = TableBuilder::new(ui)
        .id_salt("rep_detail")
        .striped(true)
        .resizable(false)
        .vscroll(false)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::exact(86.0))
        .column(Column::exact(140.0).clip(true))
        .column(Column::exact(width(weights[0])).clip(true));
    let mut titles = vec![crate::i18n::t("Date"), crate::i18n::t("Account"), crate::i18n::t("Payee")];
    if show_category {
        table = table.column(Column::exact(width(weights[1])).clip(true));
        titles.push(crate::i18n::t("Category"));
    }
    if show_memo {
        table = table.column(Column::exact(width(weights[2])).clip(true));
        titles.push(crate::i18n::t("Memo"));
    }
    table = table.column(Column::exact(110.0)).column(Column::exact(30.0));
    titles.extend([crate::i18n::t("Amount"), ""]);
    table
        .header(22.0, |mut h| {
            for title in &titles {
                h.col(|ui| {
                    let text = weak(ui, *title).size(12.0).strong();
                    if *title == crate::i18n::t("Amount") {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(text));
                    } else {
                        ui.label(text);
                    }
                });
            }
        })
        .body(|body| {
            body.rows(24.0, lines.len(), |mut row| {
                let l = &lines[row.index()];
                row.col(|ui| {
                    ui.label(fmt.date(l.date));
                });
                row.col(|ui| {
                    ui.label(weak(ui, book.account(l.account).map_or("?", |a| a.name.as_str())));
                });
                row.col(|ui| {
                    ui.label(book.payee_name(l.payee));
                });
                if show_category {
                    row.col(|ui| {
                        let path = l.category.map_or_else(|| "(uncategorised)".to_string(), |c| book.category_path(c));
                        let short = parent.and_then(|p| path.strip_prefix(p)).and_then(|rest| rest.strip_prefix(" : "));
                        ui.label(crate::i18n::tr_dyn(short.unwrap_or(&path)));
                    });
                }
                if show_memo {
                    row.col(|ui| {
                        ui.label(weak(ui, &l.memo));
                    });
                }
                row.col(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(fmt.money(l.amount, doc.sym(l.account))).color(p.text));
                    });
                });
                row.col(|ui| {
                    let open = ui.small_button("↗").on_hover_text(crate::i18n::t("Show in its register"));
                    if open.accessible_name(crate::i18n::t("Show in register")).clicked() {
                        action = Some(Action::Reveal(l.account, l.txn));
                    }
                });
                if row.response().clicked() {
                    action = Some(Action::Reveal(l.account, l.txn));
                }
            });
        });
    action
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
    let series = report::net_worth_series(book, Period { start: first, end: doc.as_of }, book.info().default_currency);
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
