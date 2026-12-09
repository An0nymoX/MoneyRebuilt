//! Money's codes for account kinds, investment actions and transaction
//! statuses: one two-way table each, read and saved the same way.

use mny_model::money::codes::{account_kind, invest_action, status};
use mny_model::{AccountKind, InvestAction, Status};

#[test]
fn every_account_kind_code_reads_and_saves_as_the_same_number() {
    assert!(!account_kind::KNOWN.is_empty());
    for &(code, kind) in account_kind::KNOWN {
        assert_eq!(account_kind::decode(code), kind, "code {code}");
        assert_eq!(account_kind::encode(account_kind::decode(code)), code, "code {code}");
    }
    // Known-good codes from FORMAT.md (`ACCT.at`).
    assert_eq!(account_kind::decode(0), AccountKind::Bank);
    assert_eq!(account_kind::decode(5), AccountKind::Investment);
    assert_eq!(account_kind::encode(AccountKind::Loan), 6);
}

#[test]
fn an_unknown_account_kind_code_survives_as_other() {
    assert_eq!(account_kind::decode(42), AccountKind::Other(42));
    assert_eq!(account_kind::encode(account_kind::decode(42)), 42);
}

#[test]
fn every_investment_action_code_reads_and_saves_as_the_same_number() {
    assert!(!invest_action::KNOWN.is_empty());
    for &(code, action) in invest_action::KNOWN {
        assert_eq!(invest_action::decode(code), action, "code {code}");
        assert_eq!(invest_action::encode(invest_action::decode(code)), code, "code {code}");
    }
    // Confirmed from data (FORMAT.md, `TRN.act`).
    assert_eq!(invest_action::decode(1), InvestAction::Buy);
    assert_eq!(invest_action::decode(2), InvestAction::Sell);
    assert_eq!(invest_action::encode(InvestAction::Dividend), 3);
}

#[test]
fn an_unknown_investment_action_code_survives_as_other() {
    assert_eq!(invest_action::decode(77), InvestAction::Other(77));
    assert_eq!(invest_action::encode(invest_action::decode(77)), 77);
}

#[test]
fn every_status_code_reads_and_saves_as_the_same_number() {
    assert_eq!(status::KNOWN.len(), 3);
    for &(code, s) in status::KNOWN {
        assert_eq!(status::decode(code), s, "code {code}");
        assert_eq!(status::encode(status::decode(code)), code, "code {code}");
    }
    // FORMAT.md: `cs` 0 uncleared, 1 cleared, 2 reconciled.
    assert_eq!(status::decode(2), Status::Reconciled);
    assert_eq!(status::encode(Status::Cleared), 1);
}

#[test]
fn an_unknown_status_code_reads_as_uncleared() {
    // Status has no `Other`: Money only uses 0–2, and anything else has
    // always been read as uncleared.
    assert_eq!(status::decode(9), Status::Uncleared);
}
