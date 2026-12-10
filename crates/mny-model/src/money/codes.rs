//! Money's numeric codes for the model's enums, one two-way table each.
//!
//! Each table is declared once; decoding (reading a Money file) and encoding
//! (saving into one) are both generated from it, so the two directions can't
//! disagree. A code the table doesn't know is kept in the enum's `Other(n)`
//! variant and saved back unchanged.

/// Declares one enum's code table as a module with `KNOWN`, `decode` and
/// `encode`. `encode` is an exhaustive match, so a new variant must be given
/// a code here before the crate compiles.
macro_rules! code_table {
    // Unknown codes are kept in `$ty::$other(n)`.
    ($(#[$doc:meta])* $module:ident: $ty:ident { $($variant:ident = $code:literal),+ $(,)? } unknown => $other:ident(n)) => {
        code_table!(@module $(#[$doc])* $module: $ty { $($variant = $code),+ }
            decode unknown n => $ty::$other(n);
            encode unknown { $ty::$other(n) => n, });
    };
    // Unknown codes read as `$ty::$fallback`.
    ($(#[$doc:meta])* $module:ident: $ty:ident { $($variant:ident = $code:literal),+ $(,)? } unknown => $fallback:ident) => {
        code_table!(@module $(#[$doc])* $module: $ty { $($variant = $code),+ }
            decode unknown _ => $ty::$fallback;
            encode unknown {});
    };
    // The module both forms expand to.
    (@module $(#[$doc:meta])* $module:ident: $ty:ident { $($variant:ident = $code:literal),+ }
        decode unknown $unknown:pat => $decoded:expr;
        encode unknown { $($encode_unknown:tt)* }) => {
        $(#[$doc])*
        pub mod $module {
            use crate::$ty;

            /// Every code Money uses that has its own variant.
            pub const KNOWN: &[(i32, $ty)] = &[$(($code, $ty::$variant)),+];

            pub fn decode(code: i32) -> $ty {
                match code {
                    $($code => $ty::$variant,)+
                    $unknown => $decoded,
                }
            }

            pub fn encode(value: $ty) -> i32 {
                match value {
                    $($ty::$variant => $code,)+
                    $($encode_unknown)*
                }
            }
        }
    };
}

code_table! {
    /// Account kind (`ACCT.at`).
    account_kind: AccountKind {
        Bank = 0,
        CreditCard = 1,
        Cash = 2,
        Asset = 3,
        Liability = 4,
        Investment = 5,
        Loan = 6,
    } unknown => Other(n)
}

code_table! {
    /// Investment action (`TRN.act`). Codes 1–3 are confirmed from data; the
    /// others follow the order of Money's action list and are inferred.
    invest_action: InvestAction {
        Buy = 1,
        Sell = 2,
        Dividend = 3,
        Interest = 4,
        ReturnOfCapital = 5,
        ReinvestDividend = 6,
        ReinvestInterest = 7,
        RemoveShares = 8,
        AddShares = 9,
    } unknown => Other(n)
}

code_table! {
    /// Transaction status (`TRN.cs`). Money only uses 0–2; anything else
    /// reads as uncleared.
    status: Status {
        Uncleared = 0,
        Cleared = 1,
        Reconciled = 2,
    } unknown => Uncleared
}
