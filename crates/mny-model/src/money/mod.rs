//! The Money file: how the model is stored in a Money (`.mny`) file.
//!
//! Its only two ways in are [`open`] (a Book from a Money database) and
//! [`save`] (a Book into one, returning the new database).
//! [`balance_cache_mismatches`] checks Money's cached account balances
//! without changing anything. Each Money table has one part, which decodes
//! its rows into entities and merges entities back into rows, side by side.
//!
//! Table and column meanings were recovered by reverse engineering Money
//! 2005 files (see `docs/FORMAT.md`). Key rules:
//!
//! * `TRN` holds every transaction line. `grftt` is a bit set:
//!   `0x02/0x04` transfer, `0x10` investment, `0x20` split parent (holds the
//!   total), `0x40` split child, `0x200000` scheduled-bill template.
//!   These bits stay in this module: the model keeps only the facts it uses
//!   (see ADR-0001).
//! * Split children are attached to their parent through `TRN_SPLIT`, and are
//!   not counted again in balances.
//! * Templates (`frq != -1`) and lines without an account are not posted.
//! * Account balance = `ACCT.amtOpen` + Σ posted top-level `TRN.amt`.
//!
//! Saving applies the book on top of the Money file it came from (or a later
//! version of it): every row of an entity MoneyRebuilt models is rebuilt from
//! the original row, writing a column only when its meaning changed, so
//! columns MoneyRebuilt does not know are kept. New entities start from a row
//! typical of their table (each column's most common value among similar
//! rows). Rows MoneyRebuilt does not model (loan patterns, Money's own
//! bookkeeping tables) are left as they are, and only tables whose rows
//! change are rewritten, with all their indexes rebuilt by `mny_jet`. The
//! result is read back and compared with the book before it is accepted:
//! what Money will read is what was saved.

use mny_jet::Database;

use crate::{Book, FileInfo, Parts};

pub mod codes;

pub(crate) mod rows;

mod check;
pub(crate) mod ids;

// One part per Money table.
pub(crate) mod accounts;
mod budgets;
mod categories;
mod file_info;
mod payees;
mod scheduled;
mod securities;
mod transactions;

pub use accounts::balance_cache_mismatches;
use rows::Rows;

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error(transparent)]
    Jet(#[from] mny_jet::Error),
    #[error("this database is not a Money file (table {0} is missing)")]
    MissingTable(&'static str),
}

#[derive(Debug, thiserror::Error)]
pub enum MnySaveError {
    #[error(transparent)]
    Jet(#[from] mny_jet::Error),
    #[error(transparent)]
    Load(#[from] LoadError),
    #[error("{0}")]
    Invalid(String),
    #[error("the saved file does not read back as expected: {0}")]
    Mismatch(String),
}

pub(crate) fn invalid<T>(msg: impl Into<String>) -> Result<T, MnySaveError> {
    Err(MnySaveError::Invalid(msg.into()))
}

/// Opens a Book from a Money database.
pub fn open(db: &Database) -> Result<Book, LoadError> {
    for t in ["ACCT", "TRN", "CAT", "PAY"] {
        if !db.has_table(t) {
            return Err(LoadError::MissingTable(t));
        }
    }
    let mut parts = Parts::default();

    file_info::read(db, &mut parts)?;

    parts.accounts = accounts::read(db)?;

    parts.categories = categories::read(db)?;

    parts.payees = payees::read(db)?;

    securities::read(db, &mut parts)?;

    let templates = transactions::read(db, &mut parts)?;

    parts.scheduled = scheduled::read(db, &templates)?;

    parts.budgets = budgets::read(db)?;

    Ok(Book::from_parts(parts))
}

/// The tables a save rebuilds.
pub(crate) struct Tables {
    pub(crate) acct: Rows,
    pub(crate) xacct: Option<Rows>,
    pub(crate) pay: Rows,
    pub(crate) xpay: Option<Rows>,
    pub(crate) cat: Rows,
    pub(crate) trn: Rows,
    pub(crate) split: Option<Rows>,
    pub(crate) xfer: Option<Rows>,
    pub(crate) inv: Option<Rows>,
    pub(crate) bill: Option<Rows>,
    pub(crate) sec: Option<Rows>,
    pub(crate) sp: Option<Rows>,
    pub(crate) bgt: Option<Rows>,
    pub(crate) bgt_itm: Option<Rows>,
    pub(crate) dhd: Rows,
}

/// Saves `book` into a copy of `db` (same encryption and password) and
/// returns the new file, opened: its bytes are [`Database::bytes`]. The
/// copy is read back and must hold the book, or the save is refused.
pub fn save(db: &Database, book: &Book) -> Result<Database, MnySaveError> {
    let mut t = Tables {
        acct: Rows::required(db, "ACCT")?,
        xacct: Rows::load(db, "XACCT")?,
        pay: Rows::required(db, "PAY")?,
        xpay: Rows::load(db, "XPAY")?,
        cat: Rows::required(db, "CAT")?,
        trn: Rows::required(db, "TRN")?,
        split: Rows::load(db, "TRN_SPLIT")?,
        xfer: Rows::load(db, "TRN_XFER")?,
        inv: Rows::load(db, "TRN_INV")?,
        bill: Rows::load(db, "BILL")?,
        sec: Rows::load(db, "SEC")?,
        sp: Rows::load(db, "SP")?,
        bgt: Rows::load(db, "BGT")?,
        bgt_itm: Rows::load(db, "BGT_ITM")?,
        dhd: Rows::required(db, "DHD")?,
    };
    let clock = std::time::Instant::now();
    let lap = |what: &str| {
        if std::env::var_os("MNY_TIMING").is_some() {
            eprintln!("{what}: {:?}", clock.elapsed());
        }
    };
    let base = open(db)?;
    lap("tables loaded");
    // Only into the Money file the data came from: anything else would
    // replace that file's contents.
    if !same_file(&book.info, &base.info) {
        return invalid("these accounts do not come from this Money file; choose the file they were converted from");
    }
    let counters = ids::Counters::read(&t.dhd);
    let book = ids::assign_ids(book, &t, &counters);

    accounts::write(&mut t.acct, &mut t.xacct, &base, &book);

    payees::write(&mut t.pay, &mut t.xpay, &book);

    categories::write(&mut t.cat, &book)?;

    securities::write(&mut t.sec, &mut t.sp, &book);

    transactions::write(&mut t, &base, &book)?;

    scheduled::write(&mut t.bill, &book);

    budgets::write(&mut t.bgt, &mut t.bgt_itm, &book);

    lap("rows built");
    counters.advance(&mut t);

    // Rewrite what changed.
    let mut builder = db.builder()?;
    let all: Vec<&Rows> = [Some(&t.acct), t.xacct.as_ref(), Some(&t.pay), t.xpay.as_ref(), Some(&t.cat), Some(&t.trn)]
        .into_iter()
        .chain([
            t.split.as_ref(),
            t.xfer.as_ref(),
            t.inv.as_ref(),
            t.bill.as_ref(),
            t.sec.as_ref(),
            t.sp.as_ref(),
            t.bgt.as_ref(),
            t.bgt_itm.as_ref(),
            Some(&t.dhd),
        ])
        .flatten()
        .collect();
    let mut rewritten: Vec<String> = Vec::new();
    for r in all {
        if r.changed() {
            builder.rewrite_table(&r.table, &r.rows)?;
            rewritten.push(r.table.name().to_string());
        }
    }
    // Read it back: the structure must be sound (indexes recomputed for the
    // rewritten tables, page ownership everywhere) and the data what was saved.
    lap("tables rewritten");
    let back = builder.reopen()?;
    lap("reopened");
    let names: Vec<&str> = rewritten.iter().map(String::as_str).collect();
    let problems = back.verify_tables(Some(&names))?;
    if let Some(p) = problems.first() {
        return Err(MnySaveError::Mismatch(format!("{} structural problems, first: {p}", problems.len())));
    }
    lap("verified");
    let reread = open(&back)?;
    check::compare(&book, &reread).map_err(MnySaveError::Mismatch)?;
    // Money's cached account balances must agree with the transactions.
    if let Some(p) = accounts::balance_cache_mismatches(&back, &reread)?.first() {
        return Err(MnySaveError::Mismatch(format!("cached balance: {p}")));
    }
    lap("compared");
    Ok(back)
}

/// Whether two books come from the same Money file.
fn same_file(a: &FileInfo, b: &FileInfo) -> bool {
    matches!((&a.money_file, &b.money_file), (Some(x), Some(y)) if x == y)
}
