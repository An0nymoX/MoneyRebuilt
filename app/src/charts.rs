//! Chart helpers on top of egui_plot.

use eframe::egui::{Color32, Ui};
use egui_plot::{Bar, BarChart, Corner, Legend, Line, Plot, PlotPoints, uniform_grid_spacer};
use mny_model::report::MonthTotals;

use crate::fmt::Fmt;
use crate::theme::pal;

fn base_plot<'a>(id: &str, height: f32) -> Plot<'a> {
    Plot::new(id.to_string())
        .height(height)
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_double_click_reset(false)
        .show_grid([false, true])
        .y_axis_min_width(46.0)
}

/// Grouped monthly income/expense bars with an optional net line.
pub fn cash_flow(ui: &mut Ui, id: &str, months: &[MonthTotals], fmt: &Fmt, sym: &str, height: f32, show_net: bool) {
    let p = pal(ui);
    let labels: Vec<String> = months.iter().map(|m| crate::trf!("{} {:02}", fmt.month(m.month), m.year % 100)).collect();
    let mk = |values: Vec<(f64, f64, String)>, color: Color32, offset: f64| -> Vec<Bar> {
        values.into_iter().enumerate().map(|(i, (v, _, name))| Bar::new(i as f64 + offset, v).width(0.36).fill(color).name(name)).collect()
    };
    let inc: Vec<(f64, f64, String)> = months.iter().zip(&labels).map(|(m, l)| (m.income.to_f64(), 0.0, l.clone())).collect();
    let exp: Vec<(f64, f64, String)> = months.iter().zip(&labels).map(|(m, l)| (m.expense.to_f64(), 0.0, l.clone())).collect();
    let net: Vec<[f64; 2]> = months.iter().enumerate().map(|(i, m)| [i as f64, m.net().to_f64()]).collect();

    let f1 = fmt.clone();
    let f2 = fmt.clone();
    let f3 = fmt.clone();
    let s1 = sym.to_string();
    let s2 = sym.to_string();
    let n = labels.len();
    let mut plot = base_plot(id, height);
    if show_net {
        plot = plot.legend(Legend::default().position(Corner::RightTop).background_alpha(0.85));
    }
    plot.x_grid_spacer(uniform_grid_spacer(move |_| if n > 18 { [3.0, 6.0, 12.0] } else { [1.0, 3.0, 12.0] }))
        .x_axis_formatter(move |mark, _| {
            let i = mark.value.round();
            if (mark.value - i).abs() < 1e-6 && i >= 0.0 && (i as usize) < labels.len() { labels[i as usize].clone() } else { String::new() }
        })
        .y_axis_formatter(move |mark, _| f1.compact(mark.value))
        .show(ui, |pu| {
            pu.bar_chart(
                BarChart::new(crate::i18n::t("Income"), mk(inc, p.positive, -0.19)).color(p.positive).element_formatter(Box::new(move |b, _| {
                    format!("{}\n{} : {}", b.name, crate::i18n::t("Income"), f2.money(amount(b.value), &s1))
                })),
            );
            pu.bar_chart(
                BarChart::new(crate::i18n::t("Expenses"), mk(exp, p.negative, 0.19)).color(p.negative).element_formatter(Box::new(move |b, _| {
                    format!("{}\n{} : {}", b.name, crate::i18n::t("Expenses"), f3.money(amount(b.value), &s2))
                })),
            );
            if show_net {
                pu.line(Line::new(crate::i18n::t("Net"), PlotPoints::new(net)).color(p.accent).width(2.0));
            }
        });
}

/// Filled line chart over month-end dates.
pub fn balance_line(ui: &mut Ui, id: &str, points: &[(chrono::NaiveDate, f64)], fmt: &Fmt, sym: &str, height: f32) {
    use chrono::Datelike;
    let p = pal(ui);
    let labels: Vec<String> = points.iter().map(|(d, _)| crate::trf!("{} {:02}", fmt.month(d.month()), d.year() % 100)).collect();
    let series: Vec<[f64; 2]> = points.iter().enumerate().map(|(i, (_, v))| [i as f64, *v]).collect();
    let min = points.iter().map(|(_, v)| *v).fold(f64::INFINITY, f64::min);
    let reference = if min.is_finite() && min > 0.0 { min * 0.9 } else { 0.0 };
    let f1 = fmt.clone();
    let f2 = fmt.clone();
    let s = sym.to_string();
    let n = labels.len();
    let lbl2 = labels.clone();
    base_plot(id, height)
        .x_grid_spacer(uniform_grid_spacer(move |_| {
            if n > 36 {
                [6.0, 12.0, 24.0]
            } else if n > 18 {
                [3.0, 6.0, 12.0]
            } else {
                [1.0, 3.0, 12.0]
            }
        }))
        .x_axis_formatter(move |mark, _| {
            let i = mark.value.round();
            if (mark.value - i).abs() < 1e-6 && i >= 0.0 && (i as usize) < labels.len() { labels[i as usize].clone() } else { String::new() }
        })
        .y_axis_formatter(move |mark, _| f1.compact(mark.value))
        .label_formatter(move |pos| {
            let pt = match pos {
                egui_plot::HoverPosition::NearDataPoint { position, .. } => *position,
                egui_plot::HoverPosition::Elsewhere { .. } => return None,
            };
            let i = pt.x.round().max(0.0) as usize;
            Some(crate::trf!("{}\n{}", lbl2.get(i).cloned().unwrap_or_default(), f2.money(amount(pt.y), &s)))
        })
        .include_y(reference)
        .show(ui, |pu| {
            pu.line(
                Line::new(crate::i18n::t("Net worth"), PlotPoints::new(series)).color(p.accent).width(2.2).fill(reference as f32).fill_alpha(0.12),
            );
        });
}

/// Converts a chart value back to an exact amount for display.
pub fn amount(v: f64) -> mny_model::Amount {
    mny_model::Amount((v * mny_model::Amount::SCALE as f64).round() as i64)
}

/// Projected balance as a step line over days, with the zero line. The x
/// axis counts days from the first point; marks fall on the 1st of each
/// month (and on Mondays when the period is short).
pub fn forecast(ui: &mut Ui, id: &str, daily: &[(chrono::NaiveDate, mny_model::Amount)], end: chrono::NaiveDate, fmt: &Fmt, sym: &str, height: f32) {
    use chrono::{Datelike, Duration, NaiveDate};
    let p = pal(ui);
    let Some(&(start, opening)) = daily.first() else { return };
    let x = move |d: NaiveDate| (d - start).num_days() as f64;
    let day = move |v: f64| start + Duration::days(v.round() as i64);
    // A step line: each change happens at the start of its day.
    let mut pts = vec![[0.0, opening.to_f64()]];
    let mut last = opening.to_f64();
    for &(d, b) in &daily[1..] {
        pts.push([x(d), last]);
        last = b.to_f64();
        pts.push([x(d), last]);
    }
    pts.push([x(end), last]);
    let weekly = x(end) <= 70.0;
    let spacer = move |input: egui_plot::GridInput| {
        let (lo, hi) = input.bounds;
        let mut marks = Vec::new();
        let mut d = day(lo.ceil());
        while x(d) <= hi {
            if d.day() == 1 {
                marks.push(egui_plot::GridMark { value: x(d), step_size: 30.0 });
            } else if weekly && d.weekday() == chrono::Weekday::Mon {
                marks.push(egui_plot::GridMark { value: x(d), step_size: 7.0 });
            }
            d += Duration::days(1);
        }
        marks
    };
    let (f1, f2, f3) = (fmt.clone(), fmt.clone(), fmt.clone());
    let s = sym.to_string();
    base_plot(id, height)
        .x_grid_spacer(spacer)
        .x_axis_formatter(move |mark, _| {
            let d = day(mark.value);
            if d.day() == 1 && d.month() == 1 {
                crate::trf!("{} {}", f1.month(1), d.year())
            } else if d.day() == 1 {
                f1.month(d.month()).to_string()
            } else {
                d.day().to_string()
            }
        })
        .y_axis_formatter(move |mark, _| f2.compact(mark.value))
        .label_formatter(move |pos| {
            let pt = match pos {
                egui_plot::HoverPosition::NearDataPoint { position, .. } => *position,
                egui_plot::HoverPosition::Elsewhere { .. } => return None,
            };
            Some(format!("{}\n{}", f3.date(day(pt.x)), f3.money(amount(pt.y), &s)))
        })
        .include_y(0.0)
        .show(ui, |pu| {
            pu.hline(egui_plot::HLine::new("0", 0.0).color(p.negative.gamma_multiply(0.6)).width(1.0));
            pu.line(
                Line::new(crate::i18n::t("Projected balance"), PlotPoints::new(pts))
                    .color(p.accent)
                    .width(2.2)
                    .allow_band(false)
                    .fill(0.0)
                    .fill_alpha(0.10),
            );
        });
}
