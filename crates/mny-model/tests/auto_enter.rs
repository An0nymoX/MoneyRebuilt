//! Bills recorded automatically ahead of their due date (Money's "À saisir
//! automatiquement dans le Livre de comptes N jour(s) avant la date
//! d'échéance", `BILL.cDaysAutoEnter`).

use mny_model::mnysave::save_to_money;
use mny_model::{AccountInput, AccountKind, Amount, Book, Frequency, NaiveDate, ScheduleEnd, ScheduleInput, TxnInput};

const SAMPLE: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn series(b: &mut Book, acct: i32, start: NaiveDate, units: i64, payee: &str, auto_enter: Option<u32>, end: ScheduleEnd) -> i32 {
    let mut t = TxnInput::new(acct, start, Amount::from_units(units));
    t.payee = payee.into();
    b.add_scheduled(&ScheduleInput { txn: t, frequency: Frequency::MONTHLY, start, end, auto_enter }).unwrap()
}

/// Dates of the transactions with this payee.
fn dates(b: &Book, payee: &str) -> Vec<NaiveDate> {
    let p = b.payees().iter().find(|p| p.name == payee).map(|p| p.id);
    b.transactions().iter().filter(|t| t.payee == p).map(|t| t.date).collect()
}

fn sched(b: &Book, id: i32) -> &mny_model::Scheduled {
    b.scheduled().iter().find(|s| s.id == id).unwrap()
}

#[test]
fn records_what_is_due_and_nothing_else() {
    let mut b = Book::new_empty(0x040C);
    let chk = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    // Rent on the 5th, entered 3 days ahead; started in September, so
    // September to November are due on 2026-11-08 (Dec 5 - 3 = Dec 2 is not).
    let rent = series(&mut b, chk, d(2026, 9, 5), -800, "Loyer", Some(3), ScheduleEnd::Never);
    // Salary on the 10th, entered on the day: Sept and Oct.
    let salary = series(&mut b, chk, d(2026, 9, 10), 1500, "Salaire", Some(0), ScheduleEnd::Never);
    // Insurance on the 9th, 1 day ahead but only twice.
    let ins = series(&mut b, chk, d(2026, 10, 9), -40, "Assurance", Some(1), ScheduleEnd::AfterCount(2));
    // A bill paid by hand is left alone.
    let manual = series(&mut b, chk, d(2026, 9, 1), -30, "Téléphone", None, ScheduleEnd::Never);

    let created = b.auto_enter_due(d(2026, 11, 8)).unwrap();
    let dates = |payee: &str| dates(&b, payee);
    assert_eq!(dates("Loyer"), vec![d(2026, 9, 5), d(2026, 10, 5), d(2026, 11, 5)]);
    assert_eq!(dates("Salaire"), vec![d(2026, 9, 10), d(2026, 10, 10)]);
    // Nov 9 minus one day is today: both occurrences recorded, series done.
    assert_eq!(dates("Assurance"), vec![d(2026, 10, 9), d(2026, 11, 9)]);
    assert!(dates("Téléphone").is_empty());
    assert_eq!(created.len(), 7);
    let s = |id: i32| sched(&b, id).clone();
    assert_eq!(s(rent).next_date, Some(d(2026, 12, 5)));
    assert_eq!(s(salary).next_date, Some(d(2026, 11, 10)));
    assert!(s(ins).finished);
    assert_eq!(s(manual).next_index, 0);
    assert!(s(manual).due_by(d(2026, 11, 8)) && !s(rent).due_by(d(2026, 11, 8)));
    // Running it again the same day records nothing more.
    assert!(b.auto_enter_due(d(2026, 11, 8)).unwrap().is_empty());
    // The setting survives an edit of the series.
    let mut input = b.schedule_input(rent).unwrap();
    assert_eq!(input.auto_enter, Some(3));
    input.auto_enter = None;
    b.update_scheduled(rent, &input).unwrap();
    assert_eq!(sched(&b, rent).auto_enter, None);
}

#[test]
fn money_setting_is_read_and_written() {
    if !std::path::Path::new(SAMPLE).exists() {
        return;
    }
    let db = mny_jet::Database::open(SAMPLE, None).unwrap();
    let mut book = Book::from_database(&db).unwrap();
    // Money's sample: 6 bills by hand, 3 on the day, 1 three days ahead.
    let count = |b: &Book, v: Option<u32>| b.scheduled().iter().filter(|s| s.auto_enter == v).count();
    assert_eq!((count(&book, None), count(&book, Some(0)), count(&book, Some(3))), (6, 3, 1));

    let first = book.scheduled().iter().find(|s| s.auto_enter.is_none()).unwrap().id;
    let mut input = book.schedule_input(first).unwrap();
    input.auto_enter = Some(5);
    book.update_scheduled(first, &input).unwrap();
    let back = save_to_money(&db, &book).unwrap();
    let back = mny_jet::Database::from_bytes(back.bytes().to_vec(), None).unwrap();
    let reread = Book::from_database(&back).unwrap();
    assert_eq!(reread.scheduled().iter().find(|s| s.id == first).unwrap().auto_enter, Some(5));
    assert_eq!((count(&reread, None), count(&reread, Some(0)), count(&reread, Some(5))), (5, 3, 1));
    let raw: Vec<i32> = back.table("BILL").unwrap().rows(&back).unwrap().iter().map(|r| r.get("cDaysAutoEnter").as_i32().unwrap()).collect();
    assert_eq!(raw.iter().filter(|&&n| n == -1).count(), 5);
}
