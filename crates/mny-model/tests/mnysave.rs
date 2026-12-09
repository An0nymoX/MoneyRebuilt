//! Writing edits back into a Money file (Money 2005's sample; skipped if absent).

use mny_model::mnysave::save_to_money;
use mny_model::{AccountInput, AccountKind, Amount, Book, Frequency, LineInput, NaiveDate, ScheduleEnd, ScheduleInput, Target, TxnInput};

const SAMPLE: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

fn sample() -> Option<mny_jet::Database> {
    if !std::path::Path::new(SAMPLE).exists() {
        eprintln!("sample.mny not found; skipping");
        return None;
    }
    Some(mny_jet::Database::open(SAMPLE, None).unwrap())
}

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

/// Money's handle counters, as (object type, next id).
fn counters(db: &mny_jet::Database) -> Vec<(i32, i32)> {
    let t = db.table("DHD").unwrap();
    let rows = t.rows(db).unwrap();
    let blob = rows[0].get("rgbNhdata").as_bytes().unwrap().to_vec();
    let ints: Vec<i32> = blob.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    ints.chunks_exact(2).map(|p| (p[0], p[1])).collect()
}

#[test]
fn saving_without_changes_keeps_every_table() {
    let Some(db) = sample() else { return };
    let book = Book::from_database(&db).unwrap();
    let back = save_to_money(&db, &book).unwrap();
    let back = mny_jet::Database::from_bytes(back.bytes().to_vec(), None).unwrap();
    let (c0, c1) = (counters(&db), counters(&back));
    for (a, b) in c0.iter().zip(&c1) {
        assert_eq!(a, b, "counter changed");
    }
    // Same rows in every table.
    for e in db.catalog() {
        let a: Vec<Vec<mny_jet::Value>> = db.table(&e.name).unwrap().rows(&db).unwrap().iter().map(|r| r.values().to_vec()).collect();
        let b: Vec<Vec<mny_jet::Value>> = back.table(&e.name).unwrap().rows(&back).unwrap().iter().map(|r| r.values().to_vec()).collect();
        assert_eq!(a, b, "{} changed", e.name);
    }
    assert_eq!(back.page_count(), db.page_count(), "nothing rewritten");
}

#[test]
fn edits_are_written_and_read_back() {
    let Some(db) = sample() else { return };
    let mut book = Book::from_database(&db).unwrap();
    let before = counters(&db);
    let chk = 2; // Compte courant
    let livret = 3;

    // A payment with a new payee and a new category.
    let food = book.categories().iter().find(|c| c.name == "Alimentation").unwrap().id;
    let bakery = book.add_category(food, "Boulangerie").unwrap();
    let mut p = TxnInput::new(chk, d(2004, 9, 3), Amount::from_units(-12));
    p.payee = "Boulangerie du Coin".into();
    p.target = Target::Category(bakery);
    p.memo = "pain et croissants".into();
    p.number = "6400".into();
    let pay_id = book.add_transaction(&p).unwrap();

    // A split.
    let mut s = TxnInput::new(chk, d(2004, 9, 4), Amount::ZERO);
    s.payee = "Hypermarché".into();
    s.lines = vec![
        LineInput { target: Target::Category(bakery), amount: Amount::from_units(-30), memo: "pain".into() },
        LineInput { target: Target::Category(food), amount: Amount::from_units(-45), memo: String::new() },
    ];
    book.add_transaction(&s).unwrap();

    // A transfer.
    let mut x = TxnInput::new(chk, d(2004, 9, 5), Amount::from_units(-250));
    x.target = Target::Transfer(livret);
    book.add_transaction(&x).unwrap();

    // Edit an existing transaction, delete another.
    let existing = book.transactions().iter().find(|t| t.account == chk && !t.is_split() && !t.is_transfer() && t.trade.is_none()).unwrap().id;
    let mut e = book.input_for(existing).unwrap();
    e.amount += Amount::from_units(-1);
    e.memo = "modifié dans MoneyRebuilt".into();
    book.update_transaction(existing, &e).unwrap();
    let gone = book
        .transactions()
        .iter()
        .rev()
        .find(|t| t.account == chk && t.date < d(2004, 9, 1) && !t.is_split() && !t.is_transfer() && t.id != existing)
        .unwrap()
        .id;
    book.delete_transaction(gone).unwrap();

    // A new account, a bill, a budget line, a price, a renamed payee.
    let mut acct = AccountInput::new("Livret Jeune", AccountKind::Bank);
    acct.opening_balance = Amount::from_units(150);
    let new_acct = book.add_account(&acct).unwrap();
    let mut rent = TxnInput::new(chk, d(2004, 10, 1), Amount::from_units(-500));
    rent.payee = "Agence".into();
    rent.target = Target::Category(food);
    book.add_scheduled(&ScheduleInput {
        txn: rent,
        frequency: Frequency::MONTHLY,
        start: d(2004, 10, 1),
        end: ScheduleEnd::AfterCount(12),
        auto_enter: None,
    })
    .unwrap();
    let budget = book.default_budget().unwrap().id;
    book.set_budget_item(budget, bakery, Amount::from_units(60), Frequency::MONTHLY).unwrap();
    let sec = book.securities()[0].id;
    book.set_price(sec, d(2004, 9, 30), 123.45).unwrap();
    let payee = book.payees()[0].id;
    book.rename_payee(payee, "Payee renommé").unwrap();

    // Save: the module reads its result back and compares it with the book.
    let back = save_to_money(&db, &book).unwrap();
    let back = mny_jet::Database::from_bytes(back.bytes().to_vec(), None).unwrap();
    assert!(back.verify().unwrap().is_empty());
    let reread = Book::from_database(&back).unwrap();
    assert_eq!(reread.transactions().len(), book.transactions().len());
    assert!(reread.accounts().iter().any(|a| a.name == "Livret Jeune" && a.opening_balance == Amount::from_units(150)));
    assert!(reread.payees().iter().any(|p| p.name == "Boulangerie du Coin"));
    for a in book.accounts() {
        let same = reread.accounts().iter().find(|r| r.name == a.name).unwrap();
        assert_eq!(reread.balance(same.id), book.balance(a.id), "balance of {}", a.name);
    }
    // New ids come after Money's counters, which advanced.
    let after = counters(&back);
    let next = |c: &[(i32, i32)], k: i32| c.iter().find(|p| p.0 == k).unwrap().1;
    assert!(next(&after, -4036) > next(&before, -4036), "transaction counter");
    assert!(next(&after, -4000) > next(&before, -4000), "account counter");
    let new_txn = reread.transactions().iter().find(|t| t.memo == "pain et croissants").unwrap();
    assert!(new_txn.id >= next(&before, -4036), "new transaction id {} after Money's counter", new_txn.id);
    assert_eq!(new_txn.number, "6400");
    let _ = (pay_id, new_acct);

    // Money's cached account balances (shown in its account list) follow the edits.
    assert!(mny_model::mnysave::balance_cache_mismatches(&back, &reread).unwrap().is_empty());
    assert!(mny_model::mnysave::balance_cache_mismatches(&back, &book).is_ok());
    // Independently: the sample's mask decodes every cache to the account's total.
    let x = back.table("XACCT").unwrap();
    let mut checked = 0;
    for r in x.rows(&back).unwrap() {
        let (Some(id), Some(raw)) = (r.get("hacct").as_i32(), r.get("amtBalance").as_money()) else { continue };
        let total: Amount = reread.transactions_for(id).map(|t| t.amount).sum();
        assert_eq!((raw as u64 ^ 0x95E3_0457_7941_C31A) as i64, total.0, "cache of account {id}");
        checked += 1;
    }
    assert!(checked >= 13, "the new account has its cache too ({checked})");

    // Saving again on top of the saved file works too.
    let mut again = reread.clone();
    let mut q = TxnInput::new(chk, d(2004, 9, 6), Amount::from_units(-3));
    q.payee = "Boulangerie du Coin".into();
    again.add_transaction(&q).unwrap();
    let back2 = save_to_money(&back, &again).unwrap();
    let back2 = mny_jet::Database::from_bytes(back2.bytes().to_vec(), None).unwrap();
    assert!(back2.verify().unwrap().is_empty());
    assert_eq!(Book::from_database(&back2).unwrap().transactions().len(), again.transactions().len());
}
