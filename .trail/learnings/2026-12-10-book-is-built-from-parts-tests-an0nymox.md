---
title: Book is built from Parts; tests change unmodelled data through native JSON
author: An0nymoX
date: 2026-12-10
branch: ticket/26
cost: { minutes: 217, tokens: 777749 }
id: l-6357d922
scope: repo
status: active
src: agent
touches:
  - crates/mny-model/src/lib.rs
  - crates/mny-model/src/store.rs
  - crates/mny-model/src/money/mod.rs
  - crates/mny-model/tests/mnysave.rs
  - crates/mny-model/tests/store.rs
---

## Decided
- Book no longer derives Deserialize (#26): the native file is read into crate-private Parts (same field names and serde attributes as Book's Serialize side) and turned into a Book only by Book::from_parts, which sorts transactions and builds the indexes. Book::into_parts lets money/ids.rs (assign_ids) change ids and rebuild. So no path, serde included, yields a Book with stale indexes; a new Book field must be added to both Book and Parts or the native file silently drops it on read.
- Writes tests used to make by hand got real edits where Money's UI has one: set_rate, set_watch_list (investment accounts only), set_category_tax_related, set_budget_period, set_budget_month (positive amount, signed by category kind like set_budget_item).
- Where no edit should exist (a currency's name, which the Money saver never writes; a damaged category tree), tests change the serialized native JSON and reopen it with store::from_bytes, instead of adding a test-only seam to Book.

## Watch out
- crates/mny-model/tests/fixtures/before-private-fields.json is a native file saved before #26; the store test compares its book JSON with a re-save as serde_json::Value, because prices is a HashMap and its key order is not stable. *.mrb is gitignored, so fixtures use .json.
