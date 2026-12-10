//! Statement import and export.

use mny_model::exchange::{self, DateOrder};
use mny_model::{AccountInput, AccountKind, Amount, Book, Status, Target};

const QIF: &str = "!Type:Bank\nD15/10/2026\nT-12.50\nPBoulangerie\nLAlimentation:Courses\nC*\n^\nD16/10/2026\nT-100.00\nPHyper\nSAlimentation:Courses\n$-60.00\nSTransports:Carburant\nEPlein\n$-40.00\n^\nD17/10/2026\nT-200.00\nL[Livret A]\n^\nD18/10/2026\nT-30.00\nPBoulangerie\n^\n";

fn book() -> (Book, i32, i32) {
    let mut b = Book::new_empty(0x040C);
    let chk = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    let sav = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    (b, chk, sav)
}

#[test]
fn imports_matches_and_skips_duplicates() {
    let (mut b, chk, sav) = book();
    let items = exchange::parse(QIF, DateOrder::DayMonth).unwrap();
    let rows = b.import_preview(chk, items);
    assert!(rows.iter().all(|r| r.include && r.duplicate.is_none()));
    let courses = b.category_from_path("alimentation:courses").expect("accent/case-insensitive path");
    assert_eq!(rows[0].target, Target::Category(courses));
    assert_eq!(rows[2].target, Target::Transfer(sav));
    // "Boulangerie" has no category in the file and no history yet.
    assert_eq!(rows[3].target, Target::None);
    assert_eq!(b.import(chk, &rows).unwrap(), 4);
    assert_eq!(b.balance(chk), Amount::from_units(-342) - Amount(5_000));
    assert_eq!(b.balance(sav), Amount::from_units(200));
    let split = b.transactions().iter().find(|t| t.is_split()).unwrap();
    assert_eq!(split.splits.len(), 2);
    assert_eq!(b.transactions().iter().find(|t| t.amount == Amount(-125_000)).unwrap().status, Status::Cleared);

    // The same statement again: everything is recognised as already there.
    let again = b.import_preview(chk, exchange::parse(QIF, DateOrder::DayMonth).unwrap());
    assert!(again.iter().all(|r| r.duplicate.is_some() && !r.include));
    assert_eq!(b.import(chk, &again).unwrap(), 0);

    // A new entry from a known payee takes the payee's last category.
    b.update_transaction(b.transactions().iter().find(|t| t.amount == Amount::from_units(-30)).unwrap().id, &{
        let id = b.transactions().iter().find(|t| t.amount == Amount::from_units(-30)).unwrap().id;
        let mut i = b.input_for(id).unwrap();
        i.target = Target::Category(courses);
        i
    })
    .unwrap();
    let next = "!Type:Bank\nD25/10/2026\nT-9.90\nPBOULANGERIE\n^\n";
    let rows = b.import_preview(chk, exchange::parse(next, DateOrder::DayMonth).unwrap());
    assert_eq!(rows[0].target, Target::Category(courses));
}

#[test]
fn qif_export_reads_back() {
    let (mut b, chk, _) = book();
    let rows = b.import_preview(chk, exchange::parse(QIF, DateOrder::DayMonth).unwrap());
    b.import(chk, &rows).unwrap();
    let qif = exchange::export_qif(&b, chk, DateOrder::DayMonth);
    let back = exchange::parse(&qif, DateOrder::DayMonth).unwrap();
    assert_eq!(back.len(), 4);
    let total: Amount = back.iter().map(|i| i.amount).sum();
    assert_eq!(total, b.balance(chk));
    assert_eq!(back[1].splits.len(), 2);
    assert_eq!(back[2].transfer.as_deref(), Some("Livret A"));
    // Into a fresh book: categories and the transfer resolve by name.
    let (mut fresh, chk2, sav2) = book();
    let rows = fresh.import_preview(chk2, back);
    assert_eq!(rows[2].target, Target::Transfer(sav2));
    fresh.import(chk2, &rows).unwrap();
    assert_eq!(fresh.balance(chk2), b.balance(chk));
}

#[test]
fn csv_export_uses_locale_separators() {
    let (mut b, chk, _) = book();
    let rows = b.import_preview(chk, exchange::parse(QIF, DateOrder::DayMonth).unwrap());
    b.import(chk, &rows).unwrap();
    let csv = exchange::export_csv(&b, &[chk], None, ',');
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[0], "Date;Account;Number;Payee;Category;Memo;Amount;Status");
    assert!(lines.contains(&"2026-10-15;Compte courant;;Boulangerie;Alimentation : Courses;;-12,50;C"));
    // Split lines get one row each.
    assert_eq!(lines.iter().filter(|l| l.contains(";Hyper;")).count(), 2);
}

#[test]
fn an_entry_reconciled_in_the_statement_comes_in_cleared() {
    // Reconciled is reached only by finishing a Reconciliation in this book.
    let (mut b, chk, _) = book();
    let qif = "!Type:Bank\nD15/10/2026\nT-12.50\nPBoulangerie\nCX\n^\n";
    let rows = b.import_preview(chk, exchange::parse(qif, DateOrder::DayMonth).unwrap());
    assert_eq!(b.import(chk, &rows).unwrap(), 1);
    assert_eq!(b.transactions()[0].status, Status::Cleared);
}
