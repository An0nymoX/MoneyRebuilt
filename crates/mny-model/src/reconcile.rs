//! Reconciliation: matching an account against one statement.

use std::collections::HashSet;

use chrono::NaiveDate;

use crate::edit::{EditError, EditResult};
use crate::{AccountId, Amount, Book, Status, Transaction, TxnId};

/// Matching an account against one statement: its date, its ending balance,
/// and the transactions ticked as on it. It isn't saved to the file.
#[derive(Debug, Clone, PartialEq)]
pub struct Reconciliation {
    account: AccountId,
    /// The statement date.
    pub date: NaiveDate,
    /// The statement's ending balance.
    pub ending: Amount,
    ticked: HashSet<TxnId>,
}

impl Reconciliation {
    /// Starts a Reconciliation of `account`, with its Cleared transactions
    /// ticked, as in Money.
    pub fn start(book: &Book, account: AccountId, date: NaiveDate, ending: Amount) -> Self {
        let ticked = book.transactions_for(account).filter(|t| t.status == Status::Cleared).map(|t| t.id).collect();
        Reconciliation { account, date, ending, ticked }
    }

    /// The account being reconciled.
    pub fn account(&self) -> AccountId {
        self.account
    }

    pub fn is_ticked(&self, id: TxnId) -> bool {
        self.ticked.contains(&id)
    }

    /// Ticks a transaction as on the statement. It must be in the account
    /// and not already Reconciled.
    pub fn tick(&mut self, book: &Book, id: TxnId) -> EditResult<()> {
        let t = book.txn(id).ok_or(EditError::UnknownTransaction)?;
        if t.account != self.account {
            return Err(EditError::Invalid("this transaction is not in the account being reconciled".into()));
        }
        if t.status == Status::Reconciled {
            return Err(EditError::Reconciled);
        }
        self.ticked.insert(id);
        Ok(())
    }

    pub fn untick(&mut self, id: TxnId) {
        self.ticked.remove(&id);
    }

    /// The account's opening balance plus everything already Reconciled.
    pub fn opening_balance(&self, book: &Book) -> Amount {
        book.balances(self.account).reconciled
    }

    /// The account's transactions not yet Reconciled: those that can be ticked.
    pub fn open_items<'b>(&self, book: &'b Book) -> impl Iterator<Item = &'b Transaction> + use<'b> {
        book.transactions_for(self.account).filter(|t| t.status != Status::Reconciled)
    }

    /// The ticked transactions, in register order.
    fn ticked_items<'b>(&self, book: &'b Book) -> impl Iterator<Item = &'b Transaction> {
        self.open_items(book).filter(|t| self.is_ticked(t.id))
    }

    /// The opening balance plus the ticked transactions.
    pub fn cleared_total(&self, book: &Book) -> Amount {
        self.opening_balance(book) + self.ticked_items(book).map(|t| t.amount).sum::<Amount>()
    }

    /// The statement's ending balance less the cleared total: zero when the
    /// statement matches.
    pub fn difference(&self, book: &Book) -> Amount {
        self.ending - self.cleared_total(book)
    }

    /// Whether the statement matches: the difference is zero to the cent, as
    /// a statement shows it.
    pub fn matches(&self, book: &Book) -> bool {
        self.difference(book).cents() == 0
    }

    /// Finishes the Reconciliation: marks every ticked transaction Reconciled,
    /// as one edit. Refused unless the difference is zero. Returns how many
    /// transactions were marked.
    pub fn finish(&self, book: &mut Book) -> EditResult<usize> {
        if !self.matches(book) {
            return Err(EditError::Invalid("the statement doesn't match: the difference must be zero".into()));
        }
        let ids: Vec<TxnId> = self.ticked_items(book).map(|t| t.id).collect();
        for &id in &ids {
            book.set_status(id, Status::Reconciled)?;
        }
        Ok(ids.len())
    }

    /// Postpones the Reconciliation: keeps the ticks by marking the ticked
    /// uncleared transactions Cleared, as one edit. Returns how many changed.
    pub fn postpone(&self, book: &mut Book) -> EditResult<usize> {
        let ids: Vec<TxnId> = self.ticked_items(book).filter(|t| t.status == Status::Uncleared).map(|t| t.id).collect();
        for &id in &ids {
            book.set_status(id, Status::Cleared)?;
        }
        Ok(ids.len())
    }
}

/// An account's balances: everything, what has been on a statement, and
/// what has been Reconciled. Each includes the opening balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Balances {
    pub current: Amount,
    pub cleared: Amount,
    pub reconciled: Amount,
}

impl Book {
    /// The account's current, cleared (Cleared or Reconciled) and Reconciled
    /// balances.
    pub fn balances(&self, acct: AccountId) -> Balances {
        let open = self.account(acct).map_or(Amount::ZERO, |a| a.opening_balance);
        let mut b = Balances { current: open, cleared: open, reconciled: open };
        for t in self.transactions_for(acct) {
            b.current += t.amount;
            if t.status != Status::Uncleared {
                b.cleared += t.amount;
            }
            if t.status == Status::Reconciled {
                b.reconciled += t.amount;
            }
        }
        b
    }
}
