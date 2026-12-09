//! **Net worth** on a date: one definition for home, accounts and the report.

use mny_model::report::{Period, net_worth_series};
use mny_model::{AccountGroup, AccountInput, AccountKind, Amount, Book, InvestAction, NaiveDate, Target, TradeInput, TxnInput};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn eur(n: i64) -> Amount {
    Amount::from_units(n)
}

fn spend(b: &mut Book, acct: i32, date: NaiveDate, amount: Amount) {
    b.add_transaction(&TxnInput::new(acct, date, amount)).unwrap();
}

#[test]
fn balances_count_as_of_the_date_and_liabilities_count_against() {
    let mut b = Book::new_empty(0x040C);
    let mut chk = AccountInput::new("Compte courant", AccountKind::Bank);
    chk.opening_balance = eur(1_000);
    let chk = b.add_account(&chk).unwrap();
    let card = b.add_account(&AccountInput::new("Visa", AccountKind::CreditCard)).unwrap();
    spend(&mut b, chk, d(2026, 1, 10), eur(-100));
    spend(&mut b, chk, d(2026, 3, 10), eur(-200));
    spend(&mut b, card, d(2026, 2, 5), eur(-50));

    let jan = b.net_worth(d(2026, 1, 31));
    assert_eq!(jan.total, eur(900));
    assert_eq!(jan.group(AccountGroup::Credit), Amount::ZERO);

    let feb = b.net_worth(d(2026, 2, 28));
    assert_eq!(feb.group(AccountGroup::Banking), eur(900));
    assert_eq!(feb.group(AccountGroup::Credit), eur(-50));
    assert_eq!(feb.total, eur(850));
}

#[test]
fn investments_count_positions_and_cash_watch_lists_nothing_and_foreign_accounts_convert() {
    let mut b = Book::new_empty(0x040C);
    let mut chk = AccountInput::new("Compte courant", AccountKind::Bank);
    chk.opening_balance = eur(5_000);
    let chk = b.add_account(&chk).unwrap();
    let card = b.add_account(&AccountInput::new("Visa", AccountKind::CreditCard)).unwrap();
    spend(&mut b, card, d(2026, 1, 20), eur(-300));

    // An investment account: 1 000 moved into its cash, 10 shares bought at 50.
    let pea = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let cash = b.investment_cash(pea).unwrap();
    let mut fund = TxnInput::new(chk, d(2026, 1, 2), eur(-1_000));
    fund.target = Target::Transfer(cash);
    b.add_transaction(&fund).unwrap();
    let sec = b.add_security("Air Liquide", "ai").unwrap();
    let trade = |date, quantity| TradeInput {
        account: pea,
        date,
        security: sec,
        action: InvestAction::Buy,
        quantity,
        price: 50.0,
        commission: Amount::ZERO,
        amount: None,
        category: None,
        memo: String::new(),
    };
    b.add_trade(&trade(d(2026, 1, 3), 10.0)).unwrap();
    b.set_price(sec, d(2026, 1, 31), 60.0).unwrap();
    // Bought again in March: not held at the end of January.
    b.add_trade(&trade(d(2026, 3, 3), 4.0)).unwrap();

    // A watch list following the same security counts nothing.
    let watch = b.add_account(&AccountInput::new("À suivre", AccountKind::Investment)).unwrap();
    b.accounts.iter_mut().find(|a| a.id == watch).unwrap().flags |= 0x200;

    // A savings account in dollars, at 1 USD = 0.9 EUR.
    let mut usd = AccountInput::new("Savings", AccountKind::Bank);
    usd.currency = Some(2);
    usd.opening_balance = eur(1_000);
    b.add_account(&usd).unwrap();
    b.rates.insert((2, 1), (d(2026, 1, 1), 0.9));

    let jan = b.net_worth(d(2026, 1, 31));
    // Bank 4 000 + dollars 900; card -300; PEA 10 x 60 + 500 cash.
    assert_eq!(jan.group(AccountGroup::Banking), eur(4_900));
    assert_eq!(jan.group(AccountGroup::Credit), eur(-300));
    assert_eq!(jan.group(AccountGroup::Investments), eur(1_100));
    assert_eq!(jan.total, eur(5_700));
    assert!(jan.unconverted.is_empty());

    let mar = b.net_worth(d(2026, 3, 31));
    // 14 shares at 60 and 300 cash left.
    assert_eq!(mar.group(AccountGroup::Investments), eur(1_140));
    assert_eq!(mar.total, eur(5_740));
    assert_eq!(mar.groups.values().copied().sum::<Amount>(), mar.total);
}

#[test]
fn an_account_without_a_rate_is_left_out_and_named() {
    let mut b = Book::new_empty(0x040C);
    let mut chf = AccountInput::new("Compte suisse", AccountKind::Bank);
    chf.currency = Some(4);
    chf.opening_balance = eur(100);
    let chf = b.add_account(&chf).unwrap();
    let nw = b.net_worth(d(2026, 1, 31));
    assert_eq!(nw.total, Amount::ZERO);
    assert_eq!(nw.unconverted, vec![chf]);
}

#[test]
fn the_report_gives_net_worth_at_each_month_end() {
    let mut b = Book::new_empty(0x040C);
    let mut chk = AccountInput::new("Compte courant", AccountKind::Bank);
    chk.opening_balance = eur(2_000);
    let chk = b.add_account(&chk).unwrap();
    let mut usd = AccountInput::new("Savings", AccountKind::Bank);
    usd.currency = Some(2);
    usd.opening_balance = eur(1_000);
    let usd = b.add_account(&usd).unwrap();
    b.rates.insert((2, 1), (d(2026, 1, 1), 0.9));
    spend(&mut b, chk, d(2026, 1, 15), eur(-100));
    spend(&mut b, usd, d(2026, 2, 15), eur(-100));
    spend(&mut b, chk, d(2026, 3, 15), eur(-100));

    let series = net_worth_series(&b, Period { start: d(2026, 1, 1), end: d(2026, 3, 10) });
    let dates: Vec<NaiveDate> = series.iter().map(|(day, _)| *day).collect();
    assert_eq!(dates, vec![d(2026, 1, 31), d(2026, 2, 28), d(2026, 3, 31)]);
    assert_eq!(series[1].1, eur(1_900 + 810));
    for (day, value) in series {
        assert_eq!(value, b.net_worth(day).total, "{day}");
    }
}
