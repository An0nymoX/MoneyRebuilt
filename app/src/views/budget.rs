//! Budget vs actual, laid out like Money's "Synthèse budgétaire", with the
//! plan editor (amount and frequency per category) and budget management.

use std::collections::HashMap;

use chrono::Datelike;
use eframe::egui::{self, Align, Layout, RichText, Ui};
use mny_model::report::{self, AccountFilter, BudgetLine, Period};
use mny_model::{Amount, Budget, CategoryId, CategoryKind, Frequency};

use crate::app::{Action, Doc, Outcome};
use crate::forms;
use crate::theme::pal;
use crate::views::{header, weak_text};
use crate::widgets::{self, card, money_rich, section_title, stat_tile, weak};

#[derive(Default)]
pub struct BudgetState {
    budget: Option<i32>,
    year: Option<i32>,
    month: Option<u32>,
    whole_year: bool,
    editing: bool,
    /// Amount fields being typed, per category.
    buffers: HashMap<CategoryId, String>,
    buffers_rev: u64,
    naming: Option<Naming>,
    error: Option<String>,
}

impl BudgetState {
    pub fn set_period(&mut self, year: i32, month: u32) {
        self.year = Some(year);
        self.month = Some(month.clamp(1, 12));
    }

    pub fn set_budget(&mut self, id: i32) {
        self.budget = Some(id);
    }
}

struct Naming {
    /// `None` creates a budget; `Some(id)` renames it.
    rename: Option<i32>,
    name: String,
    copy: bool,
}

const FREQUENCIES: [(&str, i32, f64); 7] = [
    ("weekly", 2, 1.0),
    ("every 2 weeks", 2, 2.0),
    ("monthly", 3, 1.0),
    ("every 2 months", 3, 2.0),
    ("quarterly", 4, 1.0),
    ("every 6 months", 3, 6.0),
    ("yearly", 5, 1.0),
];

fn frequency_label(f: Frequency) -> String {
    FREQUENCIES
        .iter()
        .find(|(_, c, n)| *c == f.code && (*n - f.count).abs() < 1e-9)
        .map_or_else(|| crate::i18n::t(f.label()).to_string(), |(l, _, _)| crate::i18n::t(l).to_string())
}

fn budget_label(doc: &Doc, b: &Budget) -> String {
    let name = if b.name.is_empty() { crate::trf!("Budget {}", b.id) } else { b.name.clone() };
    match b.modified {
        Some(d) => crate::trf!("{name} · edited {}", doc.fmt.date(d)),
        None => name,
    }
}

enum Cmd {
    Select(i32),
    SetItem(CategoryId, Amount, Frequency),
    Remove(CategoryId),
    Delete(i32),
    Name { rename: Option<i32>, name: String, copy_from: Option<i32> },
}

pub fn show(ui: &mut Ui, doc: &mut Doc, st: &mut BudgetState) -> Option<Action> {
    let mut cmds: Vec<Cmd> = Vec::new();
    let mut action = None;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = pal(ui);
        let sym = doc.default_sym();

        let usable: Vec<&Budget> = if doc.editable {
            book.budgets().iter().filter(|b| !b.simple || b.items.iter().any(|i| !i.amount_per_period.is_zero())).collect()
        } else {
            book.budgets().iter().filter(|b| b.items.iter().any(|i| !i.amount_per_period.is_zero())).collect()
        };
        header(ui, crate::i18n::t("Budget"), crate::i18n::t("Planned versus actual, including scheduled bills — as Money's budget summary"));
        if usable.is_empty() {
            card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(weak(ui, crate::i18n::t("This file has no budget yet.")));
                if doc.editable && forms::primary(ui, crate::i18n::t("+ Create a budget")).clicked() {
                    st.naming = Some(Naming { rename: None, name: crate::i18n::t("My budget").into(), copy: false });
                }
            });
        } else {
            if st.budget.is_none_or(|id| !usable.iter().any(|b| b.id == id)) {
                st.budget = book.default_budget().map(|b| b.id).filter(|id| usable.iter().any(|b| b.id == *id)).or(usable.first().map(|b| b.id));
            }
            let year = *st.year.get_or_insert(doc.as_of.year());
            let month = *st.month.get_or_insert(doc.as_of.month());
            let budget = usable.iter().find(|b| Some(b.id) == st.budget).copied()?;

            ui.horizontal(|ui| {
                forms::combo(ui, "bgt_pick", crate::i18n::t("Budget"), budget_label(doc, budget), 300.0, |ui| {
                    for b in &usable {
                        let mut label = budget_label(doc, b);
                        if book.default_budget().is_some_and(|d| d.id == b.id) {
                            label.push_str(crate::i18n::t("  (default)"));
                        }
                        if ui.selectable_label(st.budget == Some(b.id), label).clicked() {
                            st.budget = Some(b.id);
                            if doc.editable {
                                cmds.push(Cmd::Select(b.id));
                            }
                        }
                    }
                });
                ui.add_space(16.0);
                let step = |st: &mut BudgetState, delta: i32| {
                    if st.whole_year {
                        st.year = Some(year + delta);
                    } else {
                        let d = report::add_months(chrono::NaiveDate::from_ymd_opt(year, month, 1).expect("valid"), delta);
                        st.year = Some(d.year());
                        st.month = Some(d.month());
                    }
                };
                if ui.button("◀").clicked() {
                    step(st, -1);
                }
                let label = if st.whole_year { year.to_string() } else { fmt.month_year(year, month) };
                ui.label(RichText::new(label).strong().size(15.0));
                if ui.button("▶").clicked() {
                    step(st, 1);
                }
                ui.add_space(12.0);
                ui.toggle_value(&mut st.whole_year, crate::i18n::t("Whole year"));
                if doc.editable {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.menu_button("⋯", |ui| {
                            if ui.button(crate::i18n::t("+ New budget…")).clicked() {
                                st.naming = Some(Naming { rename: None, name: String::new(), copy: false });
                            }
                            if ui.button(crate::i18n::t("⎘ Copy this budget…")).clicked() {
                                st.naming = Some(Naming { rename: None, name: crate::trf!("{} (copy)", budget_label(doc, budget)), copy: true });
                            }
                            if ui.button(crate::i18n::t("✏ Rename…")).clicked() {
                                st.naming = Some(Naming { rename: Some(budget.id), name: budget.name.clone(), copy: false });
                            }
                            ui.separator();
                            if ui.button(RichText::new(crate::i18n::t("🗑 Delete this budget")).color(p.negative)).clicked() {
                                cmds.push(Cmd::Delete(budget.id));
                            }
                        });
                        let text = if st.editing { crate::i18n::t("✔ Done") } else { crate::i18n::t("✏ Edit plan") };
                        if forms::primary(ui, text).clicked() {
                            st.editing = !st.editing;
                        }
                    });
                }
            });
            ui.add_space(12.0);

            let period = if st.whole_year { Period::year(year) } else { Period::month(year, month) };
            let rep = report::budget_report(book, budget, period, &AccountFilter::default());

            ui.columns(3, |c| {
                stat_tile(
                    &mut c[0],
                    crate::i18n::t("Income"),
                    RichText::new(fmt.money(rep.income_actual, sym)).color(p.positive),
                    Some(weak_text(p, crate::trf!("budgeted {}", fmt.money(rep.income_budgeted, sym)))),
                );
                stat_tile(
                    &mut c[1],
                    crate::i18n::t("Spending"),
                    RichText::new(fmt.money(rep.expense_actual, sym)).color(p.negative),
                    Some(weak_text(p, crate::trf!("budgeted {}", fmt.money(rep.expense_budgeted, sym)))),
                );
                stat_tile(
                    &mut c[2],
                    crate::i18n::t("Remaining (income − spending)"),
                    money_rich(p, fmt, rep.remaining_actual(), sym),
                    Some(weak_text(p, crate::trf!("budgeted {}", fmt.money(rep.remaining_budgeted(), sym)))),
                );
            });
            ui.add_space(14.0);
            forms::error_line(ui, &st.error);

            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if st.editing {
                    if st.buffers_rev != doc.revision {
                        st.buffers.clear();
                        st.buffers_rev = doc.revision;
                    }
                    plan_editor(ui, doc, budget, st, &mut cmds);
                    ui.add_space(14.0);
                }
                if rep.lines.is_empty() && !st.editing {
                    card(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(weak(ui, crate::i18n::t("This budget has no lines yet. Use “✏ Edit plan” to add categories and amounts.")));
                    });
                }
                for (kind, title) in [(CategoryKind::Expense, crate::i18n::t("Spending")), (CategoryKind::Income, crate::i18n::t("Income"))] {
                    let rows: Vec<&BudgetLine> = rep.lines.iter().filter(|l| l.kind == kind).collect();
                    if rows.is_empty() {
                        continue;
                    }
                    card(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        section_title(ui, title);
                        let bar_w = (ui.available_width() * 0.24).clamp(110.0, 300.0);
                        egui::Grid::new(("bgt", title)).num_columns(5).striped(true).spacing([20.0, 7.0]).show(ui, |ui| {
                            for h in [crate::i18n::t("Category"), crate::i18n::t("Budgeted"), crate::i18n::t("Actual"), crate::i18n::t("Difference"), ""] {
                                ui.label(weak(ui, h).size(12.0).strong());
                            }
                            ui.end_row();
                            for l in rows {
                                ui.label(crate::i18n::tr_dyn(&l.label));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let r = ui.label(fmt.money(l.budgeted, sym));
                                    if !l.from_bills.is_zero() {
                                        ui.label(RichText::new("📅").size(11.0))
                                            .on_hover_text(crate::trf!("Includes {} from scheduled bills", fmt.money(l.from_bills, sym)));
                                    }
                                    r
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(fmt.money(l.actual, sym)).strong()));
                                let diff = l.difference();
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(fmt.money(diff, sym)).color(widgets::signed_color(p, diff)))
                                });
                                let frac = if l.budgeted.is_zero() {
                                    if l.actual.is_zero() { 0.0 } else { 1.0 }
                                } else {
                                    (l.actual.to_f64() / l.budgeted.to_f64()) as f32
                                };
                                let color = match kind {
                                    CategoryKind::Expense if frac > 1.0 => p.negative,
                                    CategoryKind::Expense if frac > 0.85 => p.warning,
                                    CategoryKind::Expense => p.accent,
                                    CategoryKind::Income => p.positive,
                                };
                                ui.horizontal(|ui| {
                                    widgets::progress(ui, frac, color, bar_w);
                                    ui.label(weak(ui, fmt.percent(frac as f64 * 100.0, 0)).size(11.5));
                                });
                                ui.end_row();
                            }
                        });
                    });
                    ui.add_space(14.0);
                }
                if !rep.unbudgeted_expense.is_zero() || !rep.unbudgeted_income.is_zero() {
                    ui.label(
                        weak(
                            ui,
                            crate::trf!(
                                "Not covered by this budget (excluded from the totals, like Money): spending {} · income {}",
                                fmt.money(rep.unbudgeted_expense, sym),
                                fmt.money(rep.unbudgeted_income, sym)
                            ),
                        )
                        .size(12.0),
                    );
                }
                ui.label(
                    weak(ui, crate::i18n::t("A budget line covers its category and any subcategory without its own line. Scheduled bills add to the line of their category."))
                        .size(11.5),
                );
            });
        }
    }

    naming_dialog(ui.ctx(), st, &mut cmds);
    for cmd in cmds {
        let budget = st.budget;
        let result = match cmd {
            Cmd::Select(id) => doc.apply(crate::i18n::t("choose budget"), |b| b.set_active_budget(id).map(|_| Outcome::Done)),
            Cmd::SetItem(cat, amount, freq) => {
                let Some(bid) = budget else { continue };
                doc.apply(crate::i18n::t("change budget"), |b| b.set_budget_item(bid, cat, amount, freq).map(|_| Outcome::Done))
            }
            Cmd::Remove(cat) => {
                let Some(bid) = budget else { continue };
                doc.apply(crate::i18n::t("remove budget line"), |b| b.remove_budget_item(bid, cat).map(|_| Outcome::Done))
            }
            Cmd::Delete(id) => {
                let r = doc.apply(crate::i18n::t("delete budget"), |b| b.delete_budget(id).map(|_| Outcome::Done));
                if r.is_ok() {
                    st.budget = None;
                    action = Some(Action::Toast(crate::i18n::t("Budget deleted — Ctrl+Z to undo.").into()));
                }
                r
            }
            Cmd::Name { rename: Some(id), name, .. } => {
                doc.apply(crate::i18n::t("rename budget"), |b| b.rename_budget(id, &name).map(|_| Outcome::Done))
            }
            Cmd::Name { rename: None, name, copy_from } => {
                let r = doc.apply(crate::i18n::t("new budget"), |b| {
                    let id = b.add_budget(&name, copy_from)?;
                    b.set_active_budget(id)?;
                    Ok(Outcome::Id(id))
                });
                if let Ok(Outcome::Id(id)) = r {
                    st.budget = Some(id);
                    st.editing = true;
                }
                r
            }
        };
        if let Err(e) = result {
            st.error = Some(e);
        } else {
            st.error = None;
        }
    }
    action
}

fn plan_editor(ui: &mut Ui, doc: &Doc, budget: &Budget, st: &mut BudgetState, cmds: &mut Vec<Cmd>) {
    let book = &doc.book;
    let fmt = &doc.fmt;
    let sym = doc.default_sym();
    card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, crate::i18n::t("Plan — what you expect per category"));
        ui.label(
            weak(
                ui,
                crate::i18n::t("Amounts are positive (spent for expenses, received for income). Scheduled bills are added on top automatically."),
            )
            .size(11.5),
        );
        ui.add_space(6.0);
        for kind in [CategoryKind::Expense, CategoryKind::Income] {
            let mut items: Vec<(CategoryId, String, Amount, Frequency)> = budget
                .items
                .iter()
                .filter_map(|i| {
                    let c = i.category?;
                    let cat = book.category(c)?;
                    (cat.kind == kind).then(|| (c, book.category_path(c), i.amount_per_period.abs(), i.frequency))
                })
                .collect();
            items.sort_by_key(|(_, path, _, _)| path.to_lowercase());
            ui.add_space(4.0);
            ui.label(RichText::new(if kind == CategoryKind::Expense { crate::i18n::t("Expenses") } else { crate::i18n::t("Income") }).strong());
            egui::Grid::new(("plan", kind == CategoryKind::Expense)).num_columns(5).striped(true).spacing([16.0, 4.0]).show(ui, |ui| {
                for h in [crate::i18n::t("Category"), crate::i18n::t("Amount"), crate::i18n::t("Frequency"), crate::i18n::t("≈ per month"), ""] {
                    ui.label(weak(ui, h).size(11.5));
                }
                ui.end_row();
                for (cat, path, amount, freq) in &items {
                    ui.label(path);
                    let buf = st.buffers.entry(*cat).or_insert_with(|| fmt.amount_input(*amount));
                    let r = ui
                        .add_sized([110.0, 22.0], egui::TextEdit::singleline(buf).align(egui::Align2::RIGHT_CENTER))
                        .accessible_name(crate::trf!("Amount for {path}"));
                    if r.lost_focus() {
                        match Amount::parse(buf) {
                            Some(a) if a.abs() != *amount => cmds.push(Cmd::SetItem(*cat, a.abs(), *freq)),
                            Some(_) => {}
                            None if buf.trim().is_empty() => cmds.push(Cmd::SetItem(*cat, Amount::ZERO, *freq)),
                            None => {
                                st.error = Some(crate::trf!("“{}” is not an amount.", buf.trim()));
                            }
                        }
                    }
                    forms::combo(ui, ("plan_freq", *cat), &crate::trf!("Frequency for {path}"), frequency_label(*freq), 130.0, |ui| {
                        for (label, code, count) in FREQUENCIES {
                            let f = Frequency { code, count };
                            if ui.selectable_label(*freq == f, crate::i18n::t(label)).clicked() && *freq != f {
                                let a = Amount::parse(st.buffers.get(cat).map_or("", |s| s.as_str())).map_or(*amount, |a| a.abs());
                                cmds.push(Cmd::SetItem(*cat, a, f));
                            }
                        }
                    });
                    let monthly = Amount((amount.0 as f64 * freq.per_year() / 12.0).round() as i64);
                    ui.label(weak(ui, fmt.money(monthly, sym)));
                    if ui.small_button("✕").on_hover_text(crate::i18n::t("Remove this line")).clicked() {
                        cmds.push(Cmd::Remove(*cat));
                    }
                    ui.end_row();
                }
            });
            let have: Vec<CategoryId> = items.iter().map(|i| i.0).collect();
            let choices: Vec<_> = forms::category_choices(book, Some(kind)).into_iter().filter(|c| !have.contains(&c.value)).collect();
            ui.horizontal(|ui| {
                ui.label(weak(ui, crate::i18n::t("Add:")));
                if let Some(c) = forms::picker(
                    ui,
                    ("plan_add", kind == CategoryKind::Expense),
                    if kind == CategoryKind::Expense { crate::i18n::t("Add expense category") } else { crate::i18n::t("Add income category") },
                    crate::i18n::t("choose a category…"),
                    &choices,
                    260.0,
                ) {
                    cmds.push(Cmd::SetItem(c, Amount::ZERO, Frequency::MONTHLY));
                }
            });
        }
    });
}

fn naming_dialog(ctx: &egui::Context, st: &mut BudgetState, cmds: &mut Vec<Cmd>) {
    let Some(n) = &mut st.naming else { return };
    let title = if n.rename.is_some() {
        crate::i18n::t("Rename budget")
    } else if n.copy {
        crate::i18n::t("Copy budget")
    } else {
        crate::i18n::t("New budget")
    };
    let mut ok = false;
    let mut cancel = false;
    let res = forms::dialog(ctx, "budget_name", title, 360.0, |ui| {
        forms::caption(ui, crate::i18n::t("Name"));
        let r = ui.add(egui::TextEdit::singleline(&mut n.name).desired_width(f32::INFINITY)).accessible_name(crate::i18n::t("Budget name"));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            ok = true;
        }
        let (o, c) = forms::dialog_buttons(ui, if n.rename.is_some() { crate::i18n::t("Rename") } else { crate::i18n::t("Create") });
        ok |= o;
        cancel = c;
    });
    if res.dismissed || cancel {
        st.naming = None;
    } else if ok {
        let copy_from = if n.copy { st.budget } else { None };
        cmds.push(Cmd::Name { rename: n.rename, name: n.name.clone(), copy_from });
        st.naming = None;
    }
}
