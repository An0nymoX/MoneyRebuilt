//! Prints a budget report. Usage: budget FILE [YYYY-MM] [BUDGET_ID]   (password: env MNY_PASSWORD)

use mny_model::Book;
use mny_model::report::{AccountFilter, Period, budget_report};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: budget FILE [YYYY-MM] [BUDGET_ID]");
    let book = Book::open(&path, std::env::var("MNY_PASSWORD").ok().as_deref()).expect("open");
    let (y, m) = args
        .next()
        .and_then(|s| {
            let (y, m) = s.split_once('-')?;
            Some((y.parse().ok()?, m.parse().ok()?))
        })
        .unwrap_or((2004, 7));
    let budget = match args.next().and_then(|s| s.parse::<i32>().ok()) {
        Some(id) => book.budgets.iter().find(|b| b.id == id).expect("budget id"),
        None => book.default_budget().expect("a budget"),
    };
    println!("budgets: {:?}", book.budgets.iter().map(|b| (b.id, b.items.len(), b.modified)).collect::<Vec<_>>());
    println!("using budget {} for {y}-{m:02}", budget.id);
    let r = budget_report(&book, budget, Period::month(y, m), &AccountFilter::default());
    for l in &r.lines {
        println!("  {:?} {:<50} budgeted {:>10} (bills {:>9})  actual {:>10}", l.kind, l.label, l.budgeted, l.from_bills, l.actual);
    }
    println!(
        "income {} / {}   spending {} / {}   remaining {} / {}   (actual / budgeted)",
        r.income_actual,
        r.income_budgeted,
        r.expense_actual,
        r.expense_budgeted,
        r.remaining_actual(),
        r.remaining_budgeted()
    );
    println!("unbudgeted: spending {} income {}", r.unbudgeted_expense, r.unbudgeted_income);
    let day = book.date_range().map_or(mny_model::NaiveDate::MAX, |r| mny_model::performance::valuation_day(&book, r.1));
    let nw: mny_model::Amount =
        book.top_level_accounts().iter().filter(|a| !a.is_watch_list()).filter_map(|a| book.account_value_default(a.id, day)).sum();
    println!("net worth (top-level): {nw}");
    for a in book.top_level_accounts() {
        if a.kind == mny_model::AccountKind::Investment {
            println!("  investment {:<32} value {} (cash account {:?})", a.name, book.account_value(a.id, day), book.investment_cash(a.id));
        }
    }
}
