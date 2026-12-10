# Native files drop the values only Money understands

The model no longer carries Money's raw `grftt` and account flag bits, nor `BILL.st`, whose meaning is unknown. It keeps only the facts it uses: whether a transaction is an investment, whether an account is a watch list, and which **Leg** of a **Transfer** was entered. When a Money file is edited directly, its original rows still hold every other bit, so nothing is lost there. A native file stops storing them, so converting a Money file to a native file is one-way: it can never be written back to Money with those bits intact.

## Considered Options

- **Keep the raw bits in the model "for features not modelled yet".** This is what we did before. The model's edit code then had to set storage bits by hand, the save code re-derived half of them anyway, and the native file carried data that nothing could read.

## Consequences

- Native files written before this change still open: their `flags` field is read once, on load, to derive the typed facts.
- An "export to Money" feature, if it ever comes, would have to rebuild these bits from the typed facts, or from a template row.
