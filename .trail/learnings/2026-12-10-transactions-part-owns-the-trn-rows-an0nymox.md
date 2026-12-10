---
title: Transactions part owns the TRN rows of Scheduled Templates
author: An0nymoX
date: 2026-12-10
branch: ticket/16
cost: { minutes: 167, tokens: 484568 }
id: l-7ca61388
scope: repo
status: active
src: agent
touches:
  - crates/mny-model/src/money/transactions.rs
  - crates/mny-model/src/money/mod.rs
  - crates/mny-model/src/load.rs
---

## Decided
- crates/mny-model/src/money/transactions.rs (read, write) owns every TRN row MoneyRebuilt models, including the Templates of Scheduled transactions: TRN, TRN_SPLIT, TRN_XFER and TRN_INV are one table group, and write emits each Template's TRN row (frq, cFrqInst, the SCHEDULED grftt bit) because BILL rows only point at them by lHtrn.
- transactions::read(db, &mut book) sets book.transactions and book.skipped and returns the decoded Templates keyed by TRN handle; money::open hands that map to the Scheduled part (load::load_scheduled until #17 moves BILL into money/scheduled.rs). So the Scheduled part never decodes TRN rows itself.

## Watch out
- read needs book.accounts already set (rows of unknown accounts are skipped), so in money::open the accounts line must stay before the transactions line.
