//! Period presets: each label gives one Period, the same on every screen.

use mny_model::report::{Period, PeriodPreset};
use mny_model::{AccountInput, AccountKind, Amount, Book, NaiveDate, TxnInput};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn p(start: NaiveDate, end: NaiveDate) -> Period {
    Period { start, end }
}

/// The as-of dates every preset is checked on: mid-month, the first and
/// last days of the year, and a leap day.
const MID: (i32, u32, u32) = (2026, 6, 15);
const JAN1: (i32, u32, u32) = (2026, 1, 1);
const DEC31: (i32, u32, u32) = (2026, 12, 31);
const LEAP: (i32, u32, u32) = (2024, 2, 29);

fn check(preset: PeriodPreset, cases: [((i32, u32, u32), Period); 4]) {
    let book = Book::new_empty(0x040C);
    for ((y, m, dd), want) in cases {
        assert_eq!(preset.period(d(y, m, dd), &book), want, "{preset:?} as of {y}-{m}-{dd}");
    }
}

#[test]
fn this_month_is_the_whole_calendar_month() {
    check(
        PeriodPreset::ThisMonth,
        [
            (MID, p(d(2026, 6, 1), d(2026, 6, 30))),
            (JAN1, p(d(2026, 1, 1), d(2026, 1, 31))),
            (DEC31, p(d(2026, 12, 1), d(2026, 12, 31))),
            (LEAP, p(d(2024, 2, 1), d(2024, 2, 29))),
        ],
    );
}

#[test]
fn last_month_is_the_whole_previous_month() {
    check(
        PeriodPreset::LastMonth,
        [
            (MID, p(d(2026, 5, 1), d(2026, 5, 31))),
            (JAN1, p(d(2025, 12, 1), d(2025, 12, 31))),
            (DEC31, p(d(2026, 11, 1), d(2026, 11, 30))),
            (LEAP, p(d(2024, 1, 1), d(2024, 1, 31))),
        ],
    );
}

#[test]
fn this_year_is_january_1_to_december_31() {
    check(
        PeriodPreset::ThisYear,
        [
            (MID, p(d(2026, 1, 1), d(2026, 12, 31))),
            (JAN1, p(d(2026, 1, 1), d(2026, 12, 31))),
            (DEC31, p(d(2026, 1, 1), d(2026, 12, 31))),
            (LEAP, p(d(2024, 1, 1), d(2024, 12, 31))),
        ],
    );
}

#[test]
fn year_to_date_ends_on_the_as_of_date() {
    check(
        PeriodPreset::YearToDate,
        [
            (MID, p(d(2026, 1, 1), d(2026, 6, 15))),
            (JAN1, p(d(2026, 1, 1), d(2026, 1, 1))),
            (DEC31, p(d(2026, 1, 1), d(2026, 12, 31))),
            (LEAP, p(d(2024, 1, 1), d(2024, 2, 29))),
        ],
    );
}

#[test]
fn last_year_is_the_whole_previous_year() {
    check(
        PeriodPreset::LastYear,
        [
            (MID, p(d(2025, 1, 1), d(2025, 12, 31))),
            (JAN1, p(d(2025, 1, 1), d(2025, 12, 31))),
            (DEC31, p(d(2025, 1, 1), d(2025, 12, 31))),
            (LEAP, p(d(2023, 1, 1), d(2023, 12, 31))),
        ],
    );
}

#[test]
fn last_12_months_are_twelve_whole_months_ending_this_month() {
    check(
        PeriodPreset::Last12Months,
        [
            (MID, p(d(2025, 7, 1), d(2026, 6, 30))),
            (JAN1, p(d(2025, 2, 1), d(2026, 1, 31))),
            (DEC31, p(d(2026, 1, 1), d(2026, 12, 31))),
            (LEAP, p(d(2023, 3, 1), d(2024, 2, 29))),
        ],
    );
}

fn book_with_transactions_on(dates: &[NaiveDate]) -> Book {
    let mut b = Book::new_empty(0x040C);
    let acct = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    for &date in dates {
        b.add_transaction(&TxnInput::new(acct, date, Amount::from_units(-10))).unwrap();
    }
    b
}

#[test]
fn all_dates_run_from_the_first_transaction_to_the_last_or_today() {
    let as_of = d(MID.0, MID.1, MID.2);
    // Last transaction before today: up to today.
    let b = book_with_transactions_on(&[d(2021, 3, 10), d(2025, 8, 2)]);
    assert_eq!(PeriodPreset::AllDates.period(as_of, &b), p(d(2021, 3, 10), as_of));
    // A transaction after today (entered ahead of time): up to it.
    let b = book_with_transactions_on(&[d(2021, 3, 10), d(2027, 1, 5)]);
    assert_eq!(PeriodPreset::AllDates.period(as_of, &b), p(d(2021, 3, 10), d(2027, 1, 5)));
}

#[test]
fn all_dates_on_an_empty_book_is_this_year() {
    check(
        PeriodPreset::AllDates,
        [
            (MID, p(d(2026, 1, 1), d(2026, 12, 31))),
            (JAN1, p(d(2026, 1, 1), d(2026, 12, 31))),
            (DEC31, p(d(2026, 1, 1), d(2026, 12, 31))),
            (LEAP, p(d(2024, 1, 1), d(2024, 12, 31))),
        ],
    );
}
