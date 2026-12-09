---
title: "Net worth has one definition (#8)"
author: An0nymoX
date: 2026-12-09
branch: ticket/8
cost: { minutes: 115, tokens: 207138 }
id: l-316c3ba5
scope: repo
status: active
src: agent
touches:
  - "crates/mny-model/src/lib.rs#account_value"
  - "crates/mny-model/src/report.rs#net_worth_series"
  - app/src/views/register.rs
---

Net worth is Book::net_worth(day) in net_worth.rs: top-level accounts (cash accounts fold into their investment account, watch lists skipped, closed accounts counted because a past date can hold money), each Book::account_value converted to the default currency at the one stored rate; accounts with no rate land in NetWorth.unconverted, not in the total. It also returns the per-AccountGroup subtotals, so home and the accounts screen read nw.group(g) instead of re-adding. report::net_worth_series lost its currency parameter and its own quantity/cost tally: it is net_worth at each month end, so dollar accounts now appear in the chart (converted) instead of being dropped. The as-of rule decided here: account_value is now fully as of the day, balances included (balance_on), because the report needs month-end balances and the screens must add up to the same figure. The one exception is the register header of an ordinary account, which keeps Book::balance (future-dated lines included) so it still matches the last running balance; the investment header and its cash tile use the as-of value. Book::account_value_default was deleted; use net_worth.
