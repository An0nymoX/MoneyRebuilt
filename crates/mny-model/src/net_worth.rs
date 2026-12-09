//! **Net worth** on a date: the one definition home, the accounts screen and
//! the net-worth report all use.

use std::collections::BTreeMap;

use crate::{AccountGroup, AccountId, Amount, Book, NaiveDate};

/// **Net worth** on one date, in the default currency, with the subtotal of
/// each account group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetWorth {
    pub total: Amount,
    /// Subtotal per account group; groups without a counted account are absent.
    pub groups: BTreeMap<AccountGroup, Amount>,
    /// Accounts left out because no stored rate converts their currency.
    pub unconverted: Vec<AccountId>,
}

impl NetWorth {
    /// Subtotal of one account group (zero when it has no account).
    pub fn group(&self, group: AccountGroup) -> Amount {
        self.groups.get(&group).copied().unwrap_or_default()
    }
}

impl Book {
    /// **Net worth** at the end of `day`: every account's value on that date,
    /// in the default currency. An investment account counts its open
    /// **Positions** and its cash account, a watch list counts nothing, and
    /// liabilities (negative balances) count against the total. Foreign
    /// currencies convert at the one stored rate.
    pub fn net_worth(&self, day: NaiveDate) -> NetWorth {
        let mut nw = NetWorth::default();
        // Top-level accounts only: an investment account already counts its cash.
        for a in self.accounts.iter().filter(|a| !a.is_watch_list() && self.cash_owner(a.id).is_none()) {
            let value = self.account_value(a.id, day);
            let from = a.currency.or(self.info.default_currency);
            let converted = match from {
                Some(f) => self.convert(value, f, self.info.default_currency.unwrap_or(f)),
                None => Some(value),
            };
            match converted {
                Some(v) => {
                    *nw.groups.entry(a.kind.group()).or_default() += v;
                    nw.total += v;
                }
                None => nw.unconverted.push(a.id),
            }
        }
        nw
    }
}
