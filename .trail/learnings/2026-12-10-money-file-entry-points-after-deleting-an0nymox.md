---
title: Money file entry points after deleting the old reader and saver
author: An0nymoX
date: 2026-12-10
branch: ticket/19
cost: { minutes: 205, tokens: 751990 }
id: l-dd17144f
scope: repo
status: active
src: agent
touches:
  - crates/mny-model/src/money/mod.rs
  - crates/mny-model/src/lib.rs
  - app/src/doc.rs
---

## Decided
- mnysave.rs, Book::open and Book::from_database are gone (#19). Every caller opens a Money file with mny_jet::Database::open (or from_bytes) then money::open(&db), and saves with money::save(&db, &book). There is no path-taking helper: the caller owns the Database because save needs it again.
- money::balance_cache_mismatches is re-exported at the module root: the spec keeps "the check of Money's cached account balances" available, and it changes nothing, so it does not bypass the read-back check.
- The Money table rules that sat in mny-model's crate doc (TRN, grftt bits, TRN_SPLIT, balance formula) moved to money/mod.rs's module doc.
- mny-fixture's test reads the generated file through money::open (dev-dependency only); the row builder in src/ stays independent of the module.

## Watch out
- To fuzz the reader now, call money::open(&db) where the older learning says Book::from_database. Run on #19: 3 seeds x 10,000 damaged sample copies, 0 panics, 0 aborts.
