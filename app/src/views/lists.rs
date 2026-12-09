//! Category tree and payee list, with their management dialogs.

use std::collections::HashMap;

use chrono::NaiveDate;
use eframe::egui::{self, Align, Layout, RichText, Ui};
use mny_model::report::category_lines;
use mny_model::{Amount, CategoryId, CategoryKind, PayeeId};

use crate::app::{Action, Doc, Outcome};
use crate::forms;
use crate::theme::pal;
use crate::views::header;
use crate::widgets::{card, money_rich, weak};

#[derive(Default)]
pub struct ListsState {
    cat_filter: String,
    payee_filter: String,
    cat_dialog: Option<CatDialog>,
    payee_dialog: Option<PayeeDialog>,
}

enum CatMode {
    Add { parent: CategoryId },
    Rename(CategoryId),
    Move { id: CategoryId, parent: Option<CategoryId> },
    Delete { id: CategoryId, replacement: Option<CategoryId> },
}

struct CatDialog {
    mode: CatMode,
    name: String,
    error: Option<String>,
}

enum PayeeMode {
    Rename,
    Merge(Option<PayeeId>),
    Delete,
}

struct PayeeDialog {
    id: PayeeId,
    mode: PayeeMode,
    name: String,
    error: Option<String>,
}

pub fn categories(ui: &mut Ui, doc: &mut Doc, st: &mut ListsState) -> Option<Action> {
    let editable = doc.editable;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = pal(ui);
        let sym = doc.default_sym();
        header(ui, crate::i18n::t("Categories"), &crate::trf!("{} categories", book.categories().iter().filter(|c| c.level > 0).count()));

        // All-time totals, rolled up the tree.
        let mut own: HashMap<CategoryId, (Amount, usize)> = HashMap::new();
        for t in book.transactions() {
            for (c, a) in category_lines(t) {
                if let Some(c) = c {
                    let e = own.entry(c).or_default();
                    e.0 += a;
                    e.1 += 1;
                }
            }
        }
        let mut rolled: HashMap<CategoryId, (Amount, usize)> = own.clone();
        for (&c, &(a, n)) in &own {
            let mut cur = book.category(c).and_then(|x| x.parent);
            let mut guard = 0;
            while let Some(pid) = cur {
                let e = rolled.entry(pid).or_default();
                e.0 += a;
                e.1 += n;
                cur = book.category(pid).and_then(|x| x.parent);
                guard += 1;
                if guard > 16 {
                    break;
                }
            }
        }

        ui.add(egui::TextEdit::singleline(&mut st.cat_filter).hint_text(crate::i18n::t("🔍  Filter categories")).desired_width(280.0))
            .accessible_name(crate::i18n::t("Filter categories"));
        ui.add_space(8.0);
        let needle = forms::fold(st.cat_filter.trim());

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for kind in [CategoryKind::Expense, CategoryKind::Income] {
                card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if kind == CategoryKind::Expense { crate::i18n::t("Expenses") } else { crate::i18n::t("Income") })
                                .size(16.0)
                                .strong(),
                        );
                        if editable && let Some(root) = book.category_root(kind) {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(crate::i18n::t("+ New category")).clicked() {
                                    st.cat_dialog = Some(CatDialog { mode: CatMode::Add { parent: root }, name: String::new(), error: None });
                                }
                            });
                        }
                    });
                    ui.add_space(4.0);
                    let ncols = if editable { 4 } else { 3 };
                    egui::Grid::new(("cats", kind == CategoryKind::Expense)).num_columns(ncols).striped(true).spacing([24.0, 5.0]).show(ui, |ui| {
                        for h in [crate::i18n::t("Category"), crate::i18n::t("Lines"), crate::i18n::t("Total (all dates)")] {
                            ui.label(weak(ui, h).size(12.0).strong());
                        }
                        if editable {
                            ui.label("");
                        }
                        ui.end_row();
                        for (c, depth) in book.category_tree(Some(kind)) {
                            if !needle.is_empty() && !forms::fold(&book.category_path(c.id)).contains(&needle) {
                                continue;
                            }
                            let (amt, n) = rolled.get(&c.id).copied().unwrap_or_default();
                            ui.horizontal(|ui| {
                                ui.add_space(depth as f32 * 18.0);
                                let mut text = RichText::new(&c.name);
                                if depth == 0 {
                                    text = text.strong();
                                }
                                if c.hidden {
                                    text = text.color(p.weak);
                                }
                                ui.label(text);
                                if c.hidden {
                                    ui.label(weak(ui, crate::i18n::t("(hidden)")).size(11.0));
                                }
                            });
                            ui.label(weak(ui, if n > 0 { n.to_string() } else { String::new() }));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if n > 0 {
                                    ui.label(money_rich(p, fmt, amt, sym));
                                }
                            });
                            if editable {
                                ui.horizontal(|ui| {
                                    if ui.small_button("+").on_hover_text(crate::i18n::t("Add a subcategory")).clicked() {
                                        st.cat_dialog = Some(CatDialog { mode: CatMode::Add { parent: c.id }, name: String::new(), error: None });
                                    }
                                    if ui.small_button("✏").on_hover_text(crate::i18n::t("Rename")).clicked() {
                                        st.cat_dialog = Some(CatDialog { mode: CatMode::Rename(c.id), name: c.name.clone(), error: None });
                                    }
                                    ui.menu_button("⋯", |ui| {
                                        if ui.button(crate::i18n::t("Move under…")).clicked() {
                                            st.cat_dialog =
                                                Some(CatDialog { mode: CatMode::Move { id: c.id, parent: None }, name: String::new(), error: None });
                                        }
                                        if ui
                                            .button(if c.hidden { crate::i18n::t("Show in lists") } else { crate::i18n::t("Hide from lists") })
                                            .clicked()
                                        {
                                            st.cat_dialog = None;
                                            ui.close();
                                            let (id, hidden) = (c.id, !c.hidden);
                                            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("cat_hide"), (id, hidden)));
                                        }
                                        if ui.button(RichText::new(crate::i18n::t("Delete…")).color(p.negative)).clicked() {
                                            st.cat_dialog = Some(CatDialog {
                                                mode: CatMode::Delete { id: c.id, replacement: None },
                                                name: String::new(),
                                                error: None,
                                            });
                                        }
                                    });
                                });
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(12.0);
            }
        });
    }
    // Hide/show toggles are queued through temp memory (they close a menu).
    if let Some((id, hidden)) = ui.ctx().data_mut(|d| d.remove_temp::<(CategoryId, bool)>(egui::Id::unique("cat_hide"))) {
        let _ = doc.apply(if hidden { crate::i18n::t("hide category") } else { crate::i18n::t("show category") }, |b| {
            b.set_category_hidden(id, hidden).map(|_| Outcome::Done)
        });
    }
    cat_dialog(ui.ctx(), doc, st);
    None
}

fn cat_dialog(ctx: &egui::Context, doc: &mut Doc, st: &mut ListsState) {
    let Some(d) = &mut st.cat_dialog else { return };
    let mut ok = false;
    let mut cancel = false;
    {
        let book = &doc.book;
        let title = match &d.mode {
            CatMode::Add { .. } => crate::i18n::t("New category"),
            CatMode::Rename(_) => crate::i18n::t("Rename category"),
            CatMode::Move { .. } => crate::i18n::t("Move category"),
            CatMode::Delete { .. } => crate::i18n::t("Delete category"),
        };
        let res = forms::dialog(ctx, "cat_dialog", title, 420.0, |ui| {
            match &mut d.mode {
                CatMode::Add { parent } => {
                    let under = book.category(*parent).map_or(String::new(), |c| if c.level == 0 { String::new() } else { book.category_path(c.id) });
                    if !under.is_empty() {
                        ui.label(weak(ui, crate::trf!("Subcategory of “{under}”")));
                    }
                    forms::caption(ui, crate::i18n::t("Name"));
                    let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY)).accessible_name(crate::i18n::t("Name"));
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    ok |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                }
                CatMode::Rename(_) => {
                    forms::caption(ui, crate::i18n::t("Name"));
                    let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY)).accessible_name(crate::i18n::t("Name"));
                    ok |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                }
                CatMode::Move { id, parent } => {
                    let kind = book.category(*id).map(|c| c.kind);
                    ui.label(weak(ui, crate::trf!("Move “{}” and its subcategories.", book.category_path(*id))));
                    ui.add_space(6.0);
                    let subtree = book.category_subtree(*id);
                    let mut choices = Vec::new();
                    if let Some(k) = kind
                        && let Some(root) = book.category_root(k)
                    {
                        choices.push(forms::Choice::new(root, crate::i18n::t("(top level)")));
                    }
                    choices.extend(forms::category_choices(book, None).into_iter().filter(|c| !subtree.contains(&c.value)));
                    let text = parent.map_or(crate::i18n::t("choose…").to_string(), |p| {
                        book.category(p)
                            .map_or("?".into(), |c| if c.level == 0 { crate::i18n::t("(top level)").into() } else { book.category_path(p) })
                    });
                    if let Some(pid) = forms::picker(ui, "cat_move", crate::i18n::t("New parent"), &text, &choices, 360.0) {
                        *parent = Some(pid);
                    }
                }
                CatMode::Delete { id, replacement } => {
                    let subtree = book.category_subtree(*id);
                    ui.label(crate::trf!(
                        "Delete “{}”{}?",
                        book.category_path(*id),
                        if subtree.len() > 1 { crate::i18n::t(" and its subcategories") } else { "" }
                    ));
                    ui.add_space(6.0);
                    ui.label(weak(ui, crate::i18n::t("Transactions, bills and budget lines that use it move to:")));
                    let mut choices = vec![forms::Choice::new(None, crate::i18n::t("(no category)"))];
                    choices.extend(forms::category_choices(book, None).into_iter().filter(|c| !subtree.contains(&c.value)).map(|c| forms::Choice {
                        value: Some(c.value),
                        label: c.label,
                        search: c.search,
                        depth: c.depth,
                        heading: c.heading,
                    }));
                    let text = replacement.map_or(crate::i18n::t("(no category)").to_string(), |r| book.category_path(r));
                    if let Some(r) = forms::picker(ui, "cat_repl", crate::i18n::t("Replacement category"), &text, &choices, 360.0) {
                        *replacement = r;
                    }
                }
            }
            forms::error_line(ui, &d.error);
            let verb = match d.mode {
                CatMode::Add { .. } => crate::i18n::t("Add"),
                CatMode::Rename(_) => crate::i18n::t("Rename"),
                CatMode::Move { .. } => crate::i18n::t("Move"),
                CatMode::Delete { .. } => crate::i18n::t("Delete"),
            };
            let (o, c) = forms::dialog_buttons(ui, verb);
            ok |= o;
            cancel = c;
        });
        cancel |= res.dismissed;
    }
    if cancel {
        st.cat_dialog = None;
        return;
    }
    if !ok {
        return;
    }
    let name = d.name.clone();
    let result = match d.mode {
        CatMode::Add { parent } => doc.apply(crate::i18n::t("new category"), |b| b.add_category(parent, &name).map(Outcome::Id)),
        CatMode::Rename(id) => doc.apply(crate::i18n::t("rename category"), |b| b.rename_category(id, &name).map(|_| Outcome::Done)),
        CatMode::Move { id, parent: Some(p) } => doc.apply(crate::i18n::t("move category"), |b| b.move_category(id, p).map(|_| Outcome::Done)),
        CatMode::Move { parent: None, .. } => Err(crate::i18n::t("Choose where to move it.").to_string()),
        CatMode::Delete { id, replacement } => {
            doc.apply(crate::i18n::t("delete category"), |b| b.delete_category(id, replacement).map(|_| Outcome::Done))
        }
    };
    match result {
        Ok(_) => st.cat_dialog = None,
        Err(e) => d.error = Some(e),
    }
}

pub fn payees(ui: &mut Ui, doc: &mut Doc, st: &mut ListsState) -> Option<Action> {
    let editable = doc.editable;
    {
        let book = &doc.book;
        let fmt = &doc.fmt;
        let p = pal(ui);
        let sym = doc.default_sym();
        header(ui, crate::i18n::t("Payees"), &crate::trf!("{} payees", book.payees().len()));

        let mut stats: HashMap<PayeeId, (Amount, usize, NaiveDate)> = HashMap::new();
        for t in book.transactions() {
            if let Some(pid) = t.payee {
                let e = stats.entry(pid).or_insert((Amount::ZERO, 0, t.date));
                e.0 += t.amount;
                e.1 += 1;
                e.2 = e.2.max(t.date);
            }
        }
        ui.add(egui::TextEdit::singleline(&mut st.payee_filter).hint_text(crate::i18n::t("🔍  Filter payees")).desired_width(280.0))
            .accessible_name(crate::i18n::t("Filter payees"));
        ui.add_space(8.0);
        let needle = forms::fold(st.payee_filter.trim());
        let mut rows: Vec<_> = book
            .payees()
            .iter()
            .filter(|py| needle.is_empty() || forms::fold(&py.name).contains(&needle))
            .map(|py| (py, stats.get(&py.id).copied()))
            .collect();
        rows.sort_by(|a, b| b.1.map_or(0, |s| s.1).cmp(&a.1.map_or(0, |s| s.1)).then(a.0.name.cmp(&b.0.name)));

        card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                let ncols = if editable { 5 } else { 4 };
                egui::Grid::new("payees").num_columns(ncols).striped(true).spacing([28.0, 6.0]).show(ui, |ui| {
                    for h in [crate::i18n::t("Payee"), crate::i18n::t("Transactions"), crate::i18n::t("Last used"), crate::i18n::t("Net total")] {
                        ui.label(weak(ui, h).size(12.0).strong());
                    }
                    if editable {
                        ui.label("");
                    }
                    ui.end_row();
                    for (py, s) in rows {
                        ui.label(RichText::new(&py.name).strong());
                        match s {
                            Some((amt, n, last)) => {
                                ui.label(weak(ui, n.to_string()));
                                ui.label(weak(ui, fmt.date(last)));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(money_rich(p, fmt, amt, sym)));
                            }
                            None => {
                                ui.label(weak(ui, "0"));
                                ui.label("");
                                ui.label("");
                            }
                        }
                        if editable {
                            ui.horizontal(|ui| {
                                if ui.small_button("✏").on_hover_text(crate::i18n::t("Rename")).clicked() {
                                    st.payee_dialog = Some(PayeeDialog { id: py.id, mode: PayeeMode::Rename, name: py.name.clone(), error: None });
                                }
                                if ui.small_button("⇢").on_hover_text(crate::i18n::t("Merge into another payee")).clicked() {
                                    st.payee_dialog =
                                        Some(PayeeDialog { id: py.id, mode: PayeeMode::Merge(None), name: py.name.clone(), error: None });
                                }
                                if ui.small_button("🗑").on_hover_text(crate::i18n::t("Delete")).clicked() {
                                    st.payee_dialog = Some(PayeeDialog { id: py.id, mode: PayeeMode::Delete, name: py.name.clone(), error: None });
                                }
                            });
                        }
                        ui.end_row();
                    }
                });
            });
        });
    }
    payee_dialog(ui.ctx(), doc, st);
    None
}

fn payee_dialog(ctx: &egui::Context, doc: &mut Doc, st: &mut ListsState) {
    let Some(d) = &mut st.payee_dialog else { return };
    let mut ok = false;
    let mut cancel = false;
    {
        let book = &doc.book;
        let old = book.payee_name(Some(d.id)).to_string();
        let title = match d.mode {
            PayeeMode::Rename => crate::i18n::t("Rename payee"),
            PayeeMode::Merge(_) => crate::i18n::t("Merge payees"),
            PayeeMode::Delete => crate::i18n::t("Delete payee"),
        };
        let res = forms::dialog(ctx, "payee_dialog", title, 420.0, |ui| {
            match &mut d.mode {
                PayeeMode::Rename => {
                    forms::caption(ui, crate::i18n::t("Name"));
                    let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY)).accessible_name(crate::i18n::t("Name"));
                    ok |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                }
                PayeeMode::Merge(into) => {
                    ui.label(crate::trf!("Every transaction of “{old}” will use the payee you choose; “{old}” is then removed."));
                    ui.add_space(6.0);
                    let choices: Vec<_> = book.payees().iter().filter(|p| p.id != d.id).map(|p| forms::Choice::new(p.id, p.name.clone())).collect();
                    let text = into.map_or(crate::i18n::t("choose…").to_string(), |i| book.payee_name(Some(i)).to_string());
                    if let Some(i) = forms::picker(ui, "payee_merge", crate::i18n::t("Merge into"), &text, &choices, 360.0) {
                        *into = Some(i);
                    }
                }
                PayeeMode::Delete => {
                    ui.label(crate::trf!("Delete “{old}”? Its transactions keep their amounts but lose the payee."));
                }
            }
            forms::error_line(ui, &d.error);
            let verb = match d.mode {
                PayeeMode::Rename => crate::i18n::t("Rename"),
                PayeeMode::Merge(_) => crate::i18n::t("Merge"),
                PayeeMode::Delete => crate::i18n::t("Delete"),
            };
            let (o, c) = forms::dialog_buttons(ui, verb);
            ok |= o;
            cancel = c;
        });
        cancel |= res.dismissed;
    }
    if cancel {
        st.payee_dialog = None;
        return;
    }
    if !ok {
        return;
    }
    let (id, name) = (d.id, d.name.clone());
    let result = match d.mode {
        PayeeMode::Rename => doc.apply(crate::i18n::t("rename payee"), |b| b.rename_payee(id, &name).map(|_| Outcome::Done)),
        PayeeMode::Merge(Some(into)) => doc.apply(crate::i18n::t("merge payees"), |b| b.merge_payees(id, into).map(|_| Outcome::Done)),
        PayeeMode::Merge(None) => Err(crate::i18n::t("Choose the payee to merge into.").to_string()),
        PayeeMode::Delete => doc.apply(crate::i18n::t("delete payee"), |b| b.delete_payee(id).map(|_| Outcome::Done)),
    };
    match result {
        Ok(_) => st.payee_dialog = None,
        Err(e) => d.error = Some(e),
    }
}
