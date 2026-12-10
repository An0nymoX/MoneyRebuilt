---
title: "Scheduled transactions in the Money file module; finished only via Scheduled::refresh"
author: An0nymoX
date: 2026-12-10
branch: ticket/17
cost: { minutes: 176, tokens: 488481 }
id: l-6950e052
scope: repo
status: active
src: agent
touches:
  - crates/mny-model/src/money/scheduled.rs
  - crates/mny-model/src/store.rs
  - crates/mny-model/src/load.rs
  - crates/mny-model/src/money/mod.rs
---

## Decided
- crates/mny-model/src/money/scheduled.rs decodes and saves the BILL table (read/write). read builds each Scheduled from raw fields with next_date None and finished false, then calls Scheduled::refresh (edit.rs), so the finished rule lives only in refresh; the copy that was in load.rs is gone.
- Templates are TRN rows, so the transactions reader (load::load_transactions for now, money/transactions.rs after #16) returns them as a HashMap<i32, Transaction> and money::open passes them to scheduled::read on its own line.
- store::open_bytes no longer calls refresh after a native file loads: finished and next_date are serialized, and every writer (the Money reader and each scheduled edit) already refreshed them, so the call was redundant.

## Watch out
- When #16 moves load_transactions, it must keep returning the templates for scheduled::read.
