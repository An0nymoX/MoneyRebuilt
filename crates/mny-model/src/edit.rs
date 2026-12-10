//! Editing operations on a [`Book`].
//!
//! Every operation validates its input and keeps the book's invariants:
//! * a Transfer has two Legs that point at each other (`other_leg`), with
//!   opposite amounts (or the entered amount across currencies);
//! * a split's total equals the sum of its lines, and a transfer line has a
//!   Leg in the other account (the line's `other_leg`) whose `split_parent`
//!   is the split;
//! * a scheduled series' next date follows from its start and progress.
//!
//! Callers that need atomicity (undo, error recovery) snapshot the book
//! before calling: on error, an operation may have made partial changes.

use std::collections::HashSet;

use chrono::NaiveDate;

use crate::*;

#[derive(Debug, Clone, thiserror::Error, PartialEq)]
pub enum EditError {
    #[error("unknown account")]
    UnknownAccount,
    #[error("unknown transaction")]
    UnknownTransaction,
    #[error("unknown category")]
    UnknownCategory,
    #[error("unknown payee")]
    UnknownPayee,
    #[error("unknown security")]
    UnknownSecurity,
    #[error("unknown budget")]
    UnknownBudget,
    #[error("unknown scheduled transaction")]
    UnknownSchedule,
    /// The change would move a reconciled balance: a Reconciled transaction
    /// (or a Leg of its group) keeps its status, amount and account, and is
    /// not deleted, until it is Unreconciled.
    #[error("this transaction is reconciled: unreconcile it first")]
    Reconciled,
    /// Only finishing a Reconciliation marks a transaction Reconciled, so
    /// the reconciled balance always matches a statement.
    #[error("only finishing a reconciliation marks a transaction reconciled")]
    NeedsReconciliation,
    #[error("{0}")]
    Invalid(String),
}

fn invalid<T>(msg: impl Into<String>) -> Result<T, EditError> {
    Err(EditError::Invalid(msg.into()))
}

pub type EditResult<T> = Result<T, EditError>;

/// Whether money can be transferred into or out of `a` directly. An
/// investment account holds securities; its cash account holds the money.
fn holds_transfers(a: &Account) -> bool {
    a.kind != AccountKind::Investment
}

/// Refuses an edit that replaces `before` with `after` if it would move a
/// reconciled balance: every Reconciled Leg must survive with the same
/// account, amount and status.
fn keeps_reconciled(before: &[Transaction], after: &[Transaction]) -> EditResult<()> {
    for old in before.iter().filter(|t| t.status == Status::Reconciled) {
        match after.iter().find(|t| t.id == old.id) {
            Some(new) if new.account == old.account && new.amount == old.amount && new.status == old.status => {}
            _ => return Err(EditError::Reconciled),
        }
    }
    Ok(())
}

/// Where a transaction (or a split line) goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Target {
    #[default]
    None,
    Category(CategoryId),
    Transfer(AccountId),
}

/// One line of a split, as entered.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LineInput {
    pub target: Target,
    pub amount: Amount,
    pub memo: String,
}

/// A transaction as entered in a register or a bill form.
#[derive(Debug, Clone, PartialEq)]
pub struct TxnInput {
    pub account: AccountId,
    pub date: NaiveDate,
    pub number: String,
    /// Payee name; created when new, empty for none.
    pub payee: String,
    pub memo: String,
    pub status: Status,
    /// Signed amount (negative = money out). Ignored for splits.
    pub amount: Amount,
    pub target: Target,
    /// Split lines; when non-empty the amount is their sum.
    pub lines: Vec<LineInput>,
    /// Amount arriving in the other account of a transfer between
    /// currencies (default: the opposite of `amount`, or converted).
    pub transfer_amount: Option<Amount>,
}

impl TxnInput {
    pub fn new(account: AccountId, date: NaiveDate, amount: Amount) -> Self {
        TxnInput {
            account,
            date,
            number: String::new(),
            payee: String::new(),
            memo: String::new(),
            status: Status::Uncleared,
            amount,
            target: Target::None,
            lines: Vec::new(),
            transfer_amount: None,
        }
    }
}

impl Book {
    fn new_txn_id(&mut self) -> TxnId {
        let id = self.next_txn_id.max(1);
        self.next_txn_id = id + 1;
        id
    }

    fn next_of<T>(items: &[T], key: impl Fn(&T) -> i32) -> i32 {
        items.iter().map(key).max().unwrap_or(0) + 1
    }

    fn ensure_account(&self, id: AccountId) -> EditResult<&Account> {
        self.account(id).ok_or(EditError::UnknownAccount)
    }

    fn currency_of(&self, acct: AccountId) -> Option<CurrencyId> {
        self.account(acct).and_then(|a| a.currency).or(self.info.default_currency)
    }

    /// Finds a payee by name (case-insensitive) or creates it.
    pub fn payee_by_name(&mut self, name: &str) -> Option<PayeeId> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let lower = name.to_lowercase();
        if let Some(p) = self.payees.iter().find(|p| p.name.to_lowercase() == lower) {
            return Some(p.id);
        }
        let id = Self::next_of(&self.payees, |p| p.id);
        self.payees.push(Payee { id, name: name.to_string(), hidden: false });
        self.payees.sort_by_key(|p| p.name.to_lowercase());
        self.reindex();
        Some(id)
    }

    // ---- transactions ----------------------------------------------------

    /// Amount arriving in `to` for `amount` leaving `from` (sign flipped).
    fn mirrored(&self, from: AccountId, to: AccountId, amount: Amount, given: Option<Amount>) -> EditResult<Amount> {
        if let Some(a) = given {
            return Ok(a);
        }
        match (self.currency_of(from), self.currency_of(to)) {
            (Some(a), Some(b)) if a != b => match self.convert(-amount, a, b) {
                Some(v) => Ok(v),
                None => invalid("transfer between currencies needs the received amount (no exchange rate)"),
            },
            _ => Ok(-amount),
        }
    }

    fn check_target(&self, account: AccountId, target: &Target) -> EditResult<()> {
        match *target {
            Target::None => Ok(()),
            Target::Category(c) => self.category(c).map(|_| ()).ok_or(EditError::UnknownCategory),
            Target::Transfer(a) => {
                let other = self.ensure_account(a)?;
                if a == account {
                    return invalid("a transfer needs two different accounts");
                }
                if !holds_transfers(other) {
                    return invalid("transfer to the investment account's cash account instead");
                }
                Ok(())
            }
        }
    }

    /// Open accounts that can take part in a **Transfer**, in the order the
    /// forms show them: by account group, then by name. Investment accounts
    /// are left out: they are reached through their cash account.
    pub fn transfer_accounts(&self) -> Vec<&Account> {
        let mut v: Vec<&Account> = self.accounts.iter().filter(|a| !a.closed && holds_transfers(a)).collect();
        v.sort_by_key(|a| (a.kind.group(), a.name.to_lowercase()));
        v
    }

    /// Accounts a **Transfer** from `from` can go to: the
    /// [`transfer_accounts`](Self::transfer_accounts) other than `from`.
    pub fn transfer_targets(&self, from: AccountId) -> Vec<&Account> {
        self.transfer_accounts().into_iter().filter(|a| a.id != from).collect()
    }

    /// Builds a transaction and its transfer legs. `reuse` maps an account
    /// to a previous leg (id, status) so that editing keeps them.
    fn build_group(
        &mut self,
        id: TxnId,
        input: &TxnInput,
        reuse: &mut Vec<(AccountId, TxnId, Status)>,
        template: bool,
    ) -> EditResult<Vec<Transaction>> {
        let acct = self.ensure_account(input.account)?.clone();
        if acct.kind == AccountKind::Investment && !template {
            return invalid("use a buy/sell/dividend entry in an investment account");
        }
        let payee = self.payee_by_name(&input.payee);
        let mut take_leg = |book: &mut Book, other: AccountId| -> (TxnId, Status) {
            match reuse.iter().position(|(a, _, _)| *a == other) {
                Some(i) => {
                    let (_, id, st) = reuse.remove(i);
                    (id, st)
                }
                None => (book.new_txn_id(), Status::Uncleared),
            }
        };
        let mut main = Transaction {
            trade: None,
            id,
            account: input.account,
            date: input.date,
            amount: input.amount,
            payee,
            category: None,
            transfer: None,
            other_leg: None,
            split_parent: None,
            memo: input.memo.trim().to_string(),
            number: input.number.trim().to_string(),
            status: input.status,
            splits: Vec::new(),
            security: None,
            mirror: false,
        };
        let mut legs = Vec::new();
        // The Mirror leg in `account` of a Transfer entered in `from`; the
        // caller links it to its Entered leg.
        let mirror_leg = |id: TxnId, account: AccountId, amount: Amount, from: AccountId, status: Status| Transaction {
            trade: None,
            id,
            account,
            date: input.date,
            amount,
            payee,
            category: None,
            transfer: Some(from),
            other_leg: None,
            split_parent: None,
            memo: input.memo.trim().to_string(),
            number: String::new(),
            status,
            splits: Vec::new(),
            security: None,
            mirror: true,
        };

        if input.lines.is_empty() {
            self.check_target(input.account, &input.target)?;
            match input.target {
                Target::None => {}
                Target::Category(c) => main.category = Some(c),
                Target::Transfer(other) => {
                    let amt = self.mirrored(input.account, other, input.amount, input.transfer_amount)?;
                    main.transfer = Some(other);
                    if !template {
                        let (lid, st) = take_leg(self, other);
                        main.other_leg = Some(lid);
                        legs.push(Transaction { other_leg: Some(id), ..mirror_leg(lid, other, amt, input.account, st) });
                    }
                }
            }
        } else {
            main.amount = input.lines.iter().map(|l| l.amount).sum();
            for l in &input.lines {
                self.check_target(input.account, &l.target)?;
                let mut s = Split {
                    id: self.new_txn_id(),
                    category: None,
                    transfer: None,
                    other_leg: None,
                    amount: l.amount,
                    memo: l.memo.trim().to_string(),
                };
                match l.target {
                    Target::None => {}
                    Target::Category(c) => s.category = Some(c),
                    Target::Transfer(other) => {
                        s.transfer = Some(other);
                        if !template {
                            let amt = self.mirrored(input.account, other, l.amount, None)?;
                            let (lid, st) = take_leg(self, other);
                            s.other_leg = Some(lid);
                            legs.push(Transaction { split_parent: Some(id), ..mirror_leg(lid, other, amt, input.account, st) });
                        }
                    }
                }
                main.splits.push(s);
            }
        }
        let mut out = vec![main];
        out.extend(legs);
        Ok(out)
    }

    /// Adds a transaction (and the other legs of its transfers).
    pub fn add_transaction(&mut self, input: &TxnInput) -> EditResult<TxnId> {
        if input.status == Status::Reconciled {
            return Err(EditError::NeedsReconciliation);
        }
        let id = self.new_txn_id();
        let group = self.build_group(id, input, &mut Vec::new(), false)?;
        self.transactions.extend(group);
        self.reindex();
        Ok(id)
    }

    /// The transaction a user edits for `id`: a transfer leg that belongs
    /// to a split line is edited through its split's parent.
    pub fn editable_root(&self, id: TxnId) -> Option<TxnId> {
        let t = self.txn(id)?;
        match t.split_parent.and_then(|p| self.txn(p)) {
            Some(p) => Some(p.id),
            None => Some(id),
        }
    }

    /// The root and every linked leg of the group containing `id`.
    fn group_members(&self, id: TxnId) -> EditResult<(TxnId, Vec<TxnId>)> {
        let root_id = self.editable_root(id).ok_or(EditError::UnknownTransaction)?;
        let root = self.txn(root_id).ok_or(EditError::UnknownTransaction)?;
        let mut members = vec![root_id];
        if root.splits.is_empty() {
            members.extend(root.other_leg);
        } else {
            members.extend(root.splits.iter().filter_map(|s| s.other_leg));
        }
        Ok((root_id, members))
    }

    fn remove_ids(&mut self, ids: &[TxnId]) -> Vec<Transaction> {
        let set: HashSet<TxnId> = ids.iter().copied().collect();
        let (removed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.transactions).into_iter().partition(|t| set.contains(&t.id));
        self.transactions = kept;
        removed
    }

    /// Replaces a transaction (edited from any of its legs), keeping its id
    /// and the ids and statuses of transfer legs that still apply.
    pub fn update_transaction(&mut self, id: TxnId, input: &TxnInput) -> EditResult<()> {
        let (root, members) = self.group_members(id)?;
        if self.txn(root).is_some_and(|t| t.trade.is_some()) {
            return invalid("edit investment entries with the investment form");
        }
        // Editing from the other leg of a plain transfer: that leg becomes the root.
        let edited = if members.contains(&id) && id != root && input.account == self.txn(id).map_or(0, |t| t.account) { id } else { root };
        if input.status == Status::Reconciled && self.txn(edited).is_some_and(|t| t.status != Status::Reconciled) {
            return Err(EditError::NeedsReconciliation);
        }
        let removed = self.remove_ids(&members);
        let mut reuse: Vec<(AccountId, TxnId, Status)> = removed.iter().filter(|t| t.id != edited).map(|t| (t.account, t.id, t.status)).collect();
        match self.build_group(edited, input, &mut reuse, false).and_then(|g| keeps_reconciled(&removed, &g).map(|_| g)) {
            Ok(group) => {
                self.transactions.extend(group);
                self.reindex();
                Ok(())
            }
            Err(e) => {
                self.transactions.extend(removed);
                self.reindex();
                Err(e)
            }
        }
    }

    /// Deletes a transaction with all its legs.
    pub fn delete_transaction(&mut self, id: TxnId) -> EditResult<()> {
        let (_, members) = self.group_members(id)?;
        if !self.reconciled_legs(id).is_empty() {
            return Err(EditError::Reconciled);
        }
        self.remove_ids(&members);
        self.reindex();
        Ok(())
    }

    /// Changes a transaction's status. A Reconciled one keeps it: only
    /// [`Book::unreconcile`] takes it back. None becomes Reconciled here:
    /// only finishing a [`crate::reconcile::Reconciliation`] does that.
    pub fn set_status(&mut self, id: TxnId, status: Status) -> EditResult<()> {
        let t = self.txn_mut(id).ok_or(EditError::UnknownTransaction)?;
        match (t.status, status) {
            (Status::Reconciled, Status::Reconciled) => Ok(()),
            (Status::Reconciled, _) => Err(EditError::Reconciled),
            (_, Status::Reconciled) => Err(EditError::NeedsReconciliation),
            (_, status) => {
                t.status = status;
                Ok(())
            }
        }
    }

    /// Marks a transaction Reconciled: for finishing a Reconciliation only.
    pub(crate) fn mark_reconciled(&mut self, id: TxnId) -> EditResult<()> {
        self.txn_mut(id).ok_or(EditError::UnknownTransaction)?.status = Status::Reconciled;
        Ok(())
    }

    /// The Reconciled Legs of the transaction (or Transfer, or split) that
    /// `id` belongs to: what has to be Unreconciled before it can change
    /// amount, account or status, or be deleted.
    pub fn reconciled_legs(&self, id: TxnId) -> Vec<TxnId> {
        let members = self.group_members(id).map(|(_, m)| m).unwrap_or_default();
        members.into_iter().filter(|&m| self.txn(m).is_some_and(|t| t.status == Status::Reconciled)).collect()
    }

    /// Unreconcile: takes a Reconciled transaction back to Cleared, the only
    /// way out of Reconciled.
    pub fn unreconcile(&mut self, id: TxnId) -> EditResult<()> {
        let t = self.txn_mut(id).ok_or(EditError::UnknownTransaction)?;
        if t.status != Status::Reconciled {
            return invalid("only a reconciled transaction can be unreconciled");
        }
        t.status = Status::Cleared;
        Ok(())
    }

    /// The form contents that would recreate a transaction.
    pub fn input_for(&self, id: TxnId) -> EditResult<TxnInput> {
        let root = self.editable_root(id).ok_or(EditError::UnknownTransaction)?;
        let t = self.txn(root).ok_or(EditError::UnknownTransaction)?;
        Ok(self.input_from(t))
    }

    pub(crate) fn input_from(&self, t: &Transaction) -> TxnInput {
        let target = match (t.transfer, t.category) {
            (Some(a), _) => Target::Transfer(a),
            (None, Some(c)) => Target::Category(c),
            _ => Target::None,
        };
        let transfer_amount = match (t.transfer, t.other_leg.and_then(|p| self.txn(p))) {
            (Some(_), Some(p)) if p.amount != -t.amount => Some(p.amount),
            _ => None,
        };
        TxnInput {
            account: t.account,
            date: t.date,
            number: t.number.clone(),
            payee: self.payee_name(t.payee).to_string(),
            memo: t.memo.clone(),
            status: t.status,
            amount: t.amount,
            target: if t.splits.is_empty() { target } else { Target::None },
            lines: t
                .splits
                .iter()
                .map(|s| LineInput {
                    target: match (s.transfer, s.category) {
                        (Some(a), _) => Target::Transfer(a),
                        (None, Some(c)) => Target::Category(c),
                        _ => Target::None,
                    },
                    amount: s.amount,
                    memo: s.memo.clone(),
                })
                .collect(),
            transfer_amount,
        }
    }

    /// Money's AutoComplete: the last transaction with this payee, as a form.
    pub fn last_for_payee(&self, name: &str, account: AccountId) -> Option<TxnInput> {
        let lower = name.trim().to_lowercase();
        let pid = self.payees.iter().find(|p| p.name.to_lowercase() == lower)?.id;
        let t = self
            .transactions
            .iter()
            .rev()
            .find(|t| t.payee == Some(pid) && t.account == account && t.trade.is_none())
            .or_else(|| self.transactions.iter().rev().find(|t| t.payee == Some(pid) && t.trade.is_none()))?;
        let root = self.editable_root(t.id).and_then(|r| self.txn(r))?;
        let mut input = self.input_from(root);
        input.account = account;
        input.status = Status::Uncleared;
        input.number.clear();
        Some(input)
    }

    // ---- accounts --------------------------------------------------------

    pub fn add_account(&mut self, input: &AccountInput) -> EditResult<AccountId> {
        self.check_account_input(input, None)?;
        let id = Self::next_of(&self.accounts, |a| a.id);
        let mut a = input.to_account(id);
        if input.kind == AccountKind::Investment {
            // Money pairs every investment account with a cash account.
            let cash_id = id + 1;
            let mut cash = AccountInput {
                name: format!("{}{}", input.name.trim(), self.cash_suffix()),
                kind: AccountKind::Bank,
                related: Some(id),
                ..input.clone()
            }
            .to_account(cash_id);
            cash.related = Some(id);
            a.related = Some(cash_id);
            a.opening_balance = Amount::ZERO;
            self.accounts.push(a);
            self.accounts.push(cash);
        } else {
            self.accounts.push(a);
        }
        self.reindex();
        Ok(id)
    }

    fn check_account_input(&self, input: &AccountInput, editing: Option<AccountId>) -> EditResult<()> {
        let name = input.name.trim();
        if name.is_empty() {
            return invalid("an account needs a name");
        }
        if self.accounts.iter().any(|a| Some(a.id) != editing && a.name.to_lowercase() == name.to_lowercase()) {
            return invalid(format!("an account named “{name}” already exists"));
        }
        if let Some(c) = input.currency {
            self.currency(c).ok_or_else(|| EditError::Invalid("unknown currency".into()))?;
        }
        if let Some(r) = input.related {
            self.ensure_account(r)?;
        }
        Ok(())
    }

    pub fn update_account(&mut self, id: AccountId, input: &AccountInput) -> EditResult<()> {
        self.check_account_input(input, Some(id))?;
        let old = self.ensure_account(id)?.clone();
        if (old.kind == AccountKind::Investment) != (input.kind == AccountKind::Investment) {
            return invalid("an account cannot be changed to or from an investment account");
        }
        let has_txns = self.transactions.iter().any(|t| t.account == id);
        if has_txns && self.currency_of(id) != input.currency.or(self.info.default_currency) {
            return invalid("the currency of an account with transactions cannot change");
        }
        let i = self.acct_idx[&id];
        let mut a = input.to_account(id);
        a.closed = old.closed;
        a.watch_list = old.watch_list;
        a.loan = old.loan.clone();
        if old.kind == AccountKind::Investment {
            a.related = old.related;
            a.opening_balance = Amount::ZERO;
        }
        self.accounts[i] = a;
        self.reindex();
        Ok(())
    }

    pub fn set_account_closed(&mut self, id: AccountId, closed: bool) -> EditResult<()> {
        let i = *self.acct_idx.get(&id).ok_or(EditError::UnknownAccount)?;
        self.accounts[i].closed = closed;
        if let Some(c) = self.investment_cash(id) {
            let j = self.acct_idx[&c];
            self.accounts[j].closed = closed;
        }
        Ok(())
    }

    /// Makes an investment account a watch list (it follows securities
    /// without holding them, and counts nothing in Net worth), or not.
    pub fn set_watch_list(&mut self, id: AccountId, watch_list: bool) -> EditResult<()> {
        let i = *self.acct_idx.get(&id).ok_or(EditError::UnknownAccount)?;
        if self.accounts[i].kind != AccountKind::Investment {
            return invalid("only an investment account can be a watch list");
        }
        self.accounts[i].watch_list = watch_list;
        Ok(())
    }

    /// Deletes an account that nothing refers to.
    pub fn delete_account(&mut self, id: AccountId) -> EditResult<()> {
        self.ensure_account(id)?;
        let mut ids = vec![id];
        ids.extend(self.investment_cash(id));
        for a in &ids {
            let used = self.transactions.iter().any(|t| t.account == *a || t.transfer == Some(*a))
                || self
                    .scheduled
                    .iter()
                    .any(|s| s.template.account == *a || s.template.transfer == Some(*a) || s.template.splits.iter().any(|l| l.transfer == Some(*a)));
            if used {
                return invalid("this account has transactions; close it instead");
            }
        }
        self.accounts.retain(|a| !ids.contains(&a.id));
        for a in &mut self.accounts {
            if a.related.is_some_and(|r| ids.contains(&r)) {
                a.related = None;
            }
        }
        self.reindex();
        Ok(())
    }

    // ---- categories ------------------------------------------------------

    pub fn add_category(&mut self, parent: CategoryId, name: &str) -> EditResult<CategoryId> {
        let p = self.category(parent).ok_or(EditError::UnknownCategory)?.clone();
        let name = name.trim();
        if name.is_empty() {
            return invalid("a category needs a name");
        }
        if self.categories.iter().any(|c| c.parent == Some(parent) && c.name.to_lowercase() == name.to_lowercase()) {
            return invalid(format!("“{name}” already exists there"));
        }
        let id = Self::next_of(&self.categories, |c| c.id);
        self.categories.push(Category {
            id,
            name: name.to_string(),
            parent: Some(parent),
            level: p.level + 1,
            kind: p.kind,
            hidden: false,
            tax_related: false,
        });
        self.reindex();
        Ok(id)
    }

    pub fn rename_category(&mut self, id: CategoryId, name: &str) -> EditResult<()> {
        let name = name.trim();
        if name.is_empty() {
            return invalid("a category needs a name");
        }
        let i = *self.cat_idx.get(&id).ok_or(EditError::UnknownCategory)?;
        self.categories[i].name = name.to_string();
        Ok(())
    }

    pub fn set_category_hidden(&mut self, id: CategoryId, hidden: bool) -> EditResult<()> {
        let i = *self.cat_idx.get(&id).ok_or(EditError::UnknownCategory)?;
        self.categories[i].hidden = hidden;
        Ok(())
    }

    pub fn set_category_tax_related(&mut self, id: CategoryId, tax_related: bool) -> EditResult<()> {
        let i = *self.cat_idx.get(&id).ok_or(EditError::UnknownCategory)?;
        self.categories[i].tax_related = tax_related;
        Ok(())
    }

    pub fn move_category(&mut self, id: CategoryId, new_parent: CategoryId) -> EditResult<()> {
        let c = self.category(id).ok_or(EditError::UnknownCategory)?;
        if c.level == 0 {
            return invalid("the income and expense roots cannot move");
        }
        let subtree = self.category_subtree(id);
        if subtree.contains(&new_parent) {
            return invalid("a category cannot move under itself");
        }
        let p = self.category(new_parent).ok_or(EditError::UnknownCategory)?.clone();
        let i = self.cat_idx[&id];
        self.categories[i].parent = Some(new_parent);
        // Recompute levels and kind for the moved subtree.
        let mut queue = vec![(id, p.level + 1)];
        while let Some((cid, level)) = queue.pop() {
            let j = self.cat_idx[&cid];
            self.categories[j].level = level;
            self.categories[j].kind = p.kind;
            for child in self.categories.iter().filter(|c| c.parent == Some(cid)) {
                queue.push((child.id, level + 1));
            }
        }
        Ok(())
    }

    /// Deletes a category and its subcategories; everything that used them
    /// moves to `replacement` (or becomes uncategorised).
    pub fn delete_category(&mut self, id: CategoryId, replacement: Option<CategoryId>) -> EditResult<()> {
        let c = self.category(id).ok_or(EditError::UnknownCategory)?;
        if c.level == 0 {
            return invalid("the income and expense roots cannot be deleted");
        }
        let gone: HashSet<CategoryId> = self.category_subtree(id).into_iter().collect();
        if let Some(r) = replacement {
            self.category(r).ok_or(EditError::UnknownCategory)?;
            if gone.contains(&r) {
                return invalid("the replacement is being deleted too");
            }
        }
        let fix = |c: &mut Option<CategoryId>| {
            if c.is_some_and(|x| gone.contains(&x)) {
                *c = replacement;
            }
        };
        for t in self.transactions.iter_mut().chain(self.scheduled.iter_mut().map(|s| &mut s.template)) {
            fix(&mut t.category);
            for s in &mut t.splits {
                fix(&mut s.category);
            }
        }
        for b in &mut self.budgets {
            b.items.retain(|i| !(i.category.is_some_and(|c| gone.contains(&c)) && replacement.is_none()));
            for i in &mut b.items {
                fix(&mut i.category);
            }
        }
        self.categories.retain(|c| !gone.contains(&c.id));
        self.reindex();
        Ok(())
    }

    // ---- payees ----------------------------------------------------------

    pub fn rename_payee(&mut self, id: PayeeId, name: &str) -> EditResult<()> {
        let name = name.trim();
        if name.is_empty() {
            return invalid("a payee needs a name");
        }
        if self.payees.iter().any(|p| p.id != id && p.name.to_lowercase() == name.to_lowercase()) {
            return invalid(format!("“{name}” already exists; merge the payees instead"));
        }
        let i = *self.payee_idx.get(&id).ok_or(EditError::UnknownPayee)?;
        self.payees[i].name = name.to_string();
        self.payees.sort_by_key(|p| p.name.to_lowercase());
        self.reindex();
        Ok(())
    }

    /// Moves every use of `from` to `into` and removes `from`.
    pub fn merge_payees(&mut self, from: PayeeId, into: PayeeId) -> EditResult<()> {
        if from == into {
            return Ok(());
        }
        self.payee(from).ok_or(EditError::UnknownPayee)?;
        self.payee(into).ok_or(EditError::UnknownPayee)?;
        for t in self.transactions.iter_mut().chain(self.scheduled.iter_mut().map(|s| &mut s.template)) {
            if t.payee == Some(from) {
                t.payee = Some(into);
            }
        }
        self.payees.retain(|p| p.id != from);
        self.reindex();
        Ok(())
    }

    pub fn delete_payee(&mut self, id: PayeeId) -> EditResult<()> {
        self.payee(id).ok_or(EditError::UnknownPayee)?;
        for t in self.transactions.iter_mut().chain(self.scheduled.iter_mut().map(|s| &mut s.template)) {
            if t.payee == Some(id) {
                t.payee = None;
            }
        }
        self.payees.retain(|p| p.id != id);
        self.reindex();
        Ok(())
    }

    // ---- scheduled transactions -----------------------------------------

    pub fn add_scheduled(&mut self, input: &ScheduleInput) -> EditResult<i32> {
        input.check()?;
        let tid = self.new_txn_id();
        let mut group = self.build_group(tid, &input.txn, &mut Vec::new(), true)?;
        let template = group.remove(0);
        let id = Self::next_of(&self.scheduled, |s| s.id);
        let mut s = Scheduled {
            id,
            template,
            frequency: input.frequency,
            start: Some(input.start),
            next_index: 0,
            next_date: None,
            end_date: None,
            max_count: None,
            finished: false,
            auto_enter: input.auto_enter,
        };
        input.end.apply(&mut s);
        s.refresh();
        self.scheduled.push(s);
        self.sort_scheduled();
        Ok(id)
    }

    fn sort_scheduled(&mut self) {
        self.scheduled.sort_by_key(|s| (s.finished, s.next_date, s.id));
    }

    fn schedule_index(&self, id: i32) -> EditResult<usize> {
        self.scheduled.iter().position(|s| s.id == id).ok_or(EditError::UnknownSchedule)
    }

    /// Changes a series; occurrences already recorded stay counted.
    pub fn update_scheduled(&mut self, id: i32, input: &ScheduleInput) -> EditResult<()> {
        input.check()?;
        let i = self.schedule_index(id)?;
        let tid = self.scheduled[i].template.id;
        let mut group = self.build_group(tid, &input.txn, &mut Vec::new(), true)?;
        let s = &mut self.scheduled[i];
        s.template = group.remove(0);
        s.frequency = input.frequency;
        s.start = Some(input.start);
        s.auto_enter = input.auto_enter;
        s.end_date = None;
        s.max_count = None;
        input.end.apply(s);
        s.refresh();
        self.sort_scheduled();
        Ok(())
    }

    pub fn delete_scheduled(&mut self, id: i32) -> EditResult<()> {
        let i = self.schedule_index(id)?;
        self.scheduled.remove(i);
        Ok(())
    }

    /// The form for recording the next occurrence of a series.
    pub fn next_occurrence_input(&self, id: i32) -> EditResult<TxnInput> {
        let s = &self.scheduled[self.schedule_index(id)?];
        let mut input = self.input_from(&s.template);
        input.date = s.next_date.ok_or_else(|| EditError::Invalid("this series is finished".into()))?;
        input.status = Status::Uncleared;
        // A loan payment: principal and interest from what is owed then.
        let _ = self.split_loan_payment(&mut input);
        Ok(input)
    }

    /// Records the next occurrence as a real transaction (with the given,
    /// possibly edited, form) and advances the series.
    pub fn record_occurrence(&mut self, id: i32, input: &TxnInput) -> EditResult<TxnId> {
        let i = self.schedule_index(id)?;
        if self.scheduled[i].finished {
            return invalid("this series is finished");
        }
        let tid = self.add_transaction(input)?;
        let s = &mut self.scheduled[i];
        s.next_index += 1;
        s.refresh();
        self.sort_scheduled();
        Ok(tid)
    }

    /// Skips the next occurrence without recording it.
    pub fn skip_occurrence(&mut self, id: i32) -> EditResult<()> {
        let i = self.schedule_index(id)?;
        if self.scheduled[i].finished {
            return invalid("this series is finished");
        }
        let s = &mut self.scheduled[i];
        s.next_index += 1;
        s.refresh();
        self.sort_scheduled();
        Ok(())
    }

    /// Records every occurrence of the automatic series whose day has come
    /// (`auto_enter` days before it is due), as Money does when it starts.
    /// Overdue occurrences are recorded too, each at its own due date.
    /// Returns the transactions created, in order.
    pub fn auto_enter_due(&mut self, today: NaiveDate) -> EditResult<Vec<TxnId>> {
        let mut created = Vec::new();
        let ids: Vec<i32> = self.scheduled.iter().filter(|s| s.auto_enter.is_some() && !s.finished).map(|s| s.id).collect();
        for id in ids {
            // A bound in case of a daily series left alone for years.
            for _ in 0..2000 {
                let s = &self.scheduled[self.schedule_index(id)?];
                let (Some(days), Some(next)) = (s.auto_enter, s.next_date) else { break };
                // The lead time comes from the file: never let it overflow a date.
                let enter_on = next.checked_sub_days(chrono::Days::new(u64::from(days))).unwrap_or(NaiveDate::MIN);
                if s.finished || enter_on > today {
                    break;
                }
                let input = self.next_occurrence_input(id)?;
                created.push(self.record_occurrence(id, &input)?);
            }
        }
        Ok(created)
    }

    /// The form that recreates a series.
    pub fn schedule_input(&self, id: i32) -> EditResult<ScheduleInput> {
        let s = &self.scheduled[self.schedule_index(id)?];
        Ok(ScheduleInput {
            txn: self.input_from(&s.template),
            frequency: s.frequency,
            start: s.start.unwrap_or(s.template.date),
            end: match (s.max_count, s.end_date) {
                (Some(n), _) => ScheduleEnd::AfterCount(n),
                (None, Some(d)) => ScheduleEnd::OnDate(d),
                _ => ScheduleEnd::Never,
            },
            auto_enter: s.auto_enter,
        })
    }

    // ---- budgets ---------------------------------------------------------

    pub fn add_budget(&mut self, name: &str, copy_from: Option<i32>) -> EditResult<i32> {
        let items = match copy_from {
            Some(b) => self.budgets.iter().find(|x| x.id == b).ok_or(EditError::UnknownBudget)?.items.clone(),
            None => Vec::new(),
        };
        let id = Self::next_of(&self.budgets, |b| b.id);
        self.budgets.push(Budget {
            id,
            name: name.trim().to_string(),
            start: None,
            end: None,
            modified: Some(chrono::Local::now().date_naive()),
            simple: false,
            items,
        });
        Ok(id)
    }

    fn budget_mut(&mut self, id: i32) -> EditResult<&mut Budget> {
        self.budgets.iter_mut().find(|b| b.id == id).ok_or(EditError::UnknownBudget)
    }

    pub fn rename_budget(&mut self, id: i32, name: &str) -> EditResult<()> {
        self.budget_mut(id)?.name = name.trim().to_string();
        Ok(())
    }

    pub fn delete_budget(&mut self, id: i32) -> EditResult<()> {
        let n = self.budgets.len();
        self.budgets.retain(|b| b.id != id);
        if self.budgets.len() == n {
            return Err(EditError::UnknownBudget);
        }
        if self.info.active_budget == Some(id) {
            self.info.active_budget = None;
        }
        Ok(())
    }

    /// Makes `id` the budget used by default (overview, budget screen).
    pub fn set_active_budget(&mut self, id: i32) -> EditResult<()> {
        self.budget_mut(id)?;
        self.info.active_budget = Some(id);
        Ok(())
    }

    /// Sets a category's budget line. `amount` is positive (money spent for
    /// an expense category, received for an income one) per `frequency`.
    pub fn set_budget_item(&mut self, budget: i32, category: CategoryId, amount: Amount, frequency: Frequency) -> EditResult<()> {
        let kind = self.category(category).ok_or(EditError::UnknownCategory)?.kind;
        let signed = if kind == CategoryKind::Expense { -amount.abs() } else { amount.abs() };
        let b = self.budget_mut(budget)?;
        b.modified = Some(chrono::Local::now().date_naive());
        match b.items.iter_mut().find(|i| i.category == Some(category)) {
            Some(i) => {
                i.amount_per_period = signed;
                i.frequency = frequency;
                i.monthly = [None; 12];
            }
            None => {
                b.items.push(BudgetItem { category: Some(category), name: String::new(), frequency, amount_per_period: signed, monthly: [None; 12] })
            }
        }
        Ok(())
    }

    /// Sets the dates a budget covers (either may be open).
    pub fn set_budget_period(&mut self, id: i32, start: Option<NaiveDate>, end: Option<NaiveDate>) -> EditResult<()> {
        if let (Some(s), Some(e)) = (start, end)
            && e < s
        {
            return invalid("a budget cannot end before it starts");
        }
        let b = self.budget_mut(id)?;
        b.start = start;
        b.end = end;
        b.modified = Some(chrono::Local::now().date_naive());
        Ok(())
    }

    /// Gives a category's budget line a different amount for one calendar
    /// `month` (1..=12), or (`None`) goes back to the line's amount. Like
    /// [`Book::set_budget_item`], `amount` is positive.
    pub fn set_budget_month(&mut self, budget: i32, category: CategoryId, month: u32, amount: Option<Amount>) -> EditResult<()> {
        if !(1..=12).contains(&month) {
            return invalid("a month is between 1 and 12");
        }
        let kind = self.category(category).ok_or(EditError::UnknownCategory)?.kind;
        let signed = amount.map(|a| if kind == CategoryKind::Expense { -a.abs() } else { a.abs() });
        let b = self.budget_mut(budget)?;
        let Some(item) = b.items.iter_mut().find(|i| i.category == Some(category)) else {
            return invalid("this category has no budget line");
        };
        item.monthly[month as usize - 1] = signed;
        b.modified = Some(chrono::Local::now().date_naive());
        Ok(())
    }

    pub fn remove_budget_item(&mut self, budget: i32, category: CategoryId) -> EditResult<()> {
        let b = self.budget_mut(budget)?;
        b.items.retain(|i| i.category != Some(category));
        Ok(())
    }

    // ---- exchange rates --------------------------------------------------

    /// Sets the exchange rate between two currencies as of `date`: 1 `from`
    /// = `rate` `to`. The Book keeps one rate per pair, so this replaces it.
    pub fn set_rate(&mut self, from: CurrencyId, to: CurrencyId, date: NaiveDate, rate: f64) -> EditResult<()> {
        if self.currency(from).is_none() || self.currency(to).is_none() {
            return invalid("unknown currency");
        }
        if from == to {
            return invalid("a rate needs two different currencies");
        }
        if !(rate.is_finite() && rate > 0.0) {
            return invalid("a rate must be positive");
        }
        self.rates.insert((from, to), (date, rate));
        Ok(())
    }

    // ---- investments -----------------------------------------------------

    pub fn add_security(&mut self, name: &str, symbol: &str) -> EditResult<SecurityId> {
        let name = name.trim();
        if name.is_empty() {
            return invalid("a security needs a name");
        }
        if let Some(s) = self.securities.iter().find(|s| s.name.to_lowercase() == name.to_lowercase()) {
            return Ok(s.id);
        }
        let id = Self::next_of(&self.securities, |s| s.id);
        self.securities.push(Security { id, name: name.to_string(), symbol: symbol.trim().to_uppercase() });
        Ok(id)
    }

    pub fn update_security(&mut self, id: SecurityId, name: &str, symbol: &str) -> EditResult<()> {
        let s = self.securities.iter_mut().find(|s| s.id == id).ok_or(EditError::UnknownSecurity)?;
        if name.trim().is_empty() {
            return invalid("a security needs a name");
        }
        s.name = name.trim().to_string();
        s.symbol = symbol.trim().to_uppercase();
        Ok(())
    }

    /// Records a price (replacing one on the same date).
    pub fn set_price(&mut self, sec: SecurityId, date: NaiveDate, price: f64) -> EditResult<()> {
        self.security(sec).ok_or(EditError::UnknownSecurity)?;
        if !(price.is_finite() && price > 0.0) {
            return invalid("a price must be positive");
        }
        let v = self.prices.entry(sec).or_default();
        v.retain(|(d, _)| *d != date);
        v.push((date, price));
        v.sort_by_key(|(d, _)| *d);
        Ok(())
    }

    pub fn add_trade(&mut self, input: &TradeInput) -> EditResult<TxnId> {
        let id = self.new_txn_id();
        let group = self.build_trade(id, input, &mut Vec::new())?;
        self.transactions.extend(group);
        self.reindex();
        Ok(id)
    }

    pub fn update_trade(&mut self, id: TxnId, input: &TradeInput) -> EditResult<()> {
        let t = self.txn(id).ok_or(EditError::UnknownTransaction)?;
        let root = if t.trade.is_some() { id } else { t.other_leg.ok_or(EditError::UnknownTransaction)? };
        let members: Vec<TxnId> = std::iter::once(root).chain(self.txn(root).and_then(|t| t.other_leg)).collect();
        let removed = self.remove_ids(&members);
        let mut reuse: Vec<(AccountId, TxnId, Status)> = removed.iter().filter(|t| t.id != root).map(|t| (t.account, t.id, t.status)).collect();
        match self.build_trade(root, input, &mut reuse).and_then(|g| keeps_reconciled(&removed, &g).map(|_| g)) {
            Ok(g) => {
                self.transactions.extend(g);
                self.reindex();
                Ok(())
            }
            Err(e) => {
                self.transactions.extend(removed);
                self.reindex();
                Err(e)
            }
        }
    }

    pub fn trade_input(&self, id: TxnId) -> EditResult<TradeInput> {
        let t = self.txn(id).ok_or(EditError::UnknownTransaction)?;
        let t = if t.trade.is_some() { t } else { t.other_leg.and_then(|p| self.txn(p)).ok_or(EditError::UnknownTransaction)? };
        let tr = t.trade.ok_or(EditError::UnknownTransaction)?;
        Ok(TradeInput {
            account: t.account,
            date: t.date,
            security: t.security.ok_or(EditError::UnknownSecurity)?,
            action: tr.action,
            quantity: tr.quantity,
            price: tr.price,
            commission: tr.commission,
            amount: Some(t.amount.abs()),
            category: t.category,
            memo: t.memo.clone(),
        })
    }

    fn build_trade(&mut self, id: TxnId, input: &TradeInput, reuse: &mut Vec<(AccountId, TxnId, Status)>) -> EditResult<Vec<Transaction>> {
        let acct = self.ensure_account(input.account)?;
        if acct.kind != AccountKind::Investment || acct.is_watch_list() {
            return invalid("trades go in an investment account");
        }
        self.security(input.security).ok_or(EditError::UnknownSecurity)?;
        let gross = Amount::of_shares(input.quantity, input.price);
        let (inv_amount, cash_moves) = match input.action {
            InvestAction::Buy => {
                if input.quantity <= 0.0 {
                    return invalid("enter the number of shares");
                }
                (gross + input.commission, true)
            }
            InvestAction::Sell => {
                if input.quantity <= 0.0 {
                    return invalid("enter the number of shares");
                }
                (-(gross - input.commission), true)
            }
            InvestAction::Dividend | InvestAction::Interest | InvestAction::ReturnOfCapital => {
                let a = input.amount.unwrap_or(gross).abs();
                if a.is_zero() {
                    return invalid("enter the amount received");
                }
                (-a, true)
            }
            InvestAction::ReinvestDividend | InvestAction::ReinvestInterest | InvestAction::AddShares => (gross, false),
            InvestAction::RemoveShares => (-gross, false),
            InvestAction::Other(_) => return invalid("unsupported investment action"),
        };
        let cash = if cash_moves { self.investment_cash(input.account) } else { None };
        let mut main = Transaction {
            trade: Some(Trade { action: input.action, quantity: input.quantity, price: input.price, commission: input.commission }),
            id,
            account: input.account,
            date: input.date,
            amount: inv_amount,
            payee: None,
            category: input.category,
            transfer: cash,
            other_leg: None,
            split_parent: None,
            memo: input.memo.trim().to_string(),
            number: String::new(),
            status: Status::Uncleared,
            splits: Vec::new(),
            security: Some(input.security),
            mirror: false,
        };
        let mut out = Vec::new();
        if let Some(cash) = cash {
            let (lid, st) = match reuse.iter().position(|(a, _, _)| *a == cash) {
                Some(i) => {
                    let (_, l, s) = reuse.remove(i);
                    (l, s)
                }
                None => (self.new_txn_id(), Status::Uncleared),
            };
            main.other_leg = Some(lid);
            out.push(Transaction {
                trade: None,
                id: lid,
                account: cash,
                date: input.date,
                amount: -inv_amount,
                payee: None,
                category: None,
                transfer: Some(input.account),
                other_leg: Some(id),
                split_parent: None,
                memo: main.memo.clone(),
                number: String::new(),
                status: st,
                splits: Vec::new(),
                security: None,
                mirror: true,
            });
        }
        out.insert(0, main);
        Ok(out)
    }
}

/// An account as entered in the account form.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountInput {
    pub name: String,
    pub kind: AccountKind,
    pub currency: Option<CurrencyId>,
    pub opening_balance: Amount,
    pub opened: Option<NaiveDate>,
    /// Asset financed by a loan (loans only).
    pub related: Option<AccountId>,
    pub credit_limit: Option<Amount>,
    pub number: String,
    pub comment: String,
    pub favorite: bool,
}

impl AccountInput {
    pub fn new(name: &str, kind: AccountKind) -> Self {
        AccountInput {
            name: name.to_string(),
            kind,
            currency: None,
            opening_balance: Amount::ZERO,
            opened: None,
            related: None,
            credit_limit: None,
            number: String::new(),
            comment: String::new(),
            favorite: false,
        }
    }

    pub fn from_account(a: &Account) -> Self {
        AccountInput {
            name: a.name.clone(),
            kind: a.kind,
            currency: a.currency,
            opening_balance: a.opening_balance,
            opened: a.opened,
            related: if a.kind == AccountKind::Investment { None } else { a.related },
            credit_limit: a.credit_limit,
            number: a.number.clone(),
            comment: a.comment.clone(),
            favorite: a.favorite,
        }
    }

    fn to_account(&self, id: AccountId) -> Account {
        Account {
            id,
            name: self.name.trim().to_string(),
            kind: self.kind,
            opening_balance: self.opening_balance,
            opened: self.opened,
            currency: self.currency,
            closed: false,
            favorite: self.favorite,
            related: self.related,
            credit_limit: self.credit_limit,
            number: self.number.trim().to_string(),
            comment: self.comment.trim().to_string(),
            watch_list: false,
            loan: None,
        }
    }
}

/// How a series ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScheduleEnd {
    Never,
    AfterCount(i32),
    OnDate(NaiveDate),
}

impl ScheduleEnd {
    fn apply(self, s: &mut Scheduled) {
        match self {
            ScheduleEnd::Never => {}
            ScheduleEnd::AfterCount(n) => s.max_count = Some(n.max(1)),
            ScheduleEnd::OnDate(d) => s.end_date = Some(d),
        }
    }
}

/// A scheduled series as entered in the bill form.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleInput {
    pub txn: TxnInput,
    pub frequency: Frequency,
    pub start: NaiveDate,
    pub end: ScheduleEnd,
    /// Record each occurrence automatically this many days before it is due.
    pub auto_enter: Option<u32>,
}

impl ScheduleInput {
    fn check(&self) -> EditResult<()> {
        if !(0..=5).contains(&self.frequency.code) || self.frequency.count <= 0.0 {
            return invalid("choose how often it repeats");
        }
        if let ScheduleEnd::OnDate(d) = self.end {
            if d < self.start {
                return invalid("the end date is before the first date");
            }
        }
        if self.auto_enter.is_some_and(|n| n > 365) {
            return invalid("enter it automatically at most 365 days in advance");
        }
        Ok(())
    }
}

impl Scheduled {
    /// Recomputes `next_date` and `finished` from start and progress.
    pub fn refresh(&mut self) {
        let next = self.start.and_then(|s| self.frequency.occurrence(s, self.next_index));
        self.finished =
            next.is_none() || self.max_count.is_some_and(|m| self.next_index >= m) || matches!((next, self.end_date), (Some(n), Some(e)) if n > e);
        self.next_date = if self.finished { None } else { next };
    }
}

/// An investment entry as typed in the investment form.
#[derive(Debug, Clone, PartialEq)]
pub struct TradeInput {
    pub account: AccountId,
    pub date: NaiveDate,
    pub security: SecurityId,
    pub action: InvestAction,
    pub quantity: f64,
    pub price: f64,
    pub commission: Amount,
    /// Cash amount for dividends/interest (defaults to quantity × price).
    pub amount: Option<Amount>,
    /// Income category for dividends/interest.
    pub category: Option<CategoryId>,
    pub memo: String,
}
