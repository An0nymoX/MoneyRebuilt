//! Securities: positions across accounts, prices and their history.

use chrono::NaiveDate;
use eframe::egui::{self, Align, Layout, RichText, Ui};
use egui_plot::{Line, Plot, PlotPoints};
use mny_model::performance::open_positions;
use mny_model::{AccountKind, Amount, SecurityId};

use crate::app::{Action, Doc, Outcome};
use crate::forms;
use crate::theme::pal;
use crate::views::header;
use crate::views::register::{parse_number, trim_qty};
use crate::widgets::{card, money_rich, section_title, weak};

#[derive(Default)]
pub struct SecuritiesState {
    selected: Option<SecurityId>,
    dialog: Option<SecDialog>,
    price: Option<PriceDialog>,
}

struct SecDialog {
    editing: Option<SecurityId>,
    name: String,
    symbol: String,
    error: Option<String>,
}

struct PriceDialog {
    security: SecurityId,
    date: NaiveDate,
    price: String,
    error: Option<String>,
}

pub fn show(ui: &mut Ui, doc: &mut Doc, st: &mut SecuritiesState) -> Option<Action> {
    let editable = doc.editable;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = pal(ui);
        let sym = doc.default_sym();
        header(ui, crate::i18n::t("Securities"), &crate::trf!("{} securities", book.securities.len()));
        if editable {
            ui.horizontal(|ui| {
                if forms::primary(ui, crate::i18n::t("+ New security")).clicked() {
                    st.dialog = Some(SecDialog { editing: None, name: String::new(), symbol: String::new(), error: None });
                }
            });
            ui.add_space(8.0);
        }
        // Total quantity held per security, across investment accounts.
        let mut held: std::collections::HashMap<SecurityId, f64> = Default::default();
        for a in book.accounts.iter().filter(|a| a.kind == AccountKind::Investment) {
            for h in open_positions(book, a.id, doc.as_of) {
                *held.entry(h.security).or_default() += h.quantity;
            }
        }
        let mut secs: Vec<_> = book.securities.iter().collect();
        secs.sort_by(|a, b| {
            let ha = held.get(&a.id).copied().unwrap_or(0.0) > 1e-9;
            let hb = held.get(&b.id).copied().unwrap_or(0.0) > 1e-9;
            hb.cmp(&ha).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if secs.is_empty() {
                    ui.label(weak(ui, crate::i18n::t("No securities. They are created when you record a purchase, or here.")));
                    return;
                }
                let ncols = if editable { 6 } else { 5 };
                egui::Grid::new("secs").num_columns(ncols).striped(true).spacing([26.0, 6.0]).show(ui, |ui| {
                    for h in [
                        crate::i18n::t("Security"),
                        crate::i18n::t("Symbol"),
                        crate::i18n::t("Held"),
                        crate::i18n::t("Last price"),
                        crate::i18n::t("Value"),
                    ] {
                        ui.label(weak(ui, h).size(12.0).strong());
                    }
                    if editable {
                        ui.label("");
                    }
                    ui.end_row();
                    for s in &secs {
                        let selected = st.selected == Some(s.id);
                        if ui.selectable_label(selected, RichText::new(&s.name).strong()).clicked() {
                            st.selected = if selected { None } else { Some(s.id) };
                        }
                        ui.label(weak(ui, &s.symbol));
                        let q = held.get(&s.id).copied().unwrap_or(0.0);
                        ui.label(if q.abs() > 1e-9 { trim_qty(q) } else { String::new() });
                        let last = book.latest_price(s.id);
                        match last {
                            Some((d, px)) => ui.label(crate::trf!("{}  ({})", fmt.amount(Amount::of_shares(1.0, px)), fmt.date(d))),
                            None => ui.label(weak(ui, "—")),
                        };
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some((_, px)) = last
                                && q.abs() > 1e-9
                            {
                                ui.label(money_rich(p, fmt, Amount::of_shares(q, px), sym));
                            }
                        });
                        if editable {
                            ui.horizontal(|ui| {
                                if ui.small_button(crate::i18n::t("Update price")).on_hover_text(crate::i18n::t("Record today's price")).clicked() {
                                    st.price = Some(PriceDialog {
                                        security: s.id,
                                        date: doc.as_of,
                                        price: last.map(|l| trim_qty(l.1).replace('.', &fmt.decimal().to_string())).unwrap_or_default(),
                                        error: None,
                                    });
                                }
                                if ui.small_button("✏").on_hover_text(crate::i18n::t("Rename")).clicked() {
                                    st.dialog = Some(SecDialog { editing: Some(s.id), name: s.name.clone(), symbol: s.symbol.clone(), error: None });
                                }
                            });
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some(sec) = st.selected.and_then(|id| book.security(id)) {
                ui.add_space(14.0);
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    section_title(ui, &crate::trf!("Price history — {}", sec.name));
                    let hist = book.prices.get(&sec.id).cloned().unwrap_or_default();
                    if hist.is_empty() {
                        ui.label(weak(ui, crate::i18n::t("No prices recorded.")));
                        return;
                    }
                    if hist.len() > 1 {
                        let pts: PlotPoints = hist
                            .iter()
                            .map(|(d, px)| [d.and_hms_opt(0, 0, 0).expect("midnight").and_utc().timestamp() as f64 / 86_400.0, *px])
                            .collect();
                        let fmt2 = fmt.clone();
                        Plot::new(("sec_hist", sec.id))
                            .height(200.0)
                            .allow_scroll(false)
                            .allow_drag(false)
                            .allow_zoom(false)
                            .x_axis_formatter(move |m, _| {
                                chrono::DateTime::from_timestamp((m.value * 86_400.0) as i64, 0)
                                    .map(|d| fmt2.date(d.date_naive()))
                                    .unwrap_or_default()
                            })
                            .show(ui, |plot| plot.line(Line::new(sec.name.clone(), pts).color(p.accent)));
                    }
                    ui.add_space(6.0);
                    egui::Grid::new("sec_prices").num_columns(2).striped(true).spacing([30.0, 3.0]).show(ui, |ui| {
                        for (d, px) in hist.iter().rev().take(24) {
                            ui.label(fmt.date(*d));
                            ui.label(fmt.amount(Amount::of_shares(1.0, *px)));
                            ui.end_row();
                        }
                    });
                });
            }
        });
    }
    sec_dialog(ui.ctx(), doc, st);
    price_dialog(ui.ctx(), doc, st);
    None
}

fn sec_dialog(ctx: &egui::Context, doc: &mut Doc, st: &mut SecuritiesState) {
    let Some(d) = &mut st.dialog else { return };
    let mut ok = false;
    let mut cancel = false;
    let res = forms::dialog(
        ctx,
        "sec_dialog",
        if d.editing.is_some() { crate::i18n::t("Edit security") } else { crate::i18n::t("New security") },
        380.0,
        |ui| {
            forms::caption(ui, crate::i18n::t("Name"));
            ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY)).accessible_name(crate::i18n::t("Security name"));
            forms::caption(ui, crate::i18n::t("Symbol (ticker or ISIN)"));
            ui.add(egui::TextEdit::singleline(&mut d.symbol).desired_width(160.0)).accessible_name(crate::i18n::t("Symbol"));
            forms::error_line(ui, &d.error);
            let (o, c) = forms::dialog_buttons(ui, crate::i18n::t("Save"));
            ok = o;
            cancel = c;
        },
    );
    if res.dismissed || cancel {
        st.dialog = None;
        return;
    }
    if ok {
        let (name, symbol) = (d.name.clone(), d.symbol.clone());
        let r = match d.editing {
            Some(id) => doc.apply(crate::i18n::t("edit security"), |b| b.update_security(id, &name, &symbol).map(|_| Outcome::Done)),
            None => doc.apply(crate::i18n::t("new security"), |b| b.add_security(&name, &symbol).map(Outcome::Id)),
        };
        match r {
            Ok(_) => st.dialog = None,
            Err(e) => d.error = Some(e),
        }
    }
}

fn price_dialog(ctx: &egui::Context, doc: &mut Doc, st: &mut SecuritiesState) {
    let Some(d) = &mut st.price else { return };
    let mut ok = false;
    let mut cancel = false;
    let name = doc.book.security(d.security).map_or(String::new(), |s| s.name.clone());
    let fmt = doc.fmt.clone();
    let res = forms::dialog(ctx, "price_dialog", &crate::trf!("Price of {name}"), 340.0, |ui| {
        egui::Grid::new("price_grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            ui.label(weak(ui, crate::i18n::t("Date")));
            forms::date_edit(ui, "price_date", crate::i18n::t("Date"), &mut d.date, &fmt);
            ui.end_row();
            ui.label(weak(ui, crate::i18n::t("Price")));
            let r = ui
                .add(egui::TextEdit::singleline(&mut d.price).desired_width(120.0).align(egui::Align2::RIGHT_CENTER))
                .accessible_name(crate::i18n::t("Price"));
            ok |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.end_row();
        });
        forms::error_line(ui, &d.error);
        let (o, c) = forms::dialog_buttons(ui, crate::i18n::t("Save"));
        ok |= o;
        cancel = c;
    });
    if res.dismissed || cancel {
        st.price = None;
        return;
    }
    if ok {
        let Some(px) = parse_number(&d.price) else {
            d.error = Some(crate::i18n::t("Enter a price.").into());
            return;
        };
        let (sec, date) = (d.security, d.date);
        match doc.apply(crate::i18n::t("update price"), |b| b.set_price(sec, date, px).map(|_| Outcome::Done)) {
            Ok(_) => st.price = None,
            Err(e) => d.error = Some(e),
        }
    }
}
