//! Finding transactions across accounts, and changing many at once (Money's
//! "Rechercher et remplacer").

use std::collections::HashSet;

use chrono::NaiveDate;

use crate::edit::EditResult;
use crate::*;

/// Lower-cases and strips accents, for forgiving search.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            c => out.push(c),
        }
    }
    out
}

/// Which way the money goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Any,
    /// Money out, transfers excluded.
    Payments,
    /// Money in, transfers excluded.
    Deposits,
    Transfers,
}

/// What to look for. Every criterion set must match.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// Words found in the payee, memo, number or category (all of them, in
    /// any order, accents and case ignored). A word that is a number also
    /// matches amounts of that size.
    pub text: String,
    pub account: Option<AccountId>,
    /// This category or one of its subcategories (split lines included).
    pub category: Option<CategoryId>,
    pub payee: Option<PayeeId>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Bounds on the size of the amount (sign ignored).
    pub min: Option<Amount>,
    pub max: Option<Amount>,
    pub kind: Kind,
    pub status: Option<Status>,
}

/// The transactions matching `q`, in date order. Each leg of a transfer is
/// an entry of its own register, so both can be found.
pub fn find(book: &Book, q: &Query) -> Vec<TxnId> {
    let words: Vec<(String, Option<Amount>)> =
        q.text.split_whitespace().map(|w| (fold(w), Amount::parse(w).filter(|_| w.chars().any(|c| c.is_ascii_digit())).map(Amount::abs))).collect();
    let within: Option<HashSet<CategoryId>> = q.category.map(|c| book.category_subtree(c).into_iter().collect());
    let mut out = Vec::new();
    for t in &book.transactions {
        if q.account.is_some_and(|a| a != t.account)
            || q.payee.is_some_and(|p| t.payee != Some(p))
            || q.from.is_some_and(|d| t.date < d)
            || q.to.is_some_and(|d| t.date > d)
            || q.status.is_some_and(|s| t.status != s)
            || q.min.is_some_and(|m| t.amount.abs() < m.abs())
            || q.max.is_some_and(|m| t.amount.abs() > m.abs())
        {
            continue;
        }
        let ok_kind = match q.kind {
            Kind::Any => true,
            Kind::Payments => t.transfer.is_none() && t.amount.is_negative(),
            Kind::Deposits => t.transfer.is_none() && t.amount > Amount::ZERO,
            Kind::Transfers => t.transfer.is_some() || t.splits.iter().any(|s| s.transfer.is_some()),
        };
        if !ok_kind {
            continue;
        }
        if let Some(within) = &within {
            let hit = t.category.is_some_and(|c| within.contains(&c)) || t.splits.iter().any(|s| s.category.is_some_and(|c| within.contains(&c)));
            if !hit {
                continue;
            }
        }
        if !words.is_empty() {
            let hay = haystack(book, t);
            let amounts = || std::iter::once(t.amount.abs()).chain(t.splits.iter().map(|s| s.amount.abs()));
            if !words.iter().all(|(w, a)| hay.contains(w.as_str()) || a.is_some_and(|a| amounts().any(|x| x == a))) {
                continue;
            }
        }
        out.push(t.id);
    }
    out
}

/// Folded text a transaction can be found by.
fn haystack(book: &Book, t: &Transaction) -> String {
    let mut s = String::new();
    for part in [book.payee_name(t.payee), &t.memo, &t.number] {
        s.push_str(part);
        s.push('\n');
    }
    s.push_str(&book.category_label(t));
    for line in &t.splits {
        s.push('\n');
        s.push_str(&line.memo);
        if let Some(c) = line.category {
            s.push('\n');
            s.push_str(&book.category_path(c));
        }
    }
    fold(&s)
}

/// What a bulk change did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bulk {
    pub changed: usize,
    /// Entries the change does not apply to (investment entries, transfers
    /// for a category, splits without a matching line).
    pub skipped: usize,
    /// Entries left unchanged because they are Reconciled (or belong to a
    /// Transfer or split with a Reconciled Leg).
    pub reconciled: usize,
}

impl Book {
    /// Each transaction to edit for `ids` once: transfer legs and split
    /// lines are edited through their root.
    fn roots(&self, ids: &[TxnId]) -> Vec<TxnId> {
        let mut seen = HashSet::new();
        ids.iter().filter_map(|&id| self.editable_root(id)).filter(|r| seen.insert(*r)).collect()
    }

    /// Puts the transactions in category `to`. With `from`, only what is in
    /// `from` (or a subcategory) changes — for splits, the matching lines.
    /// Without it, splits are left alone.
    pub fn bulk_set_category(&mut self, ids: &[TxnId], from: Option<CategoryId>, to: CategoryId) -> EditResult<Bulk> {
        self.category(to).ok_or(EditError::UnknownCategory)?;
        let within: Option<HashSet<CategoryId>> = from.map(|f| self.category_subtree(f).into_iter().collect());
        let inside = |c: Option<CategoryId>| match (&within, c) {
            (None, _) => true,
            (Some(w), Some(c)) => w.contains(&c),
            (Some(_), None) => false,
        };
        let mut r = Bulk::default();
        for root in self.roots(ids) {
            let t = self.txn(root).ok_or(EditError::UnknownTransaction)?;
            if t.trade.is_some() || (t.splits.is_empty() && t.transfer.is_some()) {
                r.skipped += 1;
                continue;
            }
            let mut input = self.input_from(t);
            if input.lines.is_empty() {
                if !inside(t.category) {
                    r.skipped += 1;
                    continue;
                }
                if t.category == Some(to) {
                    continue;
                }
                input.target = Target::Category(to);
            } else {
                let mut any = false;
                for l in &mut input.lines {
                    if let Target::Category(c) = l.target
                        && within.is_some()
                        && inside(Some(c))
                        && c != to
                    {
                        l.target = Target::Category(to);
                        any = true;
                    }
                }
                if !any {
                    r.skipped += 1;
                    continue;
                }
            }
            self.update_transaction(root, &input)?;
            r.changed += 1;
        }
        Ok(r)
    }

    /// Gives the transactions payee `name` (created if new; empty: none).
    pub fn bulk_set_payee(&mut self, ids: &[TxnId], name: &str) -> EditResult<Bulk> {
        let name = name.trim();
        let mut r = Bulk::default();
        for root in self.roots(ids) {
            let t = self.txn(root).ok_or(EditError::UnknownTransaction)?;
            if t.trade.is_some() {
                r.skipped += 1;
                continue;
            }
            let mut input = self.input_from(t);
            if input.payee == name {
                continue;
            }
            input.payee = name.to_string();
            self.update_transaction(root, &input)?;
            r.changed += 1;
        }
        Ok(r)
    }

    /// Marks each entry (each leg on its own, as in the registers),
    /// leaving Reconciled ones as they are. None becomes Reconciled here:
    /// only finishing a Reconciliation does that.
    pub fn bulk_set_status(&mut self, ids: &[TxnId], status: Status) -> EditResult<Bulk> {
        if status == Status::Reconciled {
            return Err(EditError::NeedsReconciliation);
        }
        let mut r = Bulk::default();
        for &id in ids {
            let t = self.txn_mut(id).ok_or(EditError::UnknownTransaction)?;
            if t.status == status {
                continue;
            }
            if t.status == Status::Reconciled {
                r.reconciled += 1;
                continue;
            }
            t.status = status;
            r.changed += 1;
        }
        Ok(r)
    }

    /// Deletes the transactions with all their legs, except those with a
    /// Reconciled Leg.
    pub fn bulk_delete(&mut self, ids: &[TxnId]) -> EditResult<Bulk> {
        let mut r = Bulk::default();
        for root in self.roots(ids) {
            if !self.reconciled_legs(root).is_empty() {
                r.reconciled += 1;
            } else if self.txn(root).is_some() {
                self.delete_transaction(root)?;
                r.changed += 1;
            }
        }
        Ok(r)
    }
}
