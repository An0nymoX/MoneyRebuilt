//! The category tree: ancestors, Category path, top category, subtree, roots,
//! display order, and finding a category by its Category path.

use mny_model::{Book, CategoryKind};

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
