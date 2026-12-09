//! The category tree: ancestors, Category path, top category, subtree, roots,
//! display order, and finding a category by its Category path.

use mny_model::{AccountInput, AccountKind, Amount, Book, CategoryKind, LineInput, NaiveDate, Rollup, Target, TxnInput, category_lines};

fn cat(b: &Book, path: &str) -> i32 {
    b.category_from_path(path).unwrap_or_else(|| panic!("category {path}"))
}

/// A French book with a third level under "Alimentation : Courses".
fn setup() -> (Book, i32) {
    let mut b = Book::new_empty(0x040C);
    let courses = cat(&b, "Alimentation : Courses");
    let bio = b.add_category(courses, "Bio").unwrap();
    (b, bio)
}

#[test]
fn category_path_names_every_ancestor_below_the_root() {
    let (b, bio) = setup();
    assert_eq!(b.category_path(bio), "Alimentation : Courses : Bio");
    let exp = b.category_root(CategoryKind::Expense).unwrap();
    assert_eq!(b.category_path(exp), "DÉPENSES", "a root is named as itself");
}

#[test]
fn ancestors_run_from_the_parent_up_to_the_root() {
    let (b, bio) = setup();
    let exp = b.category_root(CategoryKind::Expense).unwrap();
    let want = vec![cat(&b, "Alimentation : Courses"), cat(&b, "Alimentation"), exp];
    assert_eq!(b.category_ancestors(bio), want);
    assert!(b.category_ancestors(exp).is_empty());
}

#[test]
fn top_category_is_the_level_one_ancestor() {
    let (b, bio) = setup();
    let alim = cat(&b, "Alimentation");
    assert_eq!(b.top_category(bio), Some(alim));
    assert_eq!(b.top_category(alim), Some(alim));
    assert_eq!(b.top_category(b.category_root(CategoryKind::Expense).unwrap()), None);
}

#[test]
fn root_of_a_kind() {
    let b = Book::new_empty(0x040C);
    let inc = b.category_root(CategoryKind::Income).unwrap();
    let exp = b.category_root(CategoryKind::Expense).unwrap();
    assert_eq!(b.category(inc).unwrap().name, "REVENUS");
    assert_eq!(b.category(exp).unwrap().name, "DÉPENSES");
    assert_eq!(b.category(cat(&b, "Placements")).unwrap().parent, Some(inc));
}

#[test]
fn subtree_holds_the_category_and_all_its_descendants() {
    let (b, bio) = setup();
    let alim = cat(&b, "Alimentation");
    let mut got = b.category_subtree(alim);
    got.sort();
    let mut want = vec![alim, cat(&b, "Alimentation : Courses"), bio, cat(&b, "Alimentation : Restaurants"), cat(&b, "Alimentation : Cafés")];
    want.sort();
    assert_eq!(got, want);
    assert_eq!(b.category_subtree(bio), vec![bio]);
}

#[test]
fn tree_lists_children_after_their_parent_alphabetically_with_depth() {
    let (b, _) = setup();
    let names: Vec<(String, usize)> = b
        .category_tree(Some(CategoryKind::Expense))
        .into_iter()
        .map(|(c, d)| (c.name.clone(), d))
        .skip_while(|(n, _)| n != "Alimentation")
        .take(5)
        .collect();
    let want = [("Alimentation", 0), ("Cafés", 1), ("Courses", 1), ("Bio", 2), ("Restaurants", 1)];
    assert_eq!(names, want.map(|(n, d)| (n.to_string(), d)));
    assert!(b.category_tree(Some(CategoryKind::Expense)).iter().all(|(c, _)| c.kind == CategoryKind::Expense && c.level > 0));
}

#[test]
fn path_lookup_ignores_case_and_accents_and_takes_either_separator() {
    let (b, bio) = setup();
    let cafes = cat(&b, "Alimentation : Cafés");
    assert_eq!(b.category_from_path("alimentation:cafes"), Some(cafes));
    assert_eq!(b.category_from_path("  ALIMENTATION : CAFÉS "), Some(cafes));
    assert_eq!(b.category_from_path("Alimentation:courses : BIO"), Some(bio));
    assert_eq!(b.category_from_path("Santé : médecin"), b.category_from_path("SANTE:MEDECIN"));
    assert!(b.category_from_path("Sante : Medecin").is_some());
    assert_eq!(b.category_from_path("Alimentation : Inconnu"), None);
    assert_eq!(b.category_from_path(""), None);
}

#[test]
fn an_uncategorised_line_counts_as_income_when_positive_and_expense_when_negative() {
    let b = Book::new_empty(0x040C);
    assert_eq!(b.line_kind(None, Amount::from_units(20)), CategoryKind::Income);
    assert_eq!(b.line_kind(None, Amount::from_units(-20)), CategoryKind::Expense);
    // A categorised line counts on its category's side, whatever its sign.
    assert_eq!(b.line_kind(Some(cat(&b, "Alimentation")), Amount::from_units(5)), CategoryKind::Expense);
}

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn u(n: i64) -> Amount {
    Amount::from_units(n)
}

#[test]
fn a_transfer_counts_as_neither_income_nor_expense() {
    let mut b = Book::new_empty(0x040C);
    let chk = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    let sav = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    let mut t = TxnInput::new(chk, d(2026, 1, 5), u(-300));
    t.target = Target::Transfer(sav);
    let t = b.add_transaction(&t).unwrap();
    assert!(category_lines(b.txn(t).unwrap()).is_empty());

    let mut split = TxnInput::new(chk, d(2026, 1, 6), Amount::ZERO);
    split.lines = vec![
        LineInput { target: Target::Transfer(sav), amount: u(-50), memo: String::new() },
        LineInput { target: Target::None, amount: u(-10), memo: String::new() },
    ];
    let split = b.add_transaction(&split).unwrap();
    assert_eq!(category_lines(b.txn(split).unwrap()), vec![(None, u(-10))], "only the split's non-transfer line counts");
}

#[test]
fn category_totals_roll_each_line_up_to_every_ancestor_below_the_root() {
    let (mut b, bio) = setup();
    let chk = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    let courses = cat(&b, "Alimentation : Courses");
    let resto = cat(&b, "Alimentation : Restaurants");
    for (target, amount) in [(bio, -30), (courses, -20), (resto, -45), (courses, 5)] {
        let mut t = TxnInput::new(chk, d(2026, 1, 5), u(amount));
        t.target = Target::Category(target);
        b.add_transaction(&t).unwrap();
    }
    let totals = b.category_totals();
    assert_eq!(totals[&bio], Rollup { total: u(-30), count: 1 });
    assert_eq!(totals[&courses], Rollup { total: u(-45), count: 3 });
    assert_eq!(totals[&cat(&b, "Alimentation")], Rollup { total: u(-90), count: 4 });
    assert!(!totals.contains_key(&b.category_root(CategoryKind::Expense).unwrap()), "roots are not totalled");
}
