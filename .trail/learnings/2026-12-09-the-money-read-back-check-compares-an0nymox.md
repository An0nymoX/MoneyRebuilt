---
title: The Money read-back check compares the whole Book as JSON
author: An0nymoX
date: 2026-12-09
branch: ticket/2
cost: { minutes: 34, tokens: 24866 }
id: l-78af0f67
scope: repo
status: active
src: agent
touches:
  - "crates/mny-model/src/mnysave.rs#compare"
---

## Decided
- mnysave::compare serializes both Books to serde_json (after mnysave::snapshot), trims every string, and diffs the trees; lists of objects with an `id` are matched by id, so a mismatch reads like `accounts[id 18].currency: expected null, read 44`. A new field on any entity, or a new Book collection, is compared with no change to the check, because it is part of the serialized Book.
- Fields that legitimately differ go in NOT_COMPARED (field, reason, clear fn). Rules the saver itself applies (an account without a currency is written in the file's default currency) go in snapshot, applied to both sides, not in NOT_COMPARED.
- Entities derive PartialEq so tests can assert_eq whole entities after a save.

## Watch out
- Turning on the whole-Book check found a real loss at once: a budget's modified date (BGT.dtSerial) was not written when only its items changed. write_budgets now writes it.
- Sample-file tests are #[ignore = "needs Money 2005 sample.mny"]; run them with cargo test -- --include-ignored. That includes mny-jet's roundtrip tests and the fixture crate's expected.rs. Model tests share d/eur/cents/cat/sample_db/sample_book from tests/common/mod.rs (cat uses category_from_path).
