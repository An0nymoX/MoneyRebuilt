# The Money `.mny` file format

Reverse-engineered from Microsoft Money 2005 (v14, French build) for
interoperability: reading your own data in an open-source application.
Evidence comes from two sources:

* **Static analysis** of Money's storage engine `myisam05.dll`
  (sha256 `bea5d4f5…c137`), decompiled with IDA/Hex-Rays through REA.
  Function addresses below refer to that image (base `0x33BA0000`).
* **Empirical validation** against Money 2005's bundled `sample.mny`, with
  invariant tests in `crates/mny-model/tests/sample.rs`.

Each claim below is marked **observed** (seen in code or data) or **inferred**.

## 1. Container: Jet 4 / MSISAM

A `.mny` file is a Jet 4 database — the engine behind Access 2000–2003 — as
written by Money's ISAM provider (`Microsoft.ISAM.OLEDB.1.0`, CLSID
`{7D0703CB-4C23-11d2-8882-00C04FD937F0}`).

| Item | Value | |
|---|---|---|
| Page size | 4096 bytes | observed |
| Page 0 magic | `00 01 00 00` | observed |
| Signature (offset 4) | `"MSISAM Database"` (vs `"Standard Jet DB"` for .mdb) | observed |
| Version dword (0x14) | `1` = Jet 4 | observed |

Page layout, table definitions, rows, long values and usage maps follow the
standard Jet 4 format as documented by the mdbtools and Jackcess projects;
`crates/mny-jet` implements them.

## 2. Encryption

### Header mask — `sub_33BBFFE9`, `sub_33BBF647`, `sub_33BBF4E4` (observed)
Bytes `0x18..0x98` of page 0 are RC4-encrypted with the fixed 4-byte key
`0x6B39DAC7` (little-endian). Remove this mask before reading header fields.

### Header fields (after unmasking)
| Offset | Size | Meaning |
|---|---|---|
| `0x72` | 8 | salt (also the "creation date" double in plain Jet) |
| `0x298` | 1 | flags: bit 0 must be set; `& 6` → CryptoAPI scheme; `& 8` → offset check bytes by `salt[0]` |
| `0x2E9` | 4 | password check bytes (`+ salt[0]` when `flags & 8`) |

### Key derivation — `sub_33BBF984` (observed)
```
CryptCreateHash(CALG_MD5)                  ; 0x8003
CryptHashData(password_buffer, 40 bytes)   ; 20 UTF-16LE code units, zero padded
CryptDeriveKey(CALG_RC4, flags & 4 ? 128-bit : default)   ; 0x6801
CryptSetKeyParam(KP_SALT_EX, salt)
```
With the Microsoft Enhanced CSP this makes the RC4 key
`MD5(password_buffer)[0..16] ‖ salt`.

### Password check — `sub_33BBF8C6` (observed)
Decrypt the 4 check bytes with `RC4(digest ‖ salt[0..8])`; the password is
correct when the result equals `salt[0..4]`. All-zero check bytes mean no
password is stored.

### Page decryption — code at `0x33BA6C5E` (observed)
```
CryptGetKeyParam(KP_SALT)          → s
s[0..4] ^= page_number (LE u32)
CryptSetKeyParam(KP_SALT_EX, s[0..4])
CryptDecrypt(page, 4096 bytes)
```
i.e. `page = RC4(digest ‖ (salt[0..4] XOR page_no), page)`.

Only pages **1–14** are encrypted; all later pages are plaintext (observed on
every file inspected; consistent with Jackcess' MSISAM handler). Page 0 is
covered by the header mask only. The system catalog (page 2) is inside the
encrypted range, so the password is required to read anything meaningful.

The password is supplied by the user exactly as in Money. Jet-family engines
compare passwords case-insensitively, so the upper-cased form is also tried.

## 3. Money schema

85 tables in Money 2005. Column names use Hungarian notation:
`h*` handle (id), `amt*` currency, `dt*` date, `sz*` text, `m*` memo,
`f*` flag, `grf*` bit set, `l*` long.

Conventions (observed):
* "None" is stored as `NULL` or `-1`; real handles are positive.
* "No date" is a far-future sentinel (`2958524.0`, beyond 9999-12-31).
* Currency columns are Jet CURRENCY (int64, 1/10 000 units).

### Core tables

| Table | Purpose | Key columns |
|---|---|---|
| `DHD` | file header row | `hcrncDef` default currency, `lcid` locale (1036 = French) |
| `ACCT` | accounts | `hacct`, `szFull`, `at` type, `amtOpen` opening balance, `hcrnc`, `fClosed`, `hacctRel` linked account |
| `TRN` | every transaction line | see below |
| `TRN_SPLIT` | split structure | `htrn` child → `htrnParent`, `iSplit` order |
| `TRN_XFER` | transfer pairs | `htrnFrom` ↔ `htrnLink` |
| `TRN_INV` | investment trade detail | `htrn`, `qty`, `dPrice`, `amtCmn` commission |
| `CAT` | categories (tree) | `hcat`, `hcatParent`, `nLevel`, `szFull` |
| `PAY` | payees | `hpay`, `szFull` |
| `CRNC` | currencies | `hcrnc`, `szIsoCode`, `rgbFormat` (symbol, see below) |
| `CRNC_EXCHG` | exchange rates | `hcrncFrom`, `hcrncTo`, `rate` (1 from = rate to), `dt` |
| `SEC` / `SP` | securities / price history | `hsec`; `dt`, `dPrice` |
| `BILL` | scheduled transactions | `lHtrn` template, `frq`, `cFrqInst`, `dt` next, `cInstMax` |
| `BGT` / `BGT_ITM` | budgets / items | `hcat`, `amtPerFrq`, `frq`, `amt1..amt12` |

### `ACCT.at` — account type
`0` bank, `1` credit card, `3` asset, `5` investment, `6` loan (observed in
sample); `2` cash and `4` liability (inferred from the order).

### Linked accounts (observed, confirmed against Money's account list)
* An investment account (`at = 5`) and its cash account ("… (Liquidités)",
  `at = 0`) point at each other through `hacctRel`. Money lists only the
  investment account, valued at **securities + cash**, and hides the cash
  account; its transactions still live in the cash account's register.
* `ACCT.grfFlags & 0x200` marks the "Placements et indices à suivre" watch
  list: an investment account with no value.
* A loan (`at = 6`) points at the asset it financed through `hacctRel`.

### `TRN.grftt` — transaction kind bits
| Bit | Meaning | Posting rule |
|---|---|---|
| `0x02` | transfer | posted; other side in `hacctLink`, pair in `TRN_XFER` |
| `0x04` | transfer, receiving side | posted |
| `0x10` | investment trade (`hsec`, `act`) | posted |
| `0x20` | split parent — holds the total | posted |
| `0x40` | split child | **not** posted (already in the parent) |
| `0x80` | loan payment | posted |
| `0x4000` | loan-payment pattern from the loan wizard (parent has no account) | **not** posted |
| `0x200000` | scheduled-bill template (`frq ≠ -1`) | **not** posted |

All observed. With these rules every `TRN` row in the sample is explained
(0 orphans), split parents equal the sum of their children, and transfers
net to zero for every account pair.

Account balance = `ACCT.amtOpen` + Σ posted `TRN.amt`.
No transaction uses the "Solde initial" (opening balance) payee, so
the opening balance is not double-counted (observed).

### Other `TRN` columns
`dt` date · `amt` signed amount · `hcat` category · `lHpay` payee ·
`mMemo` memo · `cs` status (0 uncleared, 1 cleared, 2 reconciled) ·
`szId` check number, stored as a one-character kind prefix plus the
right-aligned number (`"0        6389"`) · `act` investment action
(1 buy, 2 sell, 3 dividend observed; later codes inferred).

### Scheduled series (`BILL`)
| Column | Meaning | |
|---|---|---|
| `dt` | anchor: date of occurrence #0 | observed |
| `iinstNextUnpaid` | 0-based index of the next unpaid occurrence | inferred (all 0 in the sample) |
| `cInstMax` | total occurrences, `-1` = unlimited | observed |
| `dtMax` | last allowed date, `2200-12-31` = no end | observed |
| `lHtrn` | template transaction in `TRN` | observed |
| `hbillHead`, `iinst` | series head / instance number (equal to `hbill`, 0 in the sample) | observed |
| `cDaysAutoEnter` | record each occurrence automatically this many days before it is due; `-1` = by hand (sample: six `-1`, three `0`, one `3`) | confirmed (bill dialog: "À saisir automatiquement dans le Livre de comptes … jour(s) avant la date d'échéance", obres.dll) |

Occurrence *n* = `dt` advanced by *n* periods; for the sample's 36-payment
car loan, occurrence #35 from `dt` equals the stored `dtMax` exactly.
Next due date = occurrence `iinstNextUnpaid`; a series is finished once that
index reaches `cInstMax` or passes `dtMax`.

### Frequencies (`frq` + multiplier `cFrqInst`)
`3` monthly, `4` quarterly, `5` yearly — confirmed from data (monthly
groceries/phone, a loan paid every 3 months, yearly income tax and
insurance). `2` weekly is strongly suggested (grocery budgets of ~40 €/week);
`0`–`1` (once/daily) are inferred.

The bill wizard's choices, in order, are in the ANSI string table of
`rcmpbllwzrd.dll` (French build): *Une seule fois, Journalière,
Hebdomadaire, Toutes les 2 semaines, Bimensuelle, Toutes les 4 semaines,
Mensuelle, Bimestrielle, Trimestrielle, Tous les quatre mois, Semestrielle,
Annuelle, Bisannuelle*. The unit order matches the codes above; the
multiples ("every 2 weeks", "every 4 months", "every 2 years"…) fit
`cFrqInst`. "Bimensuelle" (twice a month) is not a multiple of a unit and
its encoding is unknown; MoneyRebuilt does not offer it.

### Loans (`ACCT` loan columns, observed and checked by amortization)
The loan wizard stores the terms on the loan account (`at = 6`; a loan
lent would be an asset with `fLent`). The amount borrowed is `amtOpen`
(negative) and the loan date `dtOpen`.

| Column | Meaning | Sample (car loan) |
|---|---|---|
| `rateUser`, `rateCalc` | annual rate, percent | 4.95 |
| `frq`, `cFrqInst` | payment frequency (same codes as bills) | 3, 1 (monthly) |
| `frqCpd`, `cFrqInstCpd` | compounding frequency | 3, 1 |
| `iPmtMax` | number of payments | 36 |
| `amtPI` | principal + interest per payment (negative when owed) | −359.38 |
| `amtPayment` | whole payment, fees included | −359.38 |
| `amtBalloon` | left for the last payment | 0 |
| `hcatInterest` | category of the interest | 162 |
| `fLent` | money lent rather than borrowed | false |

`amtPI` is the annuity payment: 12 000 × i / (1 − (1 + i)^−36) with
i = 4.95 % / 12 gives 359.38 exactly; the first payment (`BILL.dt`
2004-09-01, one period after `dtOpen`) is 49.50 interest + 309.88
principal, and payment #36 falls on the series' `dtMax` (2007-08-01).
The friend's loan (rate 0, quarterly, 5 × 152.40 = 762) fits too.

The payment series is a split template: line 0 transfers the **whole**
payment to the loan account (memo "Capital"), line 1 is **0.00** in
`hcatInterest` (memo "Intérêts"); the parent has `grftt` 0x20_0020. The
principal/interest split is made when a payment is recorded, from the
balance owed and the periodic rate (equivalent rate when compounding
differs: (1 + r/m)^(m/n) − 1). MoneyRebuilt does the same, and writes
these columns back only when the terms change.

### Investment actions (`TRN.act`)
`1` buy, `2` sell, `3` dividend are confirmed from data. The labels of the
other actions are not stored as plain strings in Money's resource DLLs
(searched as ANSI and UTF-16), so codes `4`–`9` remain inferred from the
order of Money's action list. They only matter when reading Money files:
MoneyRebuilt files store the action by name.

### Budgets (`BGT`, `BGT_ITM`, `BGT_BKT`)
| Table | Columns |
|---|---|
| `BGT` | `hbgt`, `szFull` (often empty), `fSimple` (Money's "essential" budget, bucket-based), `grfBgtStep` (wizard steps done), `dtSerial` |
| `BGT_ITM` | `hbgt`, `hcat`, `amtPerFrq` (signed: expenses negative), `frq`/`cFrqInst`, `hbgtbkt`, `bif` flags, optional `amt1..amt12` per-month overrides, `szFull` free label |
| `BGT_BKT` | `hbgt`, `szFull`, `bbt` group type: `0` income, `1` expense group, `4` debt, `5`/`6` income/expense transfers |

How Money's "Synthèse budgétaire" computes a month — **verified** on a real
file: Money showed 1 600,00 € income / 1 765,90 € spending budgeted and
383,10 € / 884,85 € actual for November 2026, and MoneyRebuilt's
implementation of the rules below reproduces those figures:
* A budget line covers its category and every subcategory without its own
  line ("[toutes]", "[toutes autres]").
* A category with budgeted subcategories but no line of its own acts as an
  implicit "[toutes autres]" line for its other subcategories.
* Planned = item amount converted to the month + **every occurrence of a
  scheduled bill** in the month, attributed by the same rules. Bills with
  no covering line are ignored. (Rent with a 0 € item is budgeted at the
  rent bill's amount.)
* "Reste" = income − spending, for both budgeted and actual columns; totals
  are over budget lines only.

Which budget Money opens is not stored in these tables (nor in `DHD`,
`PREF` or the module-2 keys of `CLI_DAT`). On the real file it was the
lowest-numbered advanced budget; MoneyRebuilt uses that as the default and
lets the user switch.

### Categories
Two level-0 roots, income (`REVENUS`, handle 130) and expense
(`DÉPENSES`, 131) in the French build; a category's kind is that of its root.

### `CRNC.rgbFormat`
Long binary: byte 0 version, byte 1 format flags, bytes 2–15 the display
symbol as UTF-16LE (NUL-terminated), then a dword decimal count
(`0153 ac20 … 02000000` → `€`, 2 decimals). Observed.

## 4. Indexes, page maps, and writing

### Table definition (TDEF) fields used for writing
`16` row count · `43` variable columns · `45` columns · `47` logical
indexes · `51` physical ("real") indexes · `55` usage map (row, page: the
table's data pages) · `59` free-space map (data pages with room) ·
`63 + 12·i + 4` statistics of real index *i*: **the number of distinct
keys** (e.g. 24 distinct parents in `CAT`), not the entry count. After the
columns and their names: per real index 52 bytes — 4 unknown, 10 × (column
number u16, flags u8: `0x01` ascending), usage map (row, page), root page,
4 unknown, flags (`0x80` always, `0x01` unique, `0x02` ignore nulls,
`0x08` required), 5 unknown; then per logical index 28 bytes (number at 4,
real index at 8, kind at 23: 1 primary key, 2 foreign key), then the
logical index names. Money's sample has 381 real indexes.

### Index pages (observed; checked against Jet 4.0)
Type `0x04` leaf / `0x03` node; bytes 2–3 free space; 4–7 owning TDEF;
12–15 previous and 16–19 next page of the same level; 20–23 (nodes) the
"tail" — the rightmost child, which has no entry; 24–25 length of a prefix
shared by **whole entries** (pointers included; only the first entry stores
it); 27–479 a bitmask, bit *i* set where an entry ends at 480 + *i*.
Leaf entry = key · data page (3 bytes, big-endian) · row; node entry = the
largest entry of the child's subtree · child page (4 bytes, big-endian).

### Keys
Each column part starts with `0x7F` (value) or `0x00` (NULL); descending
columns use `0x80`/`0xFF` and invert the bytes. Integers and currency:
big-endian, sign bit flipped. Dates and doubles: big-endian, sign bit
flipped (all bits when negative). Booleans: `0x00` true, `0xFF` false.
GUIDs: display order, in 8-byte chunks each followed by `0x09` (more) or
the chunk length. Text uses Jet 4's "General" sort order (`0x0409`, the
collation of every Money text column):
`0x7F` · inline codes (case-folded; ligatures expand: œ → `64 51`) · `0x01`
· one accent byte per position (`0x02` none, `0x0E` acute, `0x12`
circumflex…; combining marks add to the previous byte; trailing `0x02`
dropped) · if ignorable characters (hyphen, control characters…) occur:
`01 01 01`, then per character `0x8000 | 7+4·position` (big-endian), `0x06`,
its code · `0x00`. Trailing spaces are not indexed. The per-character table
(`crates/mny-jet/src/general_legacy.bin`) was extracted from Jet 4.0 itself:
it indexed every BMP character, alone and followed by "é"
(`tools/jet-chars.ps1`); 3,032 test strings and every index of Money's sample
are reproduced byte for byte. Characters with Jet's "complex" codes
(Japanese kana and a few others) are refused rather than guessed.

### Usage maps
A usage map is a row: type `0x00` inline (start page, then a bitmap) or
`0x01` reference (4-byte numbers of `0x05` bitmap pages, each covering
32,736 pages). Page 1, row 0 is the global map of **free** pages (set bits
are dead pages, e.g. definitions of dropped tables).

### Writing
`mny_jet::Builder::rewrite_table` replaces a table the way Jet would leave
it: old data and index pages are cleared and returned to the global free
map, new pages are taken from it first (then appended), rows are encoded in
the reader's exact layout, every index is rebuilt as a B-tree (leaves packed,
prefix compression), the usage maps, free-space map, row count, index roots
and statistics are updated, and pages 1–14 are re-encrypted. Unique indexes
are enforced (keys with a NULL never conflict). `Database::verify` checks a
file: every index recomputed from the rows, links, page ownership, free map.

Checked with the real engine: a database created by Jet 4.0, rewritten by
`mny_jet` (`tools/jet-oracle.ps1`, `examples/jet_rewrite.rs`), is then queried
through every index by Jet, written into by Jet (inserts, updates,
deletes), still enforces its unique index, compacts, and verifies clean.

### Writing a Money file (`mny_model::money::save`)
* Money hands out ids from counters in `DHD.rgbNhdata` (pairs of
  object type, next id; 722 bytes in the sample, a 2-byte tail kept):
  `-4000` accounts, `-4005` categories, `-4021` payees, `-4028` securities,
  `-4031` prices, `-4036` transactions (split lines included), `-4044`
  budgets, `-4045` budget items, `-4067` bills (type numbers follow table
  names alphabetically, later additions at the end). New entities get ids
  past these counters (a deleted handle is never reused), and the counters
  advance.
* `XACCT` / `XPAY`: one row per account / payee. **`XACCT.amtBalance` is
  the balance Money's account list shows: the total of the account's
  transactions (opening balance excluded), stored XORed with a 64-bit mask**
  (`0x95E304577941C31A` in the sample; not a constant of Money's code, so it
  is learnt from each file: every cache decoded with it must equal its
  account's total). Investment accounts have none. When it disagrees, Money
  warns "Votre liste des comptes présente un solde incorrect…" and repairs
  it on the next start. MoneyRebuilt keeps it up to date and checks it after
  every save. `XPAY.amtBal` is always 0 in Money 2005. A sweep of every
  table found no other masked figure.
* Transfers: the entered leg has `grftt` `0x02`, the created leg `0x06`;
  `TRN_XFER` holds (htrnFrom = created leg, htrnLink = entered leg, or the
  split line for a split's transfer line). Split parents `0x20` without a
  category; lines `0x40` with the parent's account, date, status, number and
  payee; `TRN_SPLIT` (line, parent, order). `amtUser` mirrors `amt`.
  `szId` = kind character + number right-aligned on 12.
* Rows of modelled entities are rebuilt from the original row (unknown
  columns kept); new rows start from each column's most common value among
  the 300 most recent rows of the same kind. Untouched entities keep their
  exact bytes; untouched tables are not rewritten. "No end" dates may be
  2200-12-31 or 9999-12-31 and are kept as found.
* The result is read back: structure verified, then the data reloaded and
  compared with what was meant to be saved.

## 5. MoneyRebuilt's own format (`.mrb`)
A MoneyRebuilt file is the
domain model as JSON — `{"format":"moneyrebuilt","version":1,"saved":…,"book":{…}}` —
or, when protected, `MRBENC01` + 16-byte salt + 12-byte nonce + that JSON
encrypted with AES-256-GCM under an Argon2id key. Saves are atomic
(temporary file, then rename) and each opening keeps a dated copy in
`<name> backups/` (the last 10). When the password is set, changed or
removed, the backups the old key opens are rewritten with the new one;
backups sealed with an even older password are left as they are.

The model keeps none of Money's raw bits (ADR-0001): a transaction is an
investment when it has a `trade`, a Transfer leg has `mirror` (`true` for
the Mirror leg, Money's `grftt & 0x04`), an account has `watch_list`
(`grfFlags & 0x200`), and Scheduled transactions have no `status` (`BILL.st`
is kept from the Money row). Files written before this change carry `flags`
on accounts and transactions and `status` on Scheduled transactions; when
such a file opens, `mirror` and `watch_list` are derived once from `flags`,
and both old fields are dropped.

The two Legs of a Transfer point at each other through `other_leg`. For a
split's transfer line, the line's `other_leg` is its Mirror leg, and that
Leg's `split_parent` is the split. Files written before these links were
named carry one `peer` field instead, on transactions and split lines; when
such a file opens, a transaction's `peer` becomes `split_parent` when a line
of that transaction links back to it, and `other_leg` otherwise.

## 6. Not yet covered
* Older (pre-CryptoAPI, `flags & 6 == 0`) MSISAM encryption used by early
  Money versions.
* Money backup files (`.mbf`) are compressed; restore them in Money first.
* Freeing the LVAL pages of rewritten rows (they are left unreferenced).
* Money's "twice a month" frequency encoding; investment action codes 4–9.
