---
title: peer split into other_leg and split_parent
author: An0nymoX
date: 2026-12-10
branch: ticket/21
cost: { minutes: 214, tokens: 769265 }
id: l-b5ef3cf6
scope: repo
status: active
src: agent
touches:
  - crates/mny-model/src/lib.rs
  - crates/mny-model/src/store.rs
  - crates/mny-model/src/money/transactions.rs
---

## Decided
- Transaction.peer meant two things, so it became two fields: other_leg (the other Leg of a Transfer when both Legs are transactions, including trade cash legs) and split_parent (on the Mirror leg of a split's transfer line, the split transaction). Split.peer became Split.other_leg (the line's Mirror leg).
- Old native files: Split reads its old peer through serde alias "peer". Transaction cannot use an alias because the old value is ambiguous; store::name_leg_links decides on the JSON value: it is split_parent when a split line of the pointed-to transaction has this transaction as its leg, else other_leg.
- editable_root now trusts split_parent directly instead of searching the parent's lines.

## Watch out
- The TRN_XFER writer in money/transactions.rs skips a top-level other_leg pointing at a transaction with splits, as the old peer code did; keep that guard.
