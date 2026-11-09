---
title: Fuzz the Money reader with damaged copies of the sample file; no harness is kept in the repo
author: An0nymoX
date: 2026-11-09
branch: main
cost: { minutes: 33, tokens: 683395 }
id: l-40696456
scope: repo
status: active
src: agent
touches:
  - app/src/doc.rs
  - app/src/i18n_fr.txt
  - app/src/views/performance.rs
  - crates/mny-model/src/performance.rs
  - crates/mny-model/tests/performance.rs
  - README.md
  - app/src/app.rs
  - crates/mny-model/src/store.rs
  - crates/mny-model/tests/store.rs
  - docs/FORMAT.md
---

## Decided
- The parser was fuzzed with a throwaway example program, deleted afterwards, rather than a cargo-fuzz target: cargo-fuzz needs nightly and libFuzzer, which this Windows MSVC setup does not have.
- Method: copy sample.mny into memory, flip 1 to 64 random bytes, then Database::from_bytes and Book::from_database under catch_unwind. Run 3 seeds × 10,000 files. Run the same on QIF/OFX statements with mutated lines through exchange::parse.

## Tried and ruled out
- Fuzzing only after decryption: page damage in encrypted pages 1–14 also has to be covered, so damage the raw file.

## Watch out
- An allocation sized from a count stored in the file aborts the process; catch_unwind cannot catch that. Cap every with_capacity that reads a length or row count from the file.
- Dates read from the file can be far out of range: use chrono's checked_add_months/checked_sub_days and Duration::try_days, never expect() on date arithmetic.
- The run found 5 crashes, all fixed in 36d1595; after the fixes: 0 panics, 0 aborts.

In the code: crates/mny-jet/src/table.rs (rows_with_pos, read_long_value caps), crates/mny-model/src/report.rs (checked_add_months, month_end), crates/mny-model/src/load.rs (check_number).
