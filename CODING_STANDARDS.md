# Coding standards

Rules a reviewer applies to a diff. Formatting and lints are enforced by
`.githooks/pre-commit` (`cargo fmt --check`, `cargo clippy -D warnings`), so
they are not repeated here. Decisions made in past sessions live in
`.trail/learnings/`; a diff that undoes one must say why.

## Domain words

Names, comments and user-facing strings use the terms in `GLOSSARY.md`. Flag a
term from an _Avoid_ line when it carries the glossary's meaning, for example
"series" for a Scheduled transaction, "peer" for a Leg, "holding" for a
Position, "date range" for a Period. Leave it when it names something else:
a chart series, a loan's amortisation installment, Money's own `BILL` table,
or a serde alias that keeps old native files readable.

## One home per rule

Each domain rule and helper lives in one module, named with the glossary's
words. Flag a second copy of a rule or helper (a private re-implementation, or
a function that only forwards to the real one) and point at the existing home.

## Tests prove the behaviour they claim

A test added for a bug fix or a refactor must fail when the change is undone.
When the diff's own test was green before the change (a pure move, or a fix
masked by some other mechanism), look for a test that goes red on a mutation
that reintroduces the old behaviour, and flag its absence.
