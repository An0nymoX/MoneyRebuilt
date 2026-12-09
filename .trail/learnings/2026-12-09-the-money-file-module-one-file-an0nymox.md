---
title: "The Money file module: one file per table, open and save in mod.rs"
author: An0nymoX
date: 2026-12-09
branch: ticket/14
cost: { minutes: 57, tokens: 78455 }
id: l-27690433
scope: repo
status: active
src: agent
touches:
  - crates/mny-model/src/money/mod.rs
  - crates/mny-model/src/money/rows.rs
  - crates/mny-model/src/money/accounts.rs
---

## Decided
- crates/mny-model/src/money/mod.rs holds the only two entry points, money::open and money::save (Tables, the rewrite, the structural verify and the read-back check). Each Money table has its own file in money/ (accounts, categories, payees, transactions, scheduled, budgets, securities, file_info), created up front as doc-only stubs so parallel tickets fill their own file instead of adding module lines to mod.rs.
- open and save call one line per table, separated by blank lines, so two branches moving different tables don't touch adjacent lines and merge without conflicts. A table not yet moved still calls load::load_* or mnysave::write_*.
- Shared helpers live in money/rows.rs (value decoders, read_table, Rows, put_* setters that write a column only when its meaning changed, keep_order, mirror, stamp_new, touch); Money's handle counters and assign_ids in money/ids.rs; the whole-Book read-back check in money/check.rs.
- LoadError and MnySaveError now live in money/mod.rs; mny_model::LoadError, mnysave::save_to_money, mnysave::MnySaveError and mnysave::balance_cache_mismatches remain as thin re-exports so callers and tests are unchanged until load.rs and mnysave.rs are deleted.

## Watch out
- The accounts part (money/accounts.rs) also owns XACCT: the mirror rows and the masked balance caches, and balance_cache_mismatches.
