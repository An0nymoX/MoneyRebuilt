//! Prints account balances and a few report figures for a .mny file.
//! Usage: cargo run -p mny-model --example summary -- FILE   (password: env MNY_PASSWORD)

use mny_model::CategoryKind;
use mny_model::report::{AccountFilter, Period, by_category, monthly_cash_flow};

fn main() {
    let path = std::env::args().nth(1).expect("usage: summary FILE");
    let pw = std::env::var("MNY_PASSWORD").ok();
    let t0 = std::time::Instant::now();
    let opened = mny_jet::Database::open(&path, pw.as_deref()).map_err(mny_model::LoadError::from);
    let book = match opened.and_then(|db| mny_model::money::open(&db)) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    println!(
        "loaded in {:.1} ms: {} accounts, {} transactions, {} categories, {} payees, {} scheduled, {} budgets (skipped {})",
        t0.elapsed().as_secs_f64() * 1e3,
        book.accounts().len(),
        book.transactions().len(),
        book.categories().len(),
        book.payees().len(),
        book.scheduled().len(),
        book.budgets().len(),
        book.skipped()
    );
    for a in book.accounts_sorted() {
        let cur = book.account_currency(a.id).map_or("", |c| c.symbol());
        println!(
            "  {:<40} {:<12} {:>14} {cur}  ({} txns){}",
            a.name,
            format!("{:?}", a.kind),
            book.balance(a.id).format(',', Some(' ')),
            book.transactions_for(a.id).count(),
            if a.closed { " [closed]" } else { "" }
        );
    }
    if let Some((first, last)) = book.date_range() {
        let p = Period { start: first, end: last };
        println!("\nPeriod {first} .. {last}");
        println!("Top expense categories:");
        for c in by_category(&book, p, &AccountFilter::default(), CategoryKind::Expense, true).iter().take(8) {
            println!("  {:<36} {:>12}  ({} lines)", c.label, c.total.format(',', Some(' ')), c.count);
        }
        let flow = monthly_cash_flow(&book, p, &AccountFilter::default());
        println!("Monthly cash flow (last 6):");
        for m in flow.iter().rev().take(6).rev() {
            println!(
                "  {}-{:02}  income {:>10}  expense {:>10}  net {:>10}",
                m.year,
                m.month,
                m.income.format(',', Some(' ')),
                m.expense.format(',', Some(' ')),
                m.net().format(',', Some(' '))
            );
        }
    }
}
