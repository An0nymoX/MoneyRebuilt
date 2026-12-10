---
title: "Typed facts replace Money's flags: mirror, watch_list, trade"
author: An0nymoX
date: 2026-12-10
branch: ticket/20
cost: { minutes: 203, tokens: 751990 }
id: l-6d3298b5
scope: repo
status: active
src: agent
touches:
  - crates/mny-model/src/lib.rs
  - crates/mny-model/src/money/transactions.rs
  - crates/mny-model/src/money/accounts.rs
  - crates/mny-model/src/store.rs
---

## Decided
- Transaction.mirror (bool) plus Transaction::leg() -> Option<Leg> instead of a Leg field: leg() is None whenever transfer is None, so there is no invalid state to keep in sync. Split::leg() is always Entered: on the sample no split line ever has the TRANSFER_TO bit, and the edit code only creates Mirror legs as top-level transactions.
- is_investment() is trade.is_some(): on the sample INVESTMENT (0x10) is set exactly on rows with act > 0, which is when money/transactions.rs builds a trade.
- The grftt constants moved into money/transactions.rs (private); the watch-list bit (0x200) lives in money/accounts.rs. managed_bits() derives TRANSFER, TRANSFER_TO, INVESTMENT, SPLIT_PARENT and SCHEDULED from the facts; other bits (e.g. 0x80 loan payment) stay from the row, or the typical row for a new one.
- BILL.st is no longer modelled: the writer leaves the column as the original row (or the typical row: 3 in the sample) has it.
- store::open_bytes reads the book as a serde_json::Value and upgrade_old_shape derives mirror and watch_list from the old flags field, and drops Scheduled.status, before deserializing.

## Watch out
- Editing a Transfer from its Mirror leg makes that leg the Entered one (update_transaction rebuilds the group from the edited leg); this was already so with the old bits.
