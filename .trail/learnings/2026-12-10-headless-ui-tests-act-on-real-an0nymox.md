---
title: "Headless UI tests act on real widgets with accessible names, and the bill reminder opens first"
author: An0nymoX
date: 2026-12-10
branch: chore/retro-guardrails
cost: { minutes: 250, tokens: 1161572 }
id: l-56e8ca5f
scope: repo
status: active
replaces: l-abee598e
src: agent
touches:
  - app/src/doc.rs
  - app/src/forms.rs
  - app/src/views/home.rs
  - app/src/views/lists.rs
  - app/src/views/loans.rs
  - app/src/views/register.rs
  - app/src/views/reports.rs
  - crates/mny-fixture/tests/expected.rs
  - crates/mny-jet/src/bin/mny-dump.rs
  - crates/mny-model/examples/budget.rs
---

## Decided
- Anything a test (or a screen reader) must activate is a real interactive widget with an accessible name: a selectable label or button inside the table row. The kittest click goes through accesskit to that widget's node; a table-builder row's own `row.response()` and plain `ui.label` nodes never receive it.
- Assertions on amounts match the number only, because the formatter puts a non-breaking space before the currency symbol.
- Reading label nodes is fine: helpers that collect a row's label text to check order, or skip label nodes to find the widget to activate, are not the ruled-out pattern below.
- The glossary's _Avoid_ terms are a reviewer rule in the coding standards: most occurrences share the word but not the meaning, so only a reader can tell them apart.

## Tried and ruled out
- Selecting a table-builder row by activating its plain label node: the row's selection never changes, because the row response gets no accesskit action.
- `query_by_label` for a value shown both in a summary tile and in the table: it panics on two matches.
- A test or hook grepping sources for the _Avoid_ words: it flags chart "series", a loan's amortisation "Installment", Money's own BILL table and the Bills screen, and the serde `peer` alias that keeps old native files readable. The allowlist would outgrow the rule.

## Watch out
- Opening a file that has a bill overdue or due within 7 days shows the reminders dialog first; it is modal and swallows the next click. Close it in the test, or keep test bills further out.
- Sidebar items share names with screen controls ("Accounts", account names). The click helper takes the first non-label match, which is often the sidebar entry.

In the code:
- app/tests/ui.rs: the `click` helper; use `get_by_role_and_label(Role::ComboBox, "Accounts")` for a combo, `.rfind(...)` over `get_all_by_label` for a popup entry, `query_all_by_label_contains("960,00").next()` for repeated values. The `offered` and `register_rows` helpers only read labels.
- app/src/views/performance.rs `positions_table`: the security name is `ui.selectable_label(...)`, OR-ed with `row.response().clicked()`.
- app/src/app.rs `set_doc`: opens the reminders when `settings.remind` and anything is due within `remind_days` (default 7).
- Flag a term only when it carries the glossary's meaning ("series" for a Scheduled transaction, "peer" for a Leg, "holding" for a Position, "date range" for a Period).

- CODING_STANDARDS.md "Domain words"; GLOSSARY.md _Avoid_ lines.
