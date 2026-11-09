---
title: "Headless UI tests must act on real widgets, and the bill reminder opens first"
author: An0nymoX
date: 2026-11-09
branch: main
cost: { minutes: 1, tokens: 1857 }
id: l-abee598e
scope: repo
status: active
src: agent
touches:
  - app/tests/ui.rs
  - app/src/views/performance.rs
  - app/src/views/search.rs
  - app/src/app.rs
---

## Decided
- Anything a test (or a screen reader) must click is a real interactive widget with an accessible name: a selectable label or button inside the table row, not just a clickable row. The kittest click goes through accesskit to that node; a row's own sense and plain labels never receive it.
- Assertions on amounts match the number only, because the formatter puts a non-breaking space before the currency symbol.

## Tried and ruled out
- Clicking the label text of a row made with the table builder: nothing happens, the selection never changes.
- `query_by_label` for a value shown both in a summary tile and in the table: it panics on two matches.

## Watch out
- Opening a file that has a bill overdue or due within 7 days shows the reminders dialog first; it is modal and swallows the next click. Close it in the test, or keep test bills further out.
- Sidebar items share names with screen controls ("Accounts", account names). The click helper takes the first non-label match, which is often the sidebar entry.

In the code:
- app/tests/ui.rs: the `click` helper; use `get_by_role_and_label(Role::ComboBox, "Accounts")` for a combo, `.rfind(...)` over `get_all_by_label` for a popup entry, `query_all_by_label_contains("960,00").next()` for repeated values.
- app/src/views/performance.rs `positions_table`: the security name is `ui.selectable_label(...)`, OR-ed with `row.response().clicked()`.
- app/src/app.rs `set_doc`: opens the reminders when `settings.remind` and anything is due within `remind_days` (default 7).
