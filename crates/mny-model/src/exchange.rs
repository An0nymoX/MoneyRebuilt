//! Statement import (QIF, OFX/QFX) and export (CSV, QIF).
//!
//! Import is two-step, like Money's: [`parse`] reads a file into
//! [`Imported`] entries, [`Book::import_preview`] matches them against the
//! register (duplicates, categories), then [`Book::import`] records the
//! entries the user kept.

use chrono::{Datelike, NaiveDate};

use crate::edit::{EditResult, LineInput, Target, TxnInput};
use crate::report::Period;
use crate::*;

/// Day/month order of dates in a QIF file (QIF does not say).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
    DayMonth,
    MonthDay,
}

/// One statement entry as read from a file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Imported {
    pub date: Option<NaiveDate>,
    pub amount: Amount,
    pub payee: String,
    pub memo: String,
    pub number: String,
    /// QIF category path (`Food:Groceries`), without transfers.
    pub category: Option<String>,
    /// QIF transfer account (`[Savings]`).
    pub transfer: Option<String>,
    pub status: Option<Status>,
    /// Bank's transaction id (OFX `FITID`).
    pub fitid: Option<String>,
    pub splits: Vec<ImportedSplit>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportedSplit {
    pub category: Option<String>,
    pub transfer: Option<String>,
    pub amount: Amount,
    pub memo: String,
}

/// Reads a statement; the format is detected from the content.
pub fn parse(text: &str, order: DateOrder) -> Result<Vec<Imported>, String> {
    let head = text.trim_start_matches('\u{feff}').trim_start();
    if head.starts_with("OFXHEADER") || head.starts_with("<?xml") || head.contains("<OFX>") || head.to_uppercase().contains("<OFX>") {
        parse_ofx(text)
    } else if head.starts_with('!') {
        parse_qif(text, order)
    } else {
        Err("unknown file format (expected QIF or OFX)".into())
    }
}

// ---- QIF ---------------------------------------------------------------------

fn qif_date(s: &str, order: DateOrder) -> Option<NaiveDate> {
    // Forms: 12/31/2004, 31/12/04, 1/ 2'05, 2004-12-31, 31.12.2004.
    let s = s.trim().replace(' ', "");
    let parts: Vec<&str> = s.split(['/', '\'', '-', '.']).filter(|p| !p.is_empty()).collect();
    let nums: Vec<i32> = parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (a, b, c) = match nums.as_slice() {
        [a, b, c] => (*a, *b, *c),
        _ => return None,
    };
    if parts[0].len() == 4 {
        return NaiveDate::from_ymd_opt(a, b as u32, c as u32);
    }
    let year = if parts[2].len() <= 2 {
        // `'` marks 2000s in Quicken files; otherwise 00–49 → 2000s.
        if s.contains('\'') || c < 50 { 2000 + c } else { 1900 + c }
    } else {
        c
    };
    let (d, m) = match order {
        DateOrder::DayMonth if b <= 12 => (a, b),
        DateOrder::MonthDay if a <= 12 => (b, a),
        // The order given cannot be right: try the other one.
        DateOrder::DayMonth => (b, a),
        DateOrder::MonthDay => (a, b),
    };
    NaiveDate::from_ymd_opt(year, m as u32, d as u32)
}

/// Splits a QIF `L`/`S` field into category and transfer account.
fn qif_target(s: &str) -> (Option<String>, Option<String>) {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix('[') {
        let name = inner.split(']').next().unwrap_or("").trim();
        return (None, (!name.is_empty()).then(|| name.to_string()));
    }
    // "Category/Class": the class is dropped.
    let cat = s.split('/').next().unwrap_or("").trim();
    ((!cat.is_empty()).then(|| cat.to_string()), None)
}

pub fn parse_qif(text: &str, order: DateOrder) -> Result<Vec<Imported>, String> {
    let mut out = Vec::new();
    let mut cur = Imported::default();
    let mut in_bank = false;
    let mut touched = false;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix('!') {
            let h = header.trim().to_lowercase();
            in_bank = h.starts_with("type:bank") || h.starts_with("type:cash") || h.starts_with("type:ccard") || h.starts_with("type:oth");
            continue;
        }
        if !in_bank {
            continue;
        }
        let (code, val) = line.split_at(line.char_indices().nth(1).map_or(line.len(), |(i, _)| i));
        let val = val.trim();
        match code {
            "^" => {
                if touched {
                    out.push(std::mem::take(&mut cur));
                }
                touched = false;
                continue;
            }
            "D" => cur.date = qif_date(val, order),
            "T" | "U" => cur.amount = Amount::parse(val).ok_or_else(|| format!("bad amount “{val}”"))?,
            "P" => cur.payee = val.to_string(),
            "M" => cur.memo = val.to_string(),
            "N" => cur.number = val.to_string(),
            "C" => {
                cur.status = Some(match val {
                    "X" | "R" => Status::Reconciled,
                    "*" | "c" | "C" => Status::Cleared,
                    _ => Status::Uncleared,
                })
            }
            "L" => (cur.category, cur.transfer) = qif_target(val),
            "S" => {
                let (category, transfer) = qif_target(val);
                cur.splits.push(ImportedSplit { category, transfer, ..Default::default() });
            }
            "E" => {
                if let Some(s) = cur.splits.last_mut() {
                    s.memo = val.to_string();
                }
            }
            "$" => {
                if let Some(s) = cur.splits.last_mut() {
                    s.amount = Amount::parse(val).ok_or_else(|| format!("bad split amount “{val}”"))?;
                }
            }
            _ => {}
        }
        touched = true;
    }
    if touched {
        out.push(cur);
    }
    if out.iter().any(|i| i.date.is_none()) {
        return Err("some entries have no readable date".into());
    }
    Ok(out)
}

// ---- OFX ---------------------------------------------------------------------

/// Value of `<TAG>` in an OFX block (SGML: unclosed; XML: closed).
fn ofx_field(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let upper = block.to_uppercase();
    let start = upper.find(&open)? + open.len();
    let rest = &block[start..];
    let end = rest.find('<').unwrap_or(rest.len());
    let v = decode_entities(rest[..end].trim());
    (!v.is_empty()).then_some(v)
}

fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn ofx_date(s: &str) -> Option<NaiveDate> {
    let d = s.get(..8)?;
    NaiveDate::parse_from_str(d, "%Y%m%d").ok()
}

pub fn parse_ofx(text: &str) -> Result<Vec<Imported>, String> {
    let upper = text.to_uppercase();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = upper[pos..].find("<STMTTRN>") {
        let start = pos + i + "<STMTTRN>".len();
        let end = upper[start..].find("</STMTTRN>").or_else(|| upper[start..].find("<STMTTRN>")).map_or(text.len(), |e| start + e);
        let block = &text[start..end];
        let amount = ofx_field(block, "TRNAMT").ok_or("an entry has no amount")?;
        let name = ofx_field(block, "NAME").or_else(|| ofx_field(block, "PAYEE")).unwrap_or_default();
        out.push(Imported {
            date: ofx_field(block, "DTPOSTED").as_deref().and_then(ofx_date),
            amount: Amount::parse(&amount).ok_or_else(|| format!("bad amount “{amount}”"))?,
            payee: name,
            memo: ofx_field(block, "MEMO").unwrap_or_default(),
            number: ofx_field(block, "CHECKNUM").unwrap_or_default(),
            fitid: ofx_field(block, "FITID"),
            status: Some(Status::Cleared),
            ..Default::default()
        });
        pos = end;
    }
    if out.is_empty() && !upper.contains("<OFX>") {
        return Err("not an OFX statement".into());
    }
    if out.iter().any(|i| i.date.is_none()) {
        return Err("some entries have no readable date".into());
    }
    Ok(out)
}

// ---- matching and import -----------------------------------------------------

/// An imported entry prepared for the register.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportRow {
    pub item: Imported,
    /// An existing transaction that looks like the same one.
    pub duplicate: Option<TxnId>,
    /// Where the entry goes (from the file, or the payee's last use).
    pub target: Target,
    /// Whether to record it (false for likely duplicates).
    pub include: bool,
}

impl Book {
    /// Finds a category from a QIF path such as `Food:Groceries`
    /// (case- and accent-insensitive; ` : ` or `:` separators).
    pub fn category_from_path(&self, path: &str) -> Option<CategoryId> {
        let want: Vec<String> = path.split(':').map(|p| fold(p.trim())).filter(|p| !p.is_empty()).collect();
        if want.is_empty() {
            return None;
        }
        self.categories.iter().filter(|c| c.level > 0).find_map(|c| {
            let have: Vec<String> = self.category_path(c.id).split(':').map(|p| fold(p.trim())).collect();
            (have == want).then_some(c.id)
        })
    }

    fn account_by_name(&self, name: &str) -> Option<AccountId> {
        let n = fold(name.trim());
        self.accounts.iter().find(|a| fold(&a.name) == n).map(|a| a.id)
    }

    fn import_target(&self, account: AccountId, category: Option<&str>, transfer: Option<&str>) -> Target {
        if let Some(a) = transfer.and_then(|t| self.account_by_name(t)).filter(|a| *a != account) {
            return Target::Transfer(a);
        }
        category.and_then(|c| self.category_from_path(c)).map_or(Target::None, Target::Category)
    }

    /// Matches imported entries with the register of `account`: an entry
    /// with the same amount within 4 days of an unmatched transaction is a
    /// likely duplicate; categories come from the file, or else from the
    /// payee's last transaction (AutoComplete).
    pub fn import_preview(&self, account: AccountId, items: Vec<Imported>) -> Vec<ImportRow> {
        let mut taken: std::collections::HashSet<TxnId> = Default::default();
        items
            .into_iter()
            .map(|item| {
                let date = item.date.unwrap_or_default();
                let duplicate = self
                    .transactions_for(account)
                    .filter(|t| t.amount == item.amount && !taken.contains(&t.id))
                    .filter(|t| (t.date - date).num_days().abs() <= 4)
                    .min_by_key(|t| (t.date - date).num_days().abs())
                    .map(|t| t.id);
                if let Some(d) = duplicate {
                    taken.insert(d);
                }
                let mut target = self.import_target(account, item.category.as_deref(), item.transfer.as_deref());
                if target == Target::None && item.splits.is_empty() && !item.payee.is_empty() {
                    if let Some(last) = self.last_for_payee(&item.payee, account) {
                        if last.lines.is_empty() {
                            target = last.target;
                        }
                    }
                }
                ImportRow { include: duplicate.is_none(), item, duplicate, target }
            })
            .collect()
    }

    /// Records the included rows in `account`; returns how many.
    pub fn import(&mut self, account: AccountId, rows: &[ImportRow]) -> EditResult<usize> {
        let mut n = 0;
        for r in rows.iter().filter(|r| r.include) {
            let i = &r.item;
            let mut input = TxnInput::new(account, i.date.unwrap_or_default(), i.amount);
            input.payee = i.payee.clone();
            input.memo = i.memo.clone();
            input.number = i.number.clone();
            input.status = i.status.unwrap_or(Status::Cleared);
            if i.splits.is_empty() {
                input.target = r.target.clone();
            } else {
                input.lines = i
                    .splits
                    .iter()
                    .map(|s| LineInput {
                        target: self.import_target(account, s.category.as_deref(), s.transfer.as_deref()),
                        amount: s.amount,
                        memo: s.memo.clone(),
                    })
                    .collect();
            }
            // A transfer leg that the other account's statement also lists
            // would be counted twice: those come in as uncategorised.
            if let Target::Transfer(other) = input.target {
                let dup = self
                    .transactions_for(other)
                    .any(|t| t.transfer == Some(account) && t.amount == -input.amount && (t.date - input.date).num_days().abs() <= 4);
                if dup {
                    input.target = Target::None;
                }
            }
            self.add_transaction(&input)?;
            n += 1;
        }
        Ok(n)
    }
}

/// Lower-cases and strips common accents.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ä' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

// ---- export ------------------------------------------------------------------

fn csv_field(s: &str, sep: char) -> String {
    if s.contains(sep) || s.contains('"') || s.contains('\n') { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// Transactions of `accounts` (all when empty) within `period`, as CSV.
/// With a comma decimal separator the fields are separated by `;`, as
/// spreadsheets in those locales expect. Split lines get their own rows.
pub fn export_csv(book: &Book, accounts: &[AccountId], period: Option<Period>, decimal: char) -> String {
    let sep = if decimal == ',' { ';' } else { ',' };
    let num = |a: Amount| a.format(decimal, None);
    let mut out = String::new();
    let header = ["Date", "Account", "Number", "Payee", "Category", "Memo", "Amount", "Status"];
    out.push_str(&header.join(&sep.to_string()));
    out.push_str("\r\n");
    for t in &book.transactions {
        if !accounts.is_empty() && !accounts.contains(&t.account) {
            continue;
        }
        if period.is_some_and(|p| !p.contains(t.date)) {
            continue;
        }
        let acct = book.account(t.account).map_or("", |a| a.name.as_str());
        let status = match t.status {
            Status::Uncleared => "",
            Status::Cleared => "C",
            Status::Reconciled => "R",
        };
        let mut row = |category: String, memo: &str, amount: Amount| {
            let fields = [
                t.date.format("%Y-%m-%d").to_string(),
                acct.to_string(),
                t.number.clone(),
                book.payee_name(t.payee).to_string(),
                category,
                memo.to_string(),
                num(amount),
                status.to_string(),
            ];
            let line: Vec<String> = fields.iter().map(|f| csv_field(f, sep)).collect();
            out.push_str(&line.join(&sep.to_string()));
            out.push_str("\r\n");
        };
        if t.splits.is_empty() {
            row(book.category_label(t), &t.memo, t.amount);
        } else {
            for s in &t.splits {
                let label = match (s.category, s.transfer) {
                    (_, Some(a)) => format!("Transfer: {}", book.account(a).map_or("?", |a| a.name.as_str())),
                    (Some(c), None) => book.category_path(c),
                    _ => String::new(),
                };
                row(label, if s.memo.is_empty() { &t.memo } else { &s.memo }, s.amount);
            }
        }
    }
    out
}

fn qif_category(book: &Book, category: Option<CategoryId>, transfer: Option<AccountId>) -> Option<String> {
    if let Some(a) = transfer {
        return book.account(a).map(|a| format!("[{}]", a.name));
    }
    category.map(|c| book.category_path(c).replace(" : ", ":"))
}

/// One account's register as QIF (`!Type:Bank`), dates in `order`.
pub fn export_qif(book: &Book, account: AccountId, order: DateOrder) -> String {
    let kind = match book.account(account).map(|a| a.kind) {
        Some(AccountKind::CreditCard) => "CCard",
        Some(AccountKind::Cash) => "Cash",
        Some(AccountKind::Asset) => "Oth A",
        Some(AccountKind::Loan | AccountKind::Liability) => "Oth L",
        _ => "Bank",
    };
    let date = |d: NaiveDate| match order {
        DateOrder::DayMonth => format!("{:02}/{:02}/{}", d.day(), d.month(), d.year()),
        DateOrder::MonthDay => format!("{:02}/{:02}/{}", d.month(), d.day(), d.year()),
    };
    let amt = |a: Amount| a.format('.', None);
    let mut out = format!("!Type:{kind}\r\n");
    for t in book.transactions_for(account) {
        out.push_str(&format!("D{}\r\nT{}\r\n", date(t.date), amt(t.amount)));
        match t.status {
            Status::Cleared => out.push_str("C*\r\n"),
            Status::Reconciled => out.push_str("CX\r\n"),
            Status::Uncleared => {}
        }
        if !t.number.is_empty() {
            out.push_str(&format!("N{}\r\n", t.number));
        }
        if t.payee.is_some() {
            out.push_str(&format!("P{}\r\n", book.payee_name(t.payee)));
        }
        if !t.memo.is_empty() {
            out.push_str(&format!("M{}\r\n", t.memo));
        }
        if let Some(l) = qif_category(book, t.category, t.transfer) {
            out.push_str(&format!("L{l}\r\n"));
        }
        for s in &t.splits {
            out.push_str(&format!("S{}\r\n", qif_category(book, s.category, s.transfer).unwrap_or_default()));
            if !s.memo.is_empty() {
                out.push_str(&format!("E{}\r\n", s.memo));
            }
            out.push_str(&format!("${}\r\n", amt(s.amount)));
        }
        out.push_str("^\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const QIF: &str = "!Type:Bank\r\nD15/10/2026\r\nT-12.50\r\nPBoulangerie\r\nLAlimentation:Courses\r\nC*\r\n^\r\nD16/10'26\r\nT-100.00\r\nPHyper\r\nSAlimentation:Courses\r\n$-60.00\r\nSTransports:Carburant\r\nEPlein\r\n$-40.00\r\n^\r\nD17/10/2026\r\nT200.00\r\nL[Livret A]\r\n^\r\n";

    const OFX: &str = "OFXHEADER:100\nDATA:OFXSGML\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><BANKTRANLIST>\n<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261020120000<TRNAMT>-45,90<FITID>A1<NAME>EDF &amp; Co<MEMO>Facture</STMTTRN>\n<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20261025<TRNAMT>2500.00<FITID>A2<NAME>Salaire\n</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";

    #[test]
    fn reads_qif() {
        let items = parse(QIF, DateOrder::DayMonth).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].date, NaiveDate::from_ymd_opt(2026, 10, 15));
        assert_eq!(items[0].amount, Amount(-125_000));
        assert_eq!(items[0].category.as_deref(), Some("Alimentation:Courses"));
        assert_eq!(items[0].status, Some(Status::Cleared));
        assert_eq!(items[1].date, NaiveDate::from_ymd_opt(2026, 10, 16));
        assert_eq!(items[1].splits.len(), 2);
        assert_eq!(items[1].splits[1].memo, "Plein");
        assert_eq!(items[2].transfer.as_deref(), Some("Livret A"));
    }

    #[test]
    fn reads_ofx_sgml() {
        let items = parse(OFX, DateOrder::DayMonth).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].date, NaiveDate::from_ymd_opt(2026, 10, 20));
        assert_eq!(items[0].amount, Amount(-459_000));
        assert_eq!(items[0].payee, "EDF & Co");
        assert_eq!(items[0].fitid.as_deref(), Some("A1"));
        assert_eq!(items[1].amount, Amount::from_units(2500));
    }

    #[test]
    fn swaps_impossible_date_order() {
        assert_eq!(qif_date("12/31/2004", DateOrder::DayMonth), NaiveDate::from_ymd_opt(2004, 12, 31));
        assert_eq!(qif_date("2004-12-31", DateOrder::MonthDay), NaiveDate::from_ymd_opt(2004, 12, 31));
        assert_eq!(qif_date(" 1/ 2'05", DateOrder::MonthDay), NaiveDate::from_ymd_opt(2005, 1, 2));
    }
}
