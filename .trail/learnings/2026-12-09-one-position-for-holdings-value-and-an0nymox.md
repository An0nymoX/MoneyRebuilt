---
title: "One Position for holdings, value and performance (#7)"
author: An0nymoX
date: 2026-12-09
branch: ticket/7
cost: { minutes: 70, tokens: 61416 }
id: l-a3565b25
scope: repo
status: active
src: agent
touches:
  - "crates/mny-model/src/lib.rs#account_value"
  - "crates/mny-model/src/performance.rs#open_positions"
  - "crates/mny-model/src/amount.rs#of_shares"
---

Holdings are performance::open_positions(book, acct, day); Book::holdings and the Holding type are gone. Position::value() now falls back to Cost when there is no price on or before the day; Position::market_value() is the Option for callers that must tell unpriced positions apart (Totals.unpriced, the performance table, unrealized gains). Book::securities_value and account_value take a day, but only the securities side is valued as of that day: the cash account and ordinary accounts still use the full balance. That was kept on purpose so the register header keeps matching its last running balance; whether balances should be as of the day too belongs to the Net worth ticket (#8). Every quantity x price -> Amount goes through Amount::of_shares (round half away from zero); app/src/charts.rs::amount is an f64 -> Amount conversion, not a share value, so it was left alone. Tests that want 'every trade' pass NaiveDate::MAX or valuation_day(book, last date).
