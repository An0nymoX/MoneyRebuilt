---
title: A small fixed-seed damaged-file guard is kept; the register cache test reuses rows across an edit
author: An0nymoX
date: 2026-12-10
branch: review-fixes
cost: { minutes: 233, tokens: 807523 }
id: l-8be8b1aa
scope: repo
status: active
replaces: l-40696456
src: agent
touches:
  - app/src/views/register.rs
---

## Decided
- A cheap damaged-file guard lives in the test suite, next to the throwaway fuzz program method: damaged_money_file.rs flips 1 to 64 bits in 300 copies of sample.mny (xorshift, fixed seed, so a failure is reproducible) and reads each through Database::from_bytes and money::open under catch_unwind, because a regression in the reader's caps should fail a test, not wait for the next manual fuzz run. It asserts most copies still open, so it cannot pass by reading nothing. Large runs (3 seeds x 10,000 files) still use a throwaway program, because they take minutes.
- The register's id-keyed cache (#23) is tested through Cache::build and Cache::row in app/src/views/register.rs: rows cached before an older transaction is entered must still read the same transactions. The UI test in app/tests/ui.rs cannot catch a return to position keys, because every edit bumps Doc::revision, which is in the cache key, so the cache is always rebuilt. The unit test was checked red against a position-keyed Cache.

## Watch out
- catch_unwind does not catch an allocation abort: a crash of that kind kills the whole test binary instead of failing the assert. Cap every with_capacity sized from the file.
- Dates read from the file can be far out of range: use checked date arithmetic.
