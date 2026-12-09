---
title: "Deepening the model: each rule gets one home, and some tempting refactors were ruled out"
author: An0nymoX
date: 2026-12-09
branch: docs/domain-glossary
cost: { minutes: 32, tokens: 218482 }
id: l-cecbb7ba
scope: repo
status: active
src: agent
touches:
  - GLOSSARY.md
  - docs/adr/0001-native-files-drop-money-only-values.md
---

## Decided
- The model deepening is planned in GitHub issue #1, with sub-issues #2–#13. The domain words are in GLOSSARY.md; use them (Transfer / Leg / Entered leg / Mirror leg, Position, Cost, Net worth, Period, Reconciled, Unreconcile, Uncategorised).
- Each Money table is mapped once, with reading and saving side by side, and the read-back check after a save compares whole entities. A new field is then checked automatically instead of through a hand-kept list.
- FIFO lots are the only cost basis. "Reconciled" is final, and only an explicit Unreconcile undoes it. Each date preset label has one meaning everywhere; reports default to "Year to date".
- Native files drop values only Money understands (ADR-0001), so converting to a native file is one-way.

## Tried and ruled out
- A declarative column ↔ field ↔ converter table driving read, write and check: split lines, transfer links and "write a column only if it changed" don't map one column to one field, so it would need escape hatches. One module per table, with reading and saving side by side, was chosen instead.
- Letting the fixture crate reuse the new mapping: it must stay an independent oracle, or a mapping bug would pass its own test.
- Choosing the save destination (Money or native) when a file opens: Doc is already deep, and the order of background saves around a password change was hard to get right. Not worth it unless a third destination appears.
- A rolling "Last 12 months": the label now means 12 whole months. A rolling window would need its own label.

## Watch out
- The read-back check had already drifted before #2: it skipped auto-enter days, credit limit, tax-related, check number and budget months. Don't add a new hand-kept field list anywhere.
- Tests that need Money's sample.mny must be marked ignored with a reason, never return early, or they show as passed on machines without Money.

In the code: GLOSSARY.md, docs/adr/0001-native-files-drop-money-only-values.md; issues #1–#13 on An0nymoX/MoneyRebuilt; mnysave::compare is the drifted check; performance::positions becomes the one Position.
