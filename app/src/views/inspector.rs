//! Data inspector: raw tables of the opened file, as stored by Money.

use eframe::egui::{self, Align, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};

use crate::app::{Action, Doc};
use crate::theme::pal;
use crate::views::{header, two_cols};
use crate::widgets::{self, card, weak};

pub struct InspectorState {
    selected: Option<String>,
    table_filter: String,
    row_filter: String,
    hide_empty: bool,
    show_system: bool,
    counts: Option<Vec<(String, usize, bool)>>,
    cache: Option<TableCache>,
}

impl Default for InspectorState {
    fn default() -> Self {
        InspectorState {
            selected: None,
            table_filter: String::new(),
            row_filter: String::new(),
            hide_empty: true,
            show_system: false,
            counts: None,
            cache: None,
        }
    }
}

impl InspectorState {
    pub fn select(&mut self, name: &str) {
        self.selected = Some(name.to_string());
    }
}

struct TableCache {
    key: (String, String, bool),
    columns: Vec<(String, &'static str, f32)>,
    rows: Vec<Vec<String>>,
    total: usize,
    error: Option<String>,
}

fn build(db: &mny_jet::Database, name: &str, filter: &str, hide_empty: bool) -> TableCache {
    let key = (name.to_string(), filter.to_string(), hide_empty);
    let res = db.table(name).and_then(|t| Ok((t.clone(), t.rows(db)?)));
    let (table, rows) = match res {
        Ok(v) => v,
        Err(e) => {
            return TableCache { key, columns: Vec::new(), rows: Vec::new(), total: 0, error: Some(e.to_string()) };
        }
    };
    let total = rows.len();
    let mut cells: Vec<Vec<String>> = rows.iter().map(|r| r.values().iter().map(|v| v.to_string()).collect()).collect();
    let needle = filter.trim().to_lowercase();
    if !needle.is_empty() {
        cells.retain(|r| r.iter().any(|c| c.to_lowercase().contains(&needle)));
    }
    let ncols = table.columns().len();
    let keep: Vec<usize> =
        (0..ncols).filter(|&i| !hide_empty || cells.iter().any(|r| !r[i].is_empty() && r[i] != crate::i18n::t("(no date)"))).collect();
    let columns = keep
        .iter()
        .map(|&i| {
            let c = &table.columns()[i];
            let longest = cells.iter().take(400).map(|r| r[i].chars().count()).max().unwrap_or(0).max(c.name.chars().count());
            (c.name.clone(), c.ty.name(), (longest as f32 * 7.4 + 18.0).clamp(46.0, 340.0))
        })
        .collect();
    let rows = cells.into_iter().map(|r| keep.iter().map(|&i| r[i].clone()).collect()).collect();
    TableCache { key, columns, rows, total, error: None }
}

pub fn show(ui: &mut Ui, doc: &Doc, st: &mut InspectorState) -> Option<Action> {
    let p = pal(ui);
    header(ui, crate::i18n::t("Data inspector"), crate::i18n::t("Raw tables exactly as stored in the file (read-only)"));
    let Some(db) = doc.db.as_ref() else {
        ui.label(weak(ui, crate::i18n::t("The data inspector shows the raw tables of Money files.")));
        return None;
    };

    if st.counts.is_none() {
        let counts = db
            .catalog()
            .iter()
            .map(|e| {
                let n = db.table(&e.name).and_then(|t| t.rows(db)).map_or(0, |r| r.len());
                (e.name.clone(), n, e.is_system())
            })
            .collect();
        st.counts = Some(counts);
    }

    two_cols(
        ui,
        0.2,
        st,
        |ui, st| {
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(egui::TextEdit::singleline(&mut st.table_filter).hint_text(crate::i18n::t("🔍  Tables")).desired_width(f32::INFINITY))
                    .accessible_name(crate::i18n::t("Filter tables"));
                ui.checkbox(&mut st.show_system, crate::i18n::t("System tables"));
                ui.add_space(4.0);
                let needle = st.table_filter.trim().to_lowercase();
                let h = (ui.available_height() - 8.0).max(200.0);
                egui::ScrollArea::vertical().id_salt("insp_tables").max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                    let counts = st.counts.clone().unwrap_or_default();
                    for (name, n, system) in counts {
                        if (system && !st.show_system) || (!needle.is_empty() && !name.to_lowercase().contains(&needle)) {
                            continue;
                        }
                        let sel = st.selected.as_deref() == Some(name.as_str());
                        if widgets::list_item(ui, &name, &n.to_string(), p.weak, sel).clicked() {
                            st.selected = Some(name.clone());
                        }
                    }
                });
            });
        },
        |ui, st| {
            let Some(name) = st.selected.clone() else {
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(weak(ui, crate::i18n::t("Pick a table on the left.")));
                });
                return;
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(&name).size(18.0).strong());
                ui.add_space(12.0);
                ui.add(egui::TextEdit::singleline(&mut st.row_filter).hint_text(crate::i18n::t("🔍  Filter rows")).desired_width(240.0))
                    .accessible_name(crate::i18n::t("Filter rows"));
                ui.checkbox(&mut st.hide_empty, crate::i18n::t("Hide empty columns"));
            });
            ui.add_space(6.0);
            let key = (name.clone(), st.row_filter.trim().to_lowercase(), st.hide_empty);
            if st.cache.as_ref().is_none_or(|c| c.key != key) {
                st.cache = Some(build(db, &name, &st.row_filter, st.hide_empty));
            }
            let cache = st.cache.as_ref().expect("built");
            if let Some(e) = &cache.error {
                ui.label(RichText::new(e).color(p.negative));
                return;
            }
            ui.label(weak(ui, crate::trf!("{} of {} rows · {} columns shown", cache.rows.len(), cache.total, cache.columns.len())).size(11.5));
            ui.add_space(4.0);
            let table_h = (ui.available_height() - 24.0).max(160.0);
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::ScrollArea::horizontal().id_salt("insp_grid").auto_shrink([false, true]).show(ui, |ui| {
                    let mut tb = TableBuilder::new(ui)
                        .id_salt(("inspector", &name))
                        .striped(true)
                        .sense(Sense::hover())
                        .cell_layout(Layout::left_to_right(Align::Center))
                        .min_scrolled_height(0.0)
                        .max_scroll_height(table_h);
                    for (_, _, w) in &cache.columns {
                        tb = tb.column(Column::exact(*w).clip(true));
                    }
                    tb.header(34.0, |mut h| {
                        for (col, ty, _) in &cache.columns {
                            h.col(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(col).size(12.0).strong());
                                    ui.label(weak(ui, *ty).size(10.0));
                                });
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(22.0, cache.rows.len(), |mut row| {
                            let r = &cache.rows[row.index()];
                            for cell in r {
                                row.col(|ui| {
                                    ui.label(RichText::new(cell).size(12.5)).on_hover_text(cell);
                                });
                            }
                        });
                    });
                });
            });
        },
    );
    None
}
