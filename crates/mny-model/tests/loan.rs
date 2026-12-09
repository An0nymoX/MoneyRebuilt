//! Loans: Money's terms, amortization, and the principal/interest split of
//! each payment.

use mny_model::loan::{LoanInput, LoanTerms, amortize, payment_for};
use mny_model::mnysave::save_to_money;
use mny_model::{AccountInput, AccountKind, Amount, Book, CategoryKind, Frequency, NaiveDate, Target};

const SAMPLE: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn cents(c: i64) -> Amount {
    Amount(c * Amount::SCALE / 100)
}

fn terms(rate: f64, payments: i32, payment: Amount, interest: Option<i32>) -> LoanTerms {
    LoanTerms {
        rate,
        frequency: Frequency::MONTHLY,
        compounding: Frequency::MONTHLY,
        payments,
        payment,
        total_payment: payment,
        balloon: Amount::ZERO,
        interest_category: interest,
        lent: false,
    }
}

#[test]
fn annuity_and_schedule() {
    // Money's sample car loan: 12 000 at 4.95 % over 36 months → 359.38.
    let t = terms(4.95, 36, cents(35938), None);
    assert_eq!(payment_for(Amount::from_units(12000), t.periodic_rate(), 36, Amount::ZERO), cents(35938));
    let plan = amortize(Amount::from_units(12000), d(2004, 9, 1), &t, 36);
    assert_eq!(plan.len(), 36);
    assert_eq!((plan[0].interest, plan[0].principal, plan[0].balance), (cents(4950), cents(30988), cents(1_169_012)));
    assert_eq!(plan[35].date, d(2007, 8, 1));
    assert_eq!(plan[35].balance, Amount::ZERO);
    assert_eq!(plan.iter().map(|p| p.principal).sum::<Amount>(), Amount::from_units(12000));
    // The last payment absorbs the rounding.
    assert!((plan[35].payment - cents(35938)).abs() < cents(100));
    // Without interest: equal parts; with a balloon, it is paid last.
    assert_eq!(payment_for(Amount::from_units(762), 0.0, 5, Amount::ZERO), cents(15240));
    let mut b = terms(6.0, 12, Amount::ZERO, None);
    b.balloon = Amount::from_units(5000);
    b.payment = payment_for(Amount::from_units(10000), b.periodic_rate(), 12, b.balloon);
    let plan = amortize(Amount::from_units(10000), d(2026, 1, 1), &b, 12);
    assert!((plan[11].principal - Amount::from_units(5000)).abs() < Amount::from_units(500));
    assert!(plan[11].payment > Amount::from_units(5000));
    // Quarterly compounding, monthly payments: an equivalent monthly rate.
    let mut q = terms(12.0, 12, Amount::ZERO, None);
    q.compounding = Frequency { code: 4, count: 1.0 };
    assert!((q.periodic_rate() - (1.03f64.powf(1.0 / 3.0) - 1.0)).abs() < 1e-12);
}

#[test]
fn a_new_loan_splits_each_payment() {
    let mut b = Book::new_empty(0x040C);
    let mut a = AccountInput::new("Compte courant", AccountKind::Bank);
    a.opening_balance = Amount::from_units(20000);
    let chk = b.add_account(&a).unwrap();
    let exp = b.category_root(CategoryKind::Expense).unwrap();
    let interest = b.add_category(exp, "Intérêts du prêt").unwrap();
    let mut t = terms(3.0, 24, Amount::ZERO, Some(interest));
    t.payment = payment_for(Amount::from_units(10000), t.periodic_rate(), 24, Amount::ZERO);
    t.total_payment = t.payment;
    let input = LoanInput {
        name: "Prêt travaux".into(),
        lender: "Banque".into(),
        principal: Amount::from_units(10000),
        start: d(2026, 1, 15),
        first_payment: d(2026, 2, 15),
        terms: t.clone(),
        pay_from: Some(chk),
    };
    let (loan, series) = b.add_loan(&input).unwrap();
    let series = series.unwrap();
    assert_eq!(b.account(loan).unwrap().kind, AccountKind::Loan);
    assert_eq!(b.balance(loan), Amount::from_units(-10000));
    // Money's template: the whole payment on the principal line, 0 interest.
    let s = b.scheduled().iter().find(|s| s.id == series).unwrap();
    assert_eq!(s.template.splits.len(), 2);
    assert_eq!(s.template.splits[0].amount, -t.payment);
    assert_eq!(s.template.splits[1].amount, Amount::ZERO);
    assert_eq!(s.max_count, Some(24));

    let plan = amortize(Amount::from_units(10000), d(2026, 2, 15), &t, 24);
    for (k, p) in plan.iter().take(3).enumerate() {
        let input = b.next_occurrence_input(series).unwrap();
        assert_eq!(input.date, p.date);
        let (pl, il) = (&input.lines[0], &input.lines[1]);
        assert_eq!(pl.target, Target::Transfer(loan));
        assert_eq!((-pl.amount, -il.amount), (p.principal, p.interest), "payment {}", k + 1);
        b.record_occurrence(series, &input).unwrap();
    }
    assert_eq!(b.balance(loan), -plan[2].balance);
    assert_eq!(plan[0].interest, Amount::from_units(25));

    let st = b.loan_status(loan, d(2026, 5, 1)).unwrap();
    assert_eq!(st.owed, plan[2].balance);
    assert_eq!(st.remaining.len(), 21);
    assert_eq!((st.remaining[0].date, st.remaining[0].interest, st.remaining[0].principal), (plan[3].date, plan[3].interest, plan[3].principal));
    assert_eq!(st.payoff(), Some(d(2028, 1, 15)));
    assert_eq!(st.interest_planned(), plan.iter().map(|p| p.interest).sum::<Amount>());
    assert_eq!(st.interest_left(), plan[3..].iter().map(|p| p.interest).sum::<Amount>());

    // New terms: the series follows.
    let mut t2 = t.clone();
    t2.rate = 2.0;
    t2.payment = payment_for(Amount::from_units(10000), t2.periodic_rate(), 24, Amount::ZERO);
    b.update_loan(loan, Amount::from_units(10000), d(2026, 1, 15), &t2).unwrap();
    assert_eq!(b.account(loan).unwrap().loan.as_ref().unwrap().rate, 2.0);
    let s = b.scheduled().iter().find(|s| s.id == series).unwrap();
    assert_eq!(s.template.splits[0].amount, -t2.payment);
    assert_eq!(s.next_index, 3, "payments made stay counted");
}

#[test]
fn money_loans_are_read_split_and_written() {
    if !std::path::Path::new(SAMPLE).exists() {
        return;
    }
    let db = mny_jet::Database::open(SAMPLE, None).unwrap();
    let mut book = Book::from_database(&db).unwrap();
    let car = book.accounts().iter().find(|a| a.name == "Crédit Auto").unwrap().id;
    let t = book.account(car).unwrap().loan.clone().unwrap();
    assert_eq!((t.rate, t.payments, t.payment, t.frequency), (4.95, 36, cents(35938), Frequency::MONTHLY));
    assert_eq!(t.interest_category, Some(162));
    let friend = book.accounts().iter().find(|a| a.name == "Prêt Jean-Louis").unwrap();
    let ft = friend.loan.clone().unwrap();
    assert_eq!((ft.rate, ft.payments, ft.payment, ft.frequency.code), (0.0, 5, cents(15240), 4));
    assert_eq!(book.accounts().iter().filter(|a| a.loan.is_some()).count(), 2);

    // The car loan's series: principal and interest of the first payment.
    let series = book.loan_series(car).unwrap();
    let input = book.next_occurrence_input(series).unwrap();
    assert_eq!(input.date, d(2004, 9, 1));
    let amounts: Vec<Amount> = input.lines.iter().map(|l| l.amount).collect();
    assert_eq!(amounts, vec![cents(-30988), cents(-4950)]);
    let st = book.loan_status(car, d(2004, 8, 15)).unwrap();
    assert_eq!(st.plan.len(), 36);
    assert_eq!(st.payoff(), Some(d(2007, 8, 1)));

    // A new loan, saved into the Money file and read back.
    let exp = book.category_root(CategoryKind::Expense).unwrap();
    let mut nt = terms(3.5, 120, Amount::ZERO, Some(exp));
    nt.payment = payment_for(Amount::from_units(150_000), nt.periodic_rate(), 120, Amount::ZERO);
    nt.total_payment = nt.payment;
    let input = LoanInput {
        name: "Prêt immobilier".into(),
        lender: "Crédit Agricole".into(),
        principal: Amount::from_units(150_000),
        start: d(2004, 9, 10),
        first_payment: d(2004, 10, 10),
        terms: nt.clone(),
        pay_from: Some(2),
    };
    book.add_loan(&input).unwrap();
    let back = save_to_money(&db, &book).unwrap();
    let back = mny_jet::Database::from_bytes(back.bytes().to_vec(), None).unwrap();
    let reread = Book::from_database(&back).unwrap();
    let h = reread.accounts().iter().find(|a| a.name == "Prêt immobilier").unwrap();
    assert_eq!(h.loan.as_ref(), Some(&nt));
    assert_eq!(h.opening_balance, Amount::from_units(-150_000));
    let s = reread.loan_series(h.id).and_then(|s| reread.scheduled().iter().find(|x| x.id == s)).unwrap();
    assert_eq!(s.max_count, Some(120));
    assert_eq!(s.template.splits.len(), 2);
    // The other loans are untouched.
    assert_eq!(reread.account(car).unwrap().loan.as_ref(), Some(&t));
}
