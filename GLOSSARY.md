# MoneyRebuilt

Personal finance as Microsoft Money 2005 models it: accounts, transactions, budgets and investments, read from and written to Money's own files.

## Transfers

**Transfer**:
One movement of money between two accounts, made of two **Legs**.

**Leg**:
The side of a **Transfer** in one account. Every **Transfer** has one **Entered leg** and one **Mirror leg**.
_Avoid_: Peer, linked transaction

**Entered leg**:
The **Leg** the user typed.

**Mirror leg**:
The **Leg** created in the other account to match the **Entered leg**.
_Avoid_: Transfer-to side, created leg

## Scheduled transactions

**Scheduled transaction**:
A plan for a transaction that repeats on a frequency, until an end date, a number of **Occurrences**, or forever.
_Avoid_: Bill, series, recurring transaction

**Occurrence**:
One due date of a **Scheduled transaction**, which is recorded, skipped or still to come.
_Avoid_: Instance, installment

**Template**:
The transaction a **Scheduled transaction** records at each **Occurrence**.

## Reconciling

**Cleared**:
The status of a transaction the user has seen on a statement but not yet **Reconciled**.

**Reconciled**:
The status of a transaction confirmed against a statement by a **Reconciliation**. It is final: only an explicit **Unreconcile** changes it.

**Reconciliation**:
Matching an account against one statement: its date, its ending balance, and the transactions ticked as on it. Finishing it marks those transactions **Reconciled**.

**Unreconcile**:
The deliberate act of taking a **Reconciled** transaction back to **Cleared**.

## Investments

**Position**:
What an investment account holds of one security on a given date: its quantity, its **Lots** and its value.
_Avoid_: Holding

**Lot**:
Shares bought together on one date at one cost. Sales take the oldest **Lots** first.

**Cost**:
What the **Lots** still held were bought for, first in, first out.
_Avoid_: Cost basis, net cost

**Net worth**:
The sum of every account's value on a date, in the default currency: an investment account counts its **Positions** and its cash, a watch list counts nothing, and liabilities count against it.

## Periods

**Period**:
A range of dates, both ends included.
_Avoid_: Date range

**This year**:
The **Period** from January 1 to December 31 of the current year.

**Year to date**:
The **Period** from January 1 of the current year to today.

**Last 12 months**:
The **Period** of the twelve whole months ending with the current month.

## Categories

**Category path**:
A category named with all its ancestors, as in "Food : Groceries".

**Uncategorised**:
A transaction or split line with neither a category nor a **Transfer**. It counts as income when positive and as an expense when negative.
