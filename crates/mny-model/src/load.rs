//! Builds a [`Book`] from the raw Money tables.

use std::collections::HashMap;

use chrono::NaiveDate;
use mny_jet::{Database, Row, Value, ole_date_to_ymd_hms};

use crate::*;

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error(transparent)]
    Jet(#[from] mny_jet::Error),
    #[error("this database is not a Money file (table {0} is missing)")]
    MissingTable(&'static str),
}

pub(crate) fn date(v: &Value) -> Option<NaiveDate> {
    let (y, m, d, ..) = ole_date_to_ymd_hms(v.as_date_serial()?)?;
    NaiveDate::from_ymd_opt(y, m, d)
}

/// Money uses NULL or -1 for "none"; real handles are positive.
pub(crate) fn id(v: &Value) -> Option<i32> {
    v.as_i32().filter(|&x| x > 0)
}

pub(crate) fn text(v: &Value) -> String {
    v.as_str().map(|s| s.trim().to_string()).unwrap_or_default()
}

pub(crate) fn money(v: &Value) -> Amount {
    Amount(v.as_money().unwrap_or(0))
}

pub(crate) fn int(v: &Value, default: i32) -> i32 {
    v.as_i32().unwrap_or(default)
}

/// `szId` looks like `"0        6389"`: a one-character kind prefix, then the
/// right-aligned check number.
pub(crate) fn check_number(raw: &str) -> String {
    let mut chars = raw.chars();
    // The prefix may be any character: slice after it, not after byte 1.
    match (chars.next(), chars.clone().next()) {
        (Some(_), Some(' ')) => chars.as_str().trim().to_string(),
        _ => raw.trim().to_string(),
    }
}

fn rows(db: &Database, name: &str) -> Result<Vec<Row>, LoadError> {
    if !db.has_table(name) {
        return Ok(Vec::new());
    }
    Ok(db.table(name)?.rows(db)?)
}

pub(crate) fn load(db: &Database) -> Result<Book, LoadError> {
    for t in ["ACCT", "TRN", "CAT", "PAY"] {
        if !db.has_table(t) {
            return Err(LoadError::MissingTable(t));
        }
    }
    let mut book = Book::default();

    if let Some(r) = rows(db, "DHD")?.first() {
        book.info = FileInfo {
            default_currency: id(r.get("hcrncDef")),
            lcid: r.get("lcid").as_i32(),
            active_budget: None,
            money_file: r.get("mguidFile").as_str().map(|s| s.trim().to_uppercase()),
        };
    }

    book.currencies = rows(db, "CRNC")?
        .iter()
        .filter_map(|r| {
            Some(Currency {
                id: id(r.get("hcrnc"))?,
                name: text(r.get("szName")),
                iso: text(r.get("szIsoCode")),
                hidden: r.get("fHidden").as_bool(),
                stored_symbol: r.get("rgbFormat").as_bytes().map(Currency::symbol_from_format).unwrap_or_default(),
            })
        })
        .collect();

    book.accounts = rows(db, "ACCT")?
        .iter()
        .filter_map(|r| {
            let limit = money(r.get("amtLimit"));
            Some(Account {
                id: id(r.get("hacct"))?,
                name: text(r.get("szFull")),
                kind: money::codes::account_kind::decode(int(r.get("at"), 0)),
                opening_balance: money(r.get("amtOpen")),
                opened: date(r.get("dtOpen")),
                currency: id(r.get("hcrnc")),
                closed: r.get("fClosed").as_bool(),
                favorite: r.get("fFavorite").as_bool(),
                related: id(r.get("hacctRel")),
                credit_limit: (!limit.is_zero()).then_some(limit),
                number: text(r.get("mNum")),
                comment: text(r.get("mComment")),
                flags: int(r.get("grfFlags"), 0) as u32,
                loan: loan_terms(|c| r.get(c)),
            })
        })
        .collect();

    load_categories(db, &mut book)?;

    book.payees = rows(db, "PAY")?
        .iter()
        .filter_map(|r| Some(Payee { id: id(r.get("hpay"))?, name: text(r.get("szFull")), hidden: r.get("fHidden").as_bool() }))
        .collect();
    book.payees.sort_by_key(|p| p.name.to_lowercase());

    book.securities = rows(db, "SEC")?
        .iter()
        .filter_map(|r| Some(Security { id: id(r.get("hsec"))?, name: text(r.get("szFull")), symbol: text(r.get("szSymbol")) }))
        .collect();
    for r in rows(db, "SP")? {
        let (Some(sec), Some(d), Some(p)) = (id(r.get("hsec")), date(r.get("dt")), r.get("dPrice").as_f64()) else {
            continue;
        };
        book.prices.entry(sec).or_default().push((d, p));
    }
    for v in book.prices.values_mut() {
        v.sort_by_key(|(d, _)| *d);
    }

    for r in rows(db, "CRNC_EXCHG")? {
        let (Some(from), Some(to), Some(rate)) = (id(r.get("hcrncFrom")), id(r.get("hcrncTo")), r.get("rate").as_f64()) else {
            continue;
        };
        if rate <= 0.0 {
            continue;
        }
        let (from, to, rate) = if r.get("fReversed").as_bool() { (to, from, rate) } else { (from, to, rate) };
        let d = date(r.get("dt")).unwrap_or(NaiveDate::MIN);
        let e = book.rates.entry((from, to)).or_insert((d, rate));
        if d >= e.0 {
            *e = (d, rate);
        }
    }

    load_transactions(db, &mut book)?;
    load_budgets(db, &mut book)?;
    book.reindex();
    Ok(book)
}

fn load_categories(db: &Database, book: &mut Book) -> Result<(), LoadError> {
    struct Raw {
        id: i32,
        name: String,
        parent: Option<i32>,
        level: i32,
        hidden: bool,
        tax: bool,
    }
    let raw: Vec<Raw> = rows(db, "CAT")?
        .iter()
        .filter_map(|r| {
            Some(Raw {
                id: id(r.get("hcat"))?,
                name: text(r.get("szFull")),
                parent: id(r.get("hcatParent")),
                level: int(r.get("nLevel"), 0),
                hidden: r.get("fHidden").as_bool(),
                tax: r.get("fTax").as_bool(),
            })
        })
        .collect();

    // Roots (level 0) are INCOME and EXPENSE. Identify income by name in the
    // common localisations, falling back to the lower handle.
    let mut roots: Vec<&Raw> = raw.iter().filter(|c| c.level == 0).collect();
    roots.sort_by_key(|c| c.id);
    const INCOME_NAMES: [&str; 6] = ["INCOME", "REVENUS", "EINNAHMEN", "INGRESOS", "ENTRATE", "INKOMSTEN"];
    let income_root = roots.iter().find(|c| INCOME_NAMES.iter().any(|n| c.name.to_uppercase().starts_with(n))).or(roots.first()).map(|c| c.id);

    let parent_of: HashMap<i32, Option<i32>> = raw.iter().map(|c| (c.id, c.parent)).collect();
    let root_of = |mut cid: i32| -> i32 {
        for _ in 0..16 {
            match parent_of.get(&cid).copied().flatten() {
                Some(p) => cid = p,
                None => break,
            }
        }
        cid
    };

    book.categories = raw
        .iter()
        .map(|c| Category {
            id: c.id,
            name: c.name.clone(),
            parent: c.parent,
            level: c.level,
            kind: if Some(root_of(c.id)) == income_root { CategoryKind::Income } else { CategoryKind::Expense },
            hidden: c.hidden,
            tax_related: c.tax,
        })
        .collect();
    Ok(())
}

fn load_transactions(db: &Database, book: &mut Book) -> Result<(), LoadError> {
    let known_accounts: std::collections::HashSet<i32> = book.accounts.iter().map(|a| a.id).collect();

    // Split structure: parent -> [(order, child)].
    let mut children_of: HashMap<i32, Vec<(i32, i32)>> = HashMap::new();
    for r in rows(db, "TRN_SPLIT")? {
        if let (Some(child), Some(parent)) = (id(r.get("htrn")), id(r.get("htrnParent"))) {
            children_of.entry(parent).or_default().push((int(r.get("iSplit"), 0), child));
        }
    }

    let mut trades: HashMap<i32, (f64, f64, Amount)> = HashMap::new();
    for r in rows(db, "TRN_INV")? {
        if let Some(h) = id(r.get("htrn")) {
            let qty = r.get("qty").as_f64().unwrap_or(0.0);
            let px = r.get("dPrice").as_f64().unwrap_or(0.0);
            trades.insert(h, (qty, px, money(r.get("amtCmn"))));
        }
    }

    let trn_rows = rows(db, "TRN")?;
    let mut by_id: HashMap<i32, &Row> = HashMap::with_capacity(trn_rows.len());
    for r in &trn_rows {
        if let Some(h) = id(r.get("htrn")) {
            by_id.insert(h, r);
        }
    }

    let make_split = |r: &Row| Split {
        id: int(r.get("htrn"), 0),
        category: id(r.get("hcat")),
        transfer: id(r.get("hacctLink")),
        peer: None,
        amount: money(r.get("amt")),
        memo: text(r.get("mMemo")),
    };

    let make_txn = |r: &Row, h: i32, acct: i32, d: NaiveDate| -> Transaction {
        let mut splits: Vec<Split> = Vec::new();
        if let Some(kids) = children_of.get(&h) {
            let mut kids = kids.clone();
            kids.sort();
            splits = kids.iter().filter_map(|(_, c)| by_id.get(c).map(|r| make_split(r))).collect();
        }
        let act = int(r.get("act"), -1);
        let trade = (act > 0).then(|| {
            let (quantity, price, commission) = trades.get(&h).copied().unwrap_or_default();
            Trade { action: money::codes::invest_action::decode(act), quantity, price, commission }
        });
        Transaction {
            trade,
            id: h,
            account: acct,
            date: d,
            amount: money(r.get("amt")),
            payee: id(r.get("lHpay")),
            category: id(r.get("hcat")),
            transfer: id(r.get("hacctLink")),
            peer: None,
            memo: text(r.get("mMemo")),
            number: check_number(r.get("szId").as_str().unwrap_or("")),
            status: money::codes::status::decode(int(r.get("cs"), 0)),
            splits,
            security: id(r.get("hsec")),
            flags: int(r.get("grftt"), 0) as u32,
        }
    };

    let mut templates: HashMap<i32, Transaction> = HashMap::new();
    let mut posted = Vec::with_capacity(trn_rows.len());
    let mut skipped = 0;
    for r in &trn_rows {
        let Some(h) = id(r.get("htrn")) else { continue };
        let flags = int(r.get("grftt"), 0) as u32;
        if flags & grftt::SPLIT_CHILD != 0 {
            continue; // attached to its parent
        }
        if flags & grftt::LOAN_PATTERN != 0 {
            continue; // loan wizard pattern, never posted
        }
        let scheduled = int(r.get("frq"), -1) != -1 || flags & grftt::SCHEDULED != 0;
        let acct = id(r.get("hacct")).filter(|a| known_accounts.contains(a));
        let Some(acct) = acct else {
            skipped += 1;
            continue;
        };
        let d = date(r.get("dt"));
        if scheduled {
            let d = d.unwrap_or(NaiveDate::MIN);
            templates.insert(h, make_txn(r, h, acct, d));
            continue;
        }
        let Some(d) = d else {
            skipped += 1;
            continue;
        };
        posted.push(make_txn(r, h, acct, d));
    }
    link_transfers(&mut posted, &rows(db, "TRN_XFER")?);
    posted.sort_by_key(|t| (t.date, t.id));
    book.transactions = posted;
    book.skipped = skipped;

    book.scheduled = rows(db, "BILL")?
        .iter()
        .filter_map(|r| {
            let template = templates.get(&id(r.get("lHtrn"))?)?.clone();
            let frequency = Frequency { code: int(r.get("frq"), 3), count: r.get("cFrqInst").as_f64().unwrap_or(1.0) };
            let start = date(r.get("dt"));
            let next_index = int(r.get("iinstNextUnpaid"), 0).max(0);
            // 2200-12-31 is Money's "no end date".
            let end_date = date(r.get("dtMax")).filter(|d| d.year_ce().1 < 2200);
            let max_count = r.get("cInstMax").as_i32().filter(|&n| n > 0);
            let mut next_date = start.and_then(|s| frequency.occurrence(s, next_index));
            let finished =
                next_date.is_none() || max_count.is_some_and(|m| next_index >= m) || matches!((next_date, end_date), (Some(n), Some(e)) if n > e);
            if finished {
                next_date = None;
            }
            Some(Scheduled {
                id: id(r.get("hbill"))?,
                template,
                frequency,
                start,
                next_index,
                next_date,
                end_date,
                max_count,
                status: int(r.get("st"), 0),
                finished,
                auto_enter: r.get("cDaysAutoEnter").as_i32().and_then(|n| u32::try_from(n).ok()),
            })
        })
        .collect();
    book.scheduled.sort_by_key(|s| (s.finished, s.next_date));
    Ok(())
}

use chrono::Datelike;

/// Links the two legs of each transfer (`TRN_XFER`). When one leg is a split
/// line (loan payments), the line points at the other leg and that leg
/// points at the split's parent.
fn link_transfers(posted: &mut [Transaction], pairs: &[Row]) {
    let mut top: HashMap<i32, usize> = HashMap::new();
    let mut line: HashMap<i32, (usize, usize)> = HashMap::new();
    for (i, t) in posted.iter().enumerate() {
        top.insert(t.id, i);
        for (k, s) in t.splits.iter().enumerate() {
            line.insert(s.id, (i, k));
        }
    }
    for r in pairs {
        let (Some(a), Some(b)) = (id(r.get("htrnFrom")), id(r.get("htrnLink"))) else { continue };
        match (top.get(&a), top.get(&b), line.get(&a), line.get(&b)) {
            (Some(&ia), Some(&ib), _, _) => {
                posted[ia].peer = Some(b);
                posted[ib].peer = Some(a);
            }
            (Some(&it), None, _, Some(&(ip, k))) | (None, Some(&it), Some(&(ip, k)), _) => {
                let leg = posted[it].id;
                let parent = posted[ip].id;
                posted[ip].splits[k].peer = Some(leg);
                posted[it].peer = Some(parent);
            }
            _ => {}
        }
    }
}

fn load_budgets(db: &Database, book: &mut Book) -> Result<(), LoadError> {
    let mut items: HashMap<i32, Vec<BudgetItem>> = HashMap::new();
    for r in rows(db, "BGT_ITM")? {
        let Some(b) = id(r.get("hbgt")) else { continue };
        let mut monthly = [None; 12];
        for (m, slot) in monthly.iter_mut().enumerate() {
            let v = r.get(&format!("amt{}", m + 1));
            if !v.is_null() {
                *slot = Some(money(v));
            }
        }
        items.entry(b).or_default().push(BudgetItem {
            category: id(r.get("hcat")),
            name: text(r.get("szFull")),
            frequency: Frequency { code: int(r.get("frq"), 3), count: r.get("cFrqInst").as_f64().unwrap_or(1.0) },
            amount_per_period: money(r.get("amtPerFrq")),
            monthly,
        });
    }
    book.budgets = rows(db, "BGT")?
        .iter()
        .filter_map(|r| {
            let bid = id(r.get("hbgt"))?;
            let mut name = text(r.get("szFull"));
            if name.chars().any(|c| c.is_control()) {
                name.clear();
            }
            Some(Budget {
                id: bid,
                name,
                start: date(r.get("dtStart")),
                end: date(r.get("dtEnd")),
                modified: date(r.get("dtSerial")),
                simple: r.get("fSimple").as_bool(),
                items: items.remove(&bid).unwrap_or_default(),
            })
        })
        .collect();
    Ok(())
}

/// Loan terms of an `ACCT` row (`frq` and `iPmtMax` set by the loan wizard).
pub(crate) fn loan_terms<'a>(get: impl Fn(&str) -> &'a Value) -> Option<loan::LoanTerms> {
    let frq = get("frq").as_i32()?;
    let payments = get("iPmtMax").as_i32()?;
    if frq < 0 || payments <= 0 {
        return None;
    }
    let count = |col: &str| get(col).as_f64().filter(|c| *c > 0.0).unwrap_or(1.0);
    let frequency = Frequency { code: frq, count: count("cFrqInst") };
    let compounding = match get("frqCpd").as_i32() {
        Some(c) if c >= 0 => Frequency { code: c, count: count("cFrqInstCpd") },
        _ => frequency,
    };
    Some(loan::LoanTerms {
        rate: get("rateUser").as_f64().unwrap_or(0.0),
        frequency,
        compounding,
        payments,
        payment: money(get("amtPI")).abs(),
        total_payment: money(get("amtPayment")).abs(),
        balloon: money(get("amtBalloon")).abs(),
        interest_category: id(get("hcatInterest")),
        lent: get("fLent").as_bool(),
    })
}

#[cfg(test)]
mod tests {
    use super::check_number;

    #[test]
    fn check_numbers() {
        assert_eq!(check_number("0        6389"), "6389");
        assert_eq!(check_number("6389"), "6389");
        // A damaged file: a multi-byte prefix must not panic.
        assert_eq!(check_number("\u{f530}   12"), "12");
        assert_eq!(check_number("é"), "é");
        assert_eq!(check_number(""), "");
    }
}
