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
    // Damage the tree in the file: A and B are each other's parent, and the
    // orphan's parent does not exist.
    let mut file: serde_json::Value = serde_json::from_slice(&store::to_bytes(&b, None).unwrap()).unwrap();
    for cat in file["book"]["categories"].as_array_mut().unwrap() {
        if cat["id"] == a {
            cat["parent"] = c.into();
        } else if cat["id"] == orphan {
            cat["parent"] = 9_999.into();
        }
    }

    let opened = store::from_bytes(&serde_json::to_vec(&file).unwrap(), None).unwrap();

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

/// Rewrites a file in the shape native files had before ADR-0001: Money's
/// raw bits in `flags` (accounts, transactions) and `status` (Scheduled
/// transactions) instead of the facts the model now keeps.
fn old_shape(book: &Book) -> Vec<u8> {
    use serde_json::{Value, json};
    let mut file: Value = serde_json::from_slice(&store::to_bytes(book, None).unwrap()).unwrap();
    let book = &mut file["book"];
    let txn_flags = |t: &mut Value| {
        let o = t.as_object_mut().unwrap();
        let mirror = o.remove("mirror").unwrap().as_bool().unwrap();
        let mut flags = 0u32;
        if !o["transfer"].is_null() {
            flags |= 0x02 | if mirror { 0x04 } else { 0 };
        }
        if !o["trade"].is_null() {
            flags |= 0x10;
        }
        if !o["splits"].as_array().unwrap().is_empty() {
            flags |= 0x20;
        }
        o.insert("flags".into(), json!(flags));
    };
    book["transactions"].as_array_mut().unwrap().iter_mut().for_each(txn_flags);
    for s in book["scheduled"].as_array_mut().unwrap() {
        txn_flags(&mut s["template"]);
        s.as_object_mut().unwrap().insert("status".into(), json!(3));
    }
    for a in book["accounts"].as_array_mut().unwrap() {
        let o = a.as_object_mut().unwrap();
        let watch = o.remove("watch_list").unwrap().as_bool().unwrap();
        o.insert("flags".into(), json!(if watch { 0x200 | 0x01 } else { 0x01 }));
    }
    serde_json::to_vec(&file).unwrap()
}

#[test]
fn a_native_file_in_the_old_shape_opens_with_its_transfers_investments_and_watch_lists() {
    use mny_model::{Amount, Frequency, InvestAction, Leg, ScheduleEnd, ScheduleInput, Target, TradeInput, TxnInput};
    let day = mny_model::NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
    let mut b = book();
    let chk = b.accounts()[0].id;
    let sav = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    let pea = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let watch = b.add_account(&AccountInput::new("À suivre", AccountKind::Investment)).unwrap();
    b.set_watch_list(watch, true).unwrap();
    let mut t = TxnInput::new(chk, day, Amount::from_units(-200));
    t.target = Target::Transfer(sav);
    let transfer = b.add_transaction(&t).unwrap();
    let sec = b.add_security("Air Liquide", "AI").unwrap();
    let trade = b
        .add_trade(&TradeInput {
            account: pea,
            date: day,
            security: sec,
            action: InvestAction::AddShares,
            quantity: 5.0,
            price: 150.0,
            commission: Amount::ZERO,
            amount: None,
            category: None,
            memo: String::new(),
        })
        .unwrap();
    let series = b
        .add_scheduled(&ScheduleInput { txn: t.clone(), frequency: Frequency::MONTHLY, start: day, end: ScheduleEnd::Never, auto_enter: None })
        .unwrap();

    let opened = store::from_bytes(&old_shape(&b), None).unwrap();

    let entered = opened.txn(transfer).unwrap();
    assert_eq!((entered.account, entered.leg()), (chk, Some(Leg::Entered)));
    let mirror = opened.txn(entered.other_leg.unwrap()).unwrap();
    assert_eq!((mirror.account, mirror.leg()), (sav, Some(Leg::Mirror)));
    assert!(opened.txn(trade).unwrap().is_investment());
    assert!(!entered.is_investment());
    assert!(opened.account(watch).unwrap().is_watch_list());
    assert!(!opened.account(pea).unwrap().is_watch_list());
    let template = &opened.scheduled().iter().find(|s| s.id == series).unwrap().template;
    assert_eq!(template.leg(), Some(Leg::Entered));
    // Nothing else changed: the book is the one that was saved.
    assert_eq!(opened.transactions(), b.transactions());
    assert_eq!(opened.accounts(), b.accounts());
    assert_eq!(opened.scheduled(), b.scheduled());
}

/// Rewrites a file in the shape native files had before the Leg links were
/// named: one `peer` field on transactions, for both the other Leg of a
/// Transfer and the split a split line's Mirror leg belongs to, and `peer`
/// on split lines for their Mirror leg.
fn peer_shape(book: &Book) -> Vec<u8> {
    use serde_json::Value;
    fn rename(o: &mut serde_json::Map<String, Value>, from: &str) {
        if let Some(v) = o.remove(from)
            && !v.is_null()
        {
            o.insert("peer".into(), v);
        }
    }
    let mut file: Value = serde_json::from_slice(&store::to_bytes(book, None).unwrap()).unwrap();
    for t in file["book"]["transactions"].as_array_mut().unwrap() {
        let o = t.as_object_mut().unwrap();
        rename(o, "other_leg");
        rename(o, "split_parent");
        for s in o["splits"].as_array_mut().unwrap() {
            rename(s.as_object_mut().unwrap(), "other_leg");
        }
    }
    serde_json::to_vec(&file).unwrap()
}

#[test]
fn a_native_file_with_peer_links_opens_with_its_legs() {
    use mny_model::{Amount, LineInput, Target, TxnInput};
    let day = mny_model::NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
    let mut b = book();
    let chk = b.accounts()[0].id;
    let sav = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    let mut t = TxnInput::new(chk, day, Amount::from_units(-200));
    t.target = Target::Transfer(sav);
    let transfer = b.add_transaction(&t).unwrap();
    let fees = b.categories().iter().find(|c| c.parent.is_some()).unwrap().id;
    let mut s = TxnInput::new(chk, day, Amount::ZERO);
    s.lines = vec![
        LineInput { target: Target::Transfer(sav), amount: Amount::from_units(-300), memo: String::new() },
        LineInput { target: Target::Category(fees), amount: Amount::from_units(-20), memo: String::new() },
    ];
    let split = b.add_transaction(&s).unwrap();

    let opened = store::from_bytes(&peer_shape(&b), None).unwrap();

    let mirror = opened.txn(transfer).unwrap().other_leg.unwrap();
    assert_eq!(opened.txn(mirror).unwrap().other_leg, Some(transfer));
    assert_eq!(opened.txn(mirror).unwrap().split_parent, None);
    let line_mirror = opened.txn(split).unwrap().splits[0].other_leg.unwrap();
    assert_eq!(opened.txn(line_mirror).unwrap().split_parent, Some(split));
    assert_eq!(opened.txn(line_mirror).unwrap().other_leg, None);
    assert_eq!(opened.transactions(), b.transactions());
}

/// A native file saved before Book's fields went private (#26), with every
/// kind of entity: accounts (one a watch list, one in dollars), a rate,
/// transactions (a Transfer, a split), a security with prices and a trade,
/// a Scheduled transaction and a budget.
const BEFORE_PRIVATE_FIELDS: &[u8] = include_bytes!("fixtures/before-private-fields.json");

#[test]
fn a_native_file_saved_before_the_fields_went_private_opens_and_saves_identically() {
    use serde_json::Value;
    let opened = store::from_bytes(BEFORE_PRIVATE_FIELDS, None).unwrap();

    // Every lookup by id finds its entity.
    for t in opened.transactions() {
        assert_eq!(opened.txn(t.id), Some(t));
    }
    for a in opened.accounts() {
        assert_eq!(opened.account(a.id), Some(a));
    }
    assert_eq!(opened.rates().len(), 1);
    assert!(opened.accounts().iter().any(|a| a.is_watch_list()));

    let book = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap()["book"].take();
    assert_eq!(book(&store::to_bytes(&opened, None).unwrap()), book(BEFORE_PRIVATE_FIELDS));
}
