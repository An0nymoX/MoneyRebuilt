# MoneyRebuilt

An open-source, GPU-accelerated personal-finance app written in Rust that
opens Microsoft Money (`.mny`) files directly. Money was discontinued in
2009; this project lets you keep using your data in a fast, modern
application.

**Status:** full personal-finance manager, in French or English. Money files
open read-only; you can then edit one in place (Money keeps using it), convert
it into a MoneyRebuilt file (`.mrb`), or start a new file.

## Features

* Opens Money 2005-era files (Jet 4 / MSISAM), including password-protected
  ones. The password decrypts the file in memory and is never stored.
* **Money files, edited in place:** *Edit this file* writes your changes
  back into the `.mny` (after a dated backup), as Money's own engine would:
  only the tables that changed are rewritten, with all their indexes rebuilt
  (Jet's B-trees and "General" text sort order, reproduced byte for byte),
  Money's id counters advanced, and every save read back and checked before
  the file is replaced. Close Money while MoneyRebuilt edits the file.
* **Files:** *File → Convert to a MoneyRebuilt file* turns a Money file into a
  `.mrb`; *New file* starts one with everyday categories (French or English)
  and a default currency. Changes are saved automatically, the file is
  backed up (10 copies) each time it is opened, and it can be protected with
  a password (AES-256-GCM, Argon2id key). Converting a password-protected
  Money file gives a `.mrb` protected by the same password, and setting or
  changing a password re-encrypts the backups too. Undo/redo with Ctrl+Z /
  Ctrl+Y.
* **Overview:** net worth, cash, investments and debts; 12-month cash flow;
  spending breakdown; upcoming bills; net worth over time.
* **Registers:** every account with running balance, splits, transfers,
  instant search and date filters (virtualised, so it stays smooth with tens
  of thousands of rows). Below the table, the entry form: payment, deposit or
  transfer, with a calendar date field (↑/↓ or +/− change the day), payee
  AutoComplete (the last entry for that payee fills the rest), a searchable
  category picker, splits, number, memo and status. Click a row to change or
  delete it; click its status mark to clear it.
* **Reconcile** an account against a statement (tick entries until the
  difference is zero; finish marks them R).
* **Import statements** (QIF, OFX/QFX — button or drag & drop on a register)
  with a preview: categories from the file or from the payee's history,
  likely duplicates unticked. **Export** a register as CSV (locale-aware
  separators) or QIF.
* **Investments:** holdings, market value from stored prices, gain/loss;
  buy, sell, dividend, interest, reinvestment and share transfers through
  the account's cash; securities list with price history and price updates.
* **Investment performance:** every position with its cost (lots, first in
  first out), value, unrealized and realized gains, dividends and interest
  (paid or reinvested) and annualized return (XIRR); lots and sales of a
  position; realized gains and income per year; totals in the default
  currency.
* **Bills & deposits:** create and edit series (Money's frequencies, end
  after N payments or on a date), record the next occurrence (adjusting it if
  needed) or skip it. Series can be entered automatically N days before they
  are due (Money's setting, read from and written to `.mny` files); when a
  file opens, **reminders** list what is overdue or due soon, each recorded or
  skipped in one click.
* **Find & replace** across every account: text (payee, memo, number,
  category, amount), account, category (with subcategories and split lines),
  payee, dates, amount range, type and status; then change the category,
  payee or status of the selection, or delete it, as one undoable step, or
  jump to an entry in its register.
* **Cash-flow forecast:** the projected balance of the everyday accounts (or
  one of them) over 1–12 months from bills, deposits, transfers and entries
  already dated in the future; overdue bills count today. Shows the lowest
  point and warns before the balance goes below zero.
* **Loans:** a wizard creates the loan account, its terms (amount, rate,
  frequency, number of payments, balloon, interest category) and the
  scheduled payment; each payment recorded is split between principal (a
  transfer to the loan) and interest, from the balance owed, as Money does.
  A loan screen shows what is owed, the payoff date, the interest left, the
  balance curve and the amortization schedule; terms can be changed. Money
  loans are read and written back.
* **Budgets** computed like Money's budget summary (scheduled bills included,
  income − spending "remaining"), with a plan editor (amount and frequency
  per category), several budgets, copy/rename/delete.
* **Accounts** (bank, card, cash, investment with its cash account, asset,
  loan, liability): create, edit, close/reopen, delete when unused.
  **Categories** (add, rename, move, hide, delete with reassignment) and
  **payees** (rename, merge, delete).
* **Reports:** spending/income by category, income vs expenses, net worth.
  Clicking a category (chart or list) shows the transactions behind it for
  the period, as in Money; a click on one opens it in its register.
* Multi-currency, using the exchange rates stored in the file; numbers and
  dates formatted for the file's locale (e.g. `1 428,07 €`, `26/07/2003`).
* **French or English interface** (follows Windows; the FR/EN button
  switches), Money's French vocabulary (opération, bénéficiaire, pointé,
  rapproché, échéancier…).
* Dark and light themes; every control has an accessible name (screen
  readers).

Money's sample file is decrypted, parsed and fully loaded in about 5 ms
(release build).

## Build & run

The Rust version is pinned in `rust-toolchain.toml`; rustup installs it on the
first build.

```sh
cargo run --release -p moneyrebuilt                  # then File → Open/New, or drag & drop a file
cargo run --release -p moneyrebuilt -- path\to\file.mny
```

## Workspace

| Crate | Role |
|---|---|
| `crates/mny-jet` | Jet 4 / MSISAM storage engine: header, decryption, catalog, rows, long values; a writer used to generate test files. Includes the `mny-dump` inspection tool. |
| `crates/mny-model` | Money domain model (accounts, transactions, splits, categories, payees, budgets, investments), report computations, editing operations (`edit`), the native file format (`store`), statement import/export (`exchange`). |
| `crates/mny-fixture` | Generates a large deterministic test file (11 years, ~6 000 transactions) with independently computed expected results. |
| `app` | The egui desktop application (a library plus the `moneyrebuilt` binary). |

## Testing

```sh
git config core.hooksPath .githooks   # once per clone: fmt + clippy before each commit
cargo test --workspace                             # tests that need no Money install
cargo test --workspace -- --include-ignored        # also the tests that read Money 2005's sample.mny
cargo run --release -p mny-fixture                              # writes fixtures/big.mny
cargo run -p mny-jet --bin mny-dump -- file.mny tables          # MNY_PASSWORD=... for protected files
cargo run -p mny-model --example summary -- file.mny
cargo run -p mny-model --example budget -- file.mny 2026-10     # budget report for a month
cargo run -p mny-model --example convert -- in.mny out.mrb      # Money file → MoneyRebuilt file
cargo run -p mny-jet --example verify -- file.mny               # integrity check (indexes, page maps)
cargo run --release -p mny-model --example save_money -- in.mny out.mny   # timed write-back (MNY_TIMING=1)
```

Tests that read `C:\Program Files (x86)\Microsoft Money 2005\sample.mny` are
marked `#[ignore = "needs Money 2005 sample.mny"]`, so a run without Money
lists them as ignored rather than passed.

The suite checks: rewriting every table of the sample rebuilds all 388 of its
indexes and passes the integrity check, and the untouched sample passes it
too; every index Money wrote is reproduced byte for byte by the key encoder;
saving a Money file without edits leaves every table identical, and saving
edits (new payee, category, account, payment, split, transfer, edited and
deleted transactions, bill, budget line, price, renamed payee) reads back
exactly, with Money's id counters advanced; the
sample's invariants (splits add up, transfers net to zero, every row
explained); on the generated file, every balance, investment position and
value, net worth across currencies, all bill schedules, 130 months of cash
flow and a budget month — against values the generator computed on its own;
every editing operation (transfers keep both legs in step, failed edits leave
the book unchanged, native files round-trip); statement import, duplicate
detection and export round-trips.

`app/tests/ui.rs` drives the real application headlessly (egui_kittest:
simulated input events inside the process, no window, no desktop
automation): creating an account in an empty file, entering a payment with a
searched category, AutoComplete, a transfer edited from the other account,
splits, undo/redo, deletion, recording and skipping a bill, editing a budget,
adding a category, importing a dropped statement, reconciling, buying and
selling shares, and editing a copy of Money's sample in place — then checks
the data and the file saved on disk. `app/tests/ui_fr.rs` does the same in
French, and a unit test checks that every interface string has a French
translation. `MR_TEST_SHOTS=<dir>` also saves screenshots; `MR_LANG=fr|en`
forces the language.

Files written by `mny-jet` are also checked with Microsoft's Jet 4.0 engine
(32-bit, present on Windows): `tools/jet-oracle.ps1` has Jet build a database,
`mny-jet` rewrite it, then Jet query it through every index, write into it and
compact it.

The app can also render one screen of a file to a PNG by itself:

```powershell
tools\devshot.ps1 -File fixtures\big.mny -Nav budget -Period 2026-10 -Out budget.png
```

The **Data inspector** screen shows any raw table of an opened Money file.

## How the format was recovered

See [docs/FORMAT.md](docs/FORMAT.md): the encryption scheme was traced in
Money's storage engine (`myisam05.dll`), the table semantics were
established from data and checked with invariant tests, and option lists
(e.g. bill frequencies) were read from Money's resource DLLs. MoneyRebuilt
contains no Microsoft code or assets.

## Roadmap

1. Loan amortisation schedules and the loan wizard.
2. Saving large Money files in the background (a save takes ~0.25 s for 6 000
   transactions).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.

## Disclaimer

MoneyRebuilt is an independent project. It is not affiliated with, endorsed
by or sponsored by Microsoft Corporation. Microsoft and Microsoft Money are
trademarks of Microsoft Corporation, used here only to name the file format
MoneyRebuilt reads. The file format was recovered for interoperability, so that
people can keep using their own data; MoneyRebuilt contains no Microsoft code
or assets.
