//! Category reports and their detail: the lines behind each total.

use chrono::Datelike;
use mny_model::report::{AccountFilter, Period, by_category, category_detail};
use mny_model::{AccountInput, AccountKind, Amount, Book, CategoryKind, LineInput, NaiveDate, Target, TxnInput};

const SAMPLE: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn u(n: i64) -> Amount {
    Amount::from_units(n)
}

#[test]
fn detail_lists_the_lines_of_a_total() {
    let mut b = Book::new_empty(0x040C);
    let chk = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    let sav = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    let exp = b.category_root(CategoryKind::Expense).unwrap();
    let food = b.add_category(exp, "Nourriture").unwrap();
    let grocery = b.add_category(food, "Épicerie").unwrap();
    let home = b.add_category(exp, "Maison").unwrap();
    let mut add = |date: NaiveDate, amount: Amount, payee: &str, target: Target, memo: &str| {
        let mut t = TxnInput::new(chk, date, amount);
        t.payee = payee.into();
        t.target = target;
        t.memo = memo.into();
        b.add_transaction(&t).unwrap()
    };
    let courses = add(d(2026, 1, 5), u(-45), "Carrefour", Target::Category(grocery), "courses");
    let pain = add(d(2026, 1, 12), u(-12), "Boulangerie", Target::Category(food), "pain");
    let refund = add(d(2026, 1, 20), u(5), "Carrefour", Target::Category(grocery), "avoir");
    add(d(2026, 1, 25), u(-300), "Épargne", Target::Transfer(sav), "");
    add(d(2025, 12, 30), u(-99), "Carrefour", Target::Category(grocery), "décembre");
    let mut split = TxnInput::new(chk, d(2026, 2, 3), Amount::ZERO);
    split.payee = "Carrefour Market".into();
    split.memo = "samedi".into();
    split.lines = vec![
        LineInput { target: Target::Category(grocery), amount: u(-40), memo: "frais".into() },
        LineInput { target: Target::Category(home), amount: u(-20), memo: String::new() },
    ];
    let split = b.add_transaction(&split).unwrap();

    let period = Period { start: d(2026, 1, 1), end: d(2026, 2, 28) };
    let f = AccountFilter::default();
    let totals = by_category(&b, period, &f, CategoryKind::Expense, true);
    let food_total = totals.iter().find(|c| c.category == Some(food)).unwrap();
    assert_eq!((food_total.total, food_total.count), (u(92), 4));

    // Grouped: the subcategories' lines, the refund counted negative, the
    // transfer and the line before the period left out; newest first.
    let lines = category_detail(&b, period, &f, CategoryKind::Expense, true, &[Some(food)]);
    let got: Vec<_> = lines.iter().map(|l| (l.txn, l.category, l.amount, l.memo.as_str())).collect();
    assert_eq!(
        got,
        vec![
            (split, Some(grocery), u(40), "frais"),
            (refund, Some(grocery), u(-5), "avoir"),
            (pain, Some(food), u(12), "pain"),
            (courses, Some(grocery), u(45), "courses"),
        ]
    );
    assert!(lines.iter().all(|l| l.key == Some(food) && l.account == chk));
    // A split line without a memo shows the transaction's.
    let home_lines = category_detail(&b, period, &f, CategoryKind::Expense, true, &[Some(home)]);
    assert_eq!((home_lines.len(), home_lines[0].memo.as_str(), home_lines[0].amount), (1, "samedi", u(20)));

    // Not grouped: "Nourriture" alone is just the bread.
    let lines = category_detail(&b, period, &f, CategoryKind::Expense, false, &[Some(food)]);
    assert_eq!(lines.iter().map(|l| l.txn).collect::<Vec<_>>(), vec![pain]);
    // Several totals at once (the chart's "Other" slice).
    assert_eq!(category_detail(&b, period, &f, CategoryKind::Expense, true, &[Some(food), Some(home)]).len(), 5);
}

#[test]
fn details_add_up_to_the_totals_on_money_files() {
    let files = [SAMPLE.to_string(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/big.mny").to_string()];
    for path in files.iter().filter(|p| std::path::Path::new(p).exists()) {
        let db = mny_jet::Database::open(path, None).unwrap();
        let book = Book::from_database(&db).unwrap();
        let (start, end) = book.date_range().unwrap();
        let f = AccountFilter::default();
        for period in [Period { start, end }, Period::year(end.year())] {
            for kind in [CategoryKind::Expense, CategoryKind::Income] {
                for rollup in [true, false] {
                    let totals = by_category(&book, period, &f, kind, rollup);
                    for c in &totals {
                        let lines = category_detail(&book, period, &f, kind, rollup, &[c.category]);
                        assert_eq!(lines.len(), c.count, "{path}: {} lines", c.label);
                        assert_eq!(lines.iter().map(|l| l.amount).sum::<Amount>(), c.total, "{path}: {} total", c.label);
                        assert!(lines.iter().all(|l| period.contains(l.date)));
                        assert!(lines.windows(2).all(|w| w[0].date >= w[1].date), "newest first");
                    }
                }
            }
        }
    }
}

#[test]
fn a_parent_category_total_in_the_list_equals_the_report() {
    let mut b = Book::new_empty(0x040C);
    let chk = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    let exp = b.category_root(CategoryKind::Expense).unwrap();
    let food = b.add_category(exp, "Nourriture").unwrap();
    let grocery = b.add_category(food, "Épicerie").unwrap();
    let organic = b.add_category(grocery, "Bio").unwrap();
    for (target, amount) in [(organic, -30), (grocery, -20), (food, -12), (grocery, 5)] {
        let mut t = TxnInput::new(chk, d(2026, 1, 5), u(amount));
        t.target = Target::Category(target);
        b.add_transaction(&t).unwrap();
    }
    let all_time = Period { start: d(2000, 1, 1), end: d(2100, 12, 31) };
    let report = by_category(&b, all_time, &AccountFilter::default(), CategoryKind::Expense, true);
    let reported = report.iter().find(|c| c.category == Some(food)).unwrap();
    let listed = b.category_totals()[&food];
    assert_eq!((listed.total, listed.count), (u(-57), 4));
    assert_eq!((-reported.total, reported.count), (listed.total, listed.count));
}

#[test]
fn reports_count_uncategorised_lines_by_sign_and_leave_transfers_out() {
    let mut b = Book::new_empty(0x040C);
    let chk = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    let sav = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    b.add_transaction(&TxnInput::new(chk, d(2026, 3, 2), u(20))).unwrap();
    b.add_transaction(&TxnInput::new(chk, d(2026, 3, 3), u(-7))).unwrap();
    let mut t = TxnInput::new(chk, d(2026, 3, 4), u(-300));
    t.target = Target::Transfer(sav);
    b.add_transaction(&t).unwrap();

    let march = Period::month(2026, 3);
    let f = AccountFilter::default();
    let flow = mny_model::report::monthly_cash_flow(&b, march, &f);
    assert_eq!((flow[0].income, flow[0].expense), (u(20), u(7)));
    let income = by_category(&b, march, &f, CategoryKind::Income, true);
    let expense = by_category(&b, march, &f, CategoryKind::Expense, true);
    assert_eq!(income.iter().map(|c| (c.category, c.total)).collect::<Vec<_>>(), vec![(None, u(20))]);
    assert_eq!(expense.iter().map(|c| (c.category, c.total)).collect::<Vec<_>>(), vec![(None, u(7))]);
}
