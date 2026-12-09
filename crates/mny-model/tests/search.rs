//! Finding transactions across accounts and changing many at once.

use mny_model::search::{Bulk, Kind, Query, find};
use mny_model::{AccountInput, AccountKind, Amount, Book, CategoryKind, LineInput, NaiveDate, Status, Target, TxnId, TxnInput};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn cents(c: i64) -> Amount {
    Amount(c * Amount::SCALE / 100)
}

struct Fx {
    b: Book,
    chk: i32,
    sav: i32,
    food: i32,
    grocery: i32,
    home: i32,
    pay: i32,
    /// Groceries, bakery, split, transfer, salary, interest.
    t: [TxnId; 6],
}

fn fixture() -> Fx {
    let mut b = Book::new_empty(0x040C);
    let mut a = AccountInput::new("Compte courant", AccountKind::Bank);
    a.opening_balance = Amount::from_units(1000);
    let chk = b.add_account(&a).unwrap();
    let sav = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    let exp = b.category_root(CategoryKind::Expense).unwrap();
    let inc = b.category_root(CategoryKind::Income).unwrap();
    let food = b.add_category(exp, "Nourriture").unwrap();
    let grocery = b.add_category(food, "Épicerie").unwrap();
    let home = b.add_category(exp, "Maison").unwrap();
    let pay = b.add_category(inc, "Paie").unwrap();
    let interest = b.add_category(inc, "Intérêts reçus").unwrap();
    let mut add = |acct: i32, date: NaiveDate, amount: Amount, payee: &str, target: Target, memo: &str| -> TxnId {
        let mut t = TxnInput::new(acct, date, amount);
        t.payee = payee.into();
        t.target = target;
        t.memo = memo.into();
        b.add_transaction(&t).unwrap()
    };
    let t0 = add(chk, d(2026, 1, 5), cents(-4520), "Carrefour", Target::Category(grocery), "courses");
    let t1 = add(chk, d(2026, 1, 12), cents(-1250), "Boulangerie", Target::Category(food), "pain");
    let t3 = add(chk, d(2026, 2, 10), Amount::from_units(-300), "Épargne", Target::Transfer(sav), "");
    let t4 = add(chk, d(2026, 2, 25), Amount::from_units(1500), "Salaire", Target::Category(pay), "");
    let t5 = add(sav, d(2026, 3, 1), Amount::from_units(20), "Banque", Target::Category(interest), "");
    let mut split = TxnInput::new(chk, d(2026, 2, 3), Amount::ZERO);
    split.payee = "Carrefour Market".into();
    split.lines = vec![
        LineInput { target: Target::Category(grocery), amount: Amount::from_units(-40), memo: "frais".into() },
        LineInput { target: Target::Category(home), amount: Amount::from_units(-20), memo: "ampoules".into() },
    ];
    let t2 = b.add_transaction(&split).unwrap();
    b.set_status(t4, Status::Cleared).unwrap();
    Fx { b, chk, sav, food, grocery, home, pay, t: [t0, t1, t2, t3, t4, t5] }
}

fn q() -> Query {
    Query::default()
}

/// The fixture's indexes of the hits, sorted (transfer legs map to 3).
fn hits(fx: &Fx, query: &Query) -> Vec<usize> {
    let mut v: Vec<usize> = find(&fx.b, query)
        .into_iter()
        .map(|id| {
            let root = fx.b.editable_root(id).unwrap();
            let root = if fx.b.txn(root).unwrap().peer == Some(fx.t[3]) { fx.t[3] } else { root };
            fx.t.iter().position(|t| *t == root).unwrap_or_else(|| panic!("unexpected hit {id}"))
        })
        .collect();
    v.sort();
    v
}

#[test]
fn finds_by_text_amount_category_and_filters() {
    let fx = fixture();
    let text = |s: &str| Query { text: s.into(), ..q() };
    assert_eq!(hits(&fx, &text("carrefour")), vec![0, 2]);
    assert_eq!(hits(&fx, &text("CARREFOUR courses")), vec![0]);
    // Accents ignored either way; split line memos and categories count.
    assert_eq!(hits(&fx, &text("epicerie")), vec![0, 2]);
    assert_eq!(hits(&fx, &text("ampoules")), vec![2]);
    // A number matches an amount's size, transaction or split line.
    assert_eq!(hits(&fx, &text("45,20")), vec![0]);
    assert_eq!(hits(&fx, &text("40")), vec![2]);
    // A category includes its subcategories and split lines.
    assert_eq!(hits(&fx, &Query { category: Some(fx.food), ..q() }), vec![0, 1, 2]);
    assert_eq!(hits(&fx, &Query { category: Some(fx.home), ..q() }), vec![2]);
    // Both legs of the transfer are entries.
    assert_eq!(find(&fx.b, &Query { kind: Kind::Transfers, ..q() }).len(), 2);
    assert_eq!(hits(&fx, &Query { account: Some(fx.sav), ..q() }), vec![3, 5]);
    assert_eq!(hits(&fx, &Query { kind: Kind::Payments, ..q() }), vec![0, 1, 2]);
    assert_eq!(hits(&fx, &Query { kind: Kind::Deposits, ..q() }), vec![4, 5]);
    assert_eq!(hits(&fx, &Query { status: Some(Status::Cleared), ..q() }), vec![4]);
    assert_eq!(hits(&fx, &Query { min: Some(Amount::from_units(50)), max: Some(Amount::from_units(-400)), ..q() }), vec![2, 3, 3]);
    assert_eq!(hits(&fx, &Query { from: Some(d(2026, 2, 1)), to: Some(d(2026, 2, 28)), account: Some(fx.chk), ..q() }), vec![2, 3, 4]);
    assert!(find(&fx.b, &text("introuvable")).is_empty());
    let _ = fx.pay;
}

#[test]
fn replaces_categories_payees_statuses_and_deletes() {
    let mut fx = fixture();
    let total = |b: &Book| b.accounts.iter().map(|a| b.balance(a.id)).sum::<Amount>();
    let before = total(&fx.b);
    let exp = fx.b.category_root(CategoryKind::Expense).unwrap();
    let market = fx.b.add_category(exp, "Supermarché").unwrap();

    // Groceries → supermarket: the plain entry and the split's line only.
    let found = find(&fx.b, &Query { category: Some(fx.grocery), ..q() });
    let r = fx.b.bulk_set_category(&found, Some(fx.grocery), market).unwrap();
    assert_eq!(r, Bulk { changed: 2, skipped: 0, reconciled: 0 });
    assert_eq!(fx.b.txn(fx.t[0]).unwrap().category, Some(market));
    let split = fx.b.txn(fx.t[2]).unwrap();
    assert_eq!(split.splits.iter().map(|s| s.category).collect::<Vec<_>>(), vec![Some(market), Some(fx.home)]);
    assert!(find(&fx.b, &Query { category: Some(fx.grocery), ..q() }).is_empty());

    // Without a category to replace: plain entries change, transfers and
    // splits are skipped.
    let all_chk = find(&fx.b, &Query { account: Some(fx.chk), ..q() });
    let r = fx.b.bulk_set_category(&all_chk, None, fx.home).unwrap();
    assert_eq!(r, Bulk { changed: 3, skipped: 2, reconciled: 0 });

    // One payee for both Carrefour entries.
    let carrefour = find(&fx.b, &Query { text: "carrefour".into(), ..q() });
    assert_eq!(fx.b.bulk_set_payee(&carrefour, "Carrefour").unwrap(), Bulk { changed: 1, skipped: 0, reconciled: 0 });
    let p = fx.b.payees.iter().find(|p| p.name == "Carrefour").unwrap().id;
    assert_eq!(find(&fx.b, &Query { payee: Some(p), ..q() }).len(), 2);

    // Statuses, leg by leg.
    let r = fx.b.bulk_set_status(&find(&fx.b, &Query { account: Some(fx.chk), ..q() }), Status::Cleared).unwrap();
    assert_eq!(r.changed, 4);
    assert_eq!(find(&fx.b, &Query { status: Some(Status::Cleared), ..q() }).len(), 5);

    // Money only moved between categories so far.
    assert_eq!(total(&fx.b), before);

    // Deleting a transfer from its savings leg removes both legs.
    let sav_leg = find(&fx.b, &Query { account: Some(fx.sav), kind: Kind::Transfers, ..q() });
    assert_eq!(fx.b.bulk_delete(&sav_leg).unwrap().changed, 1);
    assert!(find(&fx.b, &Query { kind: Kind::Transfers, ..q() }).is_empty());
    assert_eq!(fx.b.balance(fx.chk), Amount::from_units(1000) + cents(-4520 - 1250 - 6000) + Amount::from_units(1500));
}
