//! MoneyRebuilt files: encryption, and backups following a password change.

use std::path::{Path, PathBuf};

use mny_model::store::{self, Sealer, StoreError};
use mny_model::{AccountInput, AccountKind, Book, CategoryKind};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mrb-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn book() -> Book {
    let mut b = Book::new_empty(0x040C);
    b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    b
}

fn opens(path: &Path, password: Option<&str>) -> Result<String, StoreError> {
    store::load(path, password).map(|b| b.accounts()[0].name.clone())
}

#[test]
fn sealed_round_trip() {
    let dir = temp_dir("sealed");
    let path = dir.join("Finances.mrb");
    let s = Sealer::new("secret").unwrap();
    store::save_sealed(&book(), &path, Some(&s)).unwrap();
    assert!(store::is_encrypted(&path).unwrap());
    assert!(matches!(opens(&path, None), Err(StoreError::PasswordRequired)));
    assert!(matches!(opens(&path, Some("wrong")), Err(StoreError::BadPassword)));
    assert_eq!(opens(&path, Some("secret")).unwrap(), "Compte courant");
    // A copy of the key seals files the same password opens.
    store::save_sealed(&book(), &path, Some(&s.clone())).unwrap();
    assert_eq!(opens(&path, Some("secret")).unwrap(), "Compte courant");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn backups_follow_the_password() {
    let dir = temp_dir("reseal");
    let path = dir.join("Finances.mrb");
    let b = book();
    store::save(&b, &path, None).unwrap();
    // No backups yet: nothing to do.
    assert_eq!(store::reseal_backups(&path, None, None).unwrap(), 0);

    let backups = store::backup_dir(&path);
    std::fs::create_dir_all(&backups).unwrap();
    let plain = [backups.join("Finances 1.mrb"), backups.join("Finances 2.mrb")];
    for p in &plain {
        std::fs::write(p, store::to_bytes(&b, None).unwrap()).unwrap();
    }
    // Sealed with a password that is no longer known: left alone.
    let other = backups.join("Finances 0.mrb");
    let other_bytes = store::to_bytes(&b, Some("older")).unwrap();
    std::fs::write(&other, &other_bytes).unwrap();
    let note = backups.join("note.txt");
    std::fs::write(&note, b"{}").unwrap();

    // Setting a password: the plain backups get encrypted.
    let first = Sealer::new("secret").unwrap();
    assert_eq!(store::reseal_backups(&path, None, Some(&first)).unwrap(), 2);
    for p in &plain {
        assert!(store::is_encrypted(p).unwrap());
    }
    assert!(matches!(opens(&plain[0], None), Err(StoreError::PasswordRequired)));
    assert_eq!(opens(&plain[1], Some("secret")).unwrap(), "Compte courant");

    // Changing it: the old password no longer opens them.
    let second = Sealer::new("changed").unwrap();
    assert_eq!(store::reseal_backups(&path, Some(&first), Some(&second)).unwrap(), 2);
    assert!(matches!(opens(&plain[0], Some("secret")), Err(StoreError::BadPassword)));
    assert_eq!(opens(&plain[1], Some("changed")).unwrap(), "Compte courant");

    // Removing it: they open without one.
    assert_eq!(store::reseal_backups(&path, Some(&second), None).unwrap(), 2);
    assert_eq!(opens(&plain[0], None).unwrap(), "Compte courant");

    assert_eq!(std::fs::read(&other).unwrap(), other_bytes);
    assert_eq!(std::fs::read(&note).unwrap(), b"{}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_damaged_category_tree_is_repaired_when_the_file_opens() {
    let mut b = Book::new_empty(0x040C);
    let expense = b.category_root(CategoryKind::Expense).unwrap();
    let income = b.category_root(CategoryKind::Income).unwrap();
    let a = b.add_category(expense, "Boucle A").unwrap();
    let c = b.add_category(a, "Boucle B").unwrap();
    let below = b.add_category(c, "Sous B").unwrap();
    let orphan = b.add_category(income, "Orpheline").unwrap();
    let orphan_child = b.add_category(orphan, "Enfant").unwrap();
    // Damage the tree: A and B are each other's parent, and the orphan's
    // parent does not exist.
    for cat in &mut b.categories {
        if cat.id == a {
            cat.parent = Some(c);
        } else if cat.id == orphan {
            cat.parent = Some(9_999);
        }
    }

    let opened = store::from_bytes(&store::to_bytes(&b, None).unwrap(), None).unwrap();

    // The cycle is broken: every category in it reaches the expense root.
    for id in [a, c, below] {
        assert_eq!(opened.category_ancestors(id).last(), Some(&expense), "category {id}");
        assert_eq!(opened.category(id).unwrap().kind, CategoryKind::Expense);
    }
    assert_eq!(opened.category_ancestors(below).len(), 3);
    // The orphan hangs under the root of its kind, with its child.
    assert_eq!(opened.category(orphan).unwrap().parent, Some(income));
    assert_eq!(opened.category_ancestors(orphan_child), vec![orphan, income]);
    assert_eq!(opened.category_path(orphan_child), "Orpheline : Enfant");
    assert_eq!(opened.top_category(orphan_child), Some(orphan));
}
