//! Locale-aware formatting of amounts and dates, driven by the file's LCID.

use chrono::{Datelike, NaiveDate};
use mny_model::Amount;

#[derive(Debug, Clone)]
pub struct Fmt {
    decimal: char,
    group: char,
    symbol_before: bool,
    order: DateOrder,
    months: [&'static str; 12],
}

#[derive(Debug, Clone, Copy)]
enum DateOrder {
    Dmy,
    Mdy,
    Ymd,
}

const MONTHS_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MONTHS_FR: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
const MONTHS_DE: [&str; 12] = ["Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez"];

impl Default for Fmt {
    fn default() -> Self {
        Self::from_lcid(None)
    }
}

impl Fmt {
    pub fn from_lcid(lcid: Option<i32>) -> Self {
        let lcid = lcid.unwrap_or(0x0409);
        let nbsp = '\u{a0}';
        match lcid & 0x3FF {
            0x0C => Fmt { decimal: ',', group: nbsp, symbol_before: false, order: DateOrder::Dmy, months: MONTHS_FR },
            0x07 => Fmt { decimal: ',', group: '.', symbol_before: false, order: DateOrder::Dmy, months: MONTHS_DE },
            0x10 | 0x0A | 0x16 | 0x13 => Fmt { decimal: ',', group: '.', symbol_before: false, order: DateOrder::Dmy, months: MONTHS_EN },
            0x11 | 0x04 | 0x12 => Fmt { decimal: '.', group: ',', symbol_before: true, order: DateOrder::Ymd, months: MONTHS_EN },
            _ => Fmt {
                decimal: '.',
                group: ',',
                symbol_before: true,
                order: if lcid == 0x0409 { DateOrder::Mdy } else { DateOrder::Dmy },
                months: MONTHS_EN,
            },
        }
    }

    pub fn amount(&self, a: Amount) -> String {
        a.format(self.decimal, Some(self.group))
    }

    pub fn money(&self, a: Amount, symbol: &str) -> String {
        let n = self.amount(a.abs());
        let sign = if a.cents() < 0 { "-" } else { "" };
        if symbol.is_empty() {
            format!("{sign}{n}")
        } else if self.symbol_before {
            format!("{sign}{symbol}{n}")
        } else {
            format!("{sign}{n}\u{a0}{symbol}")
        }
    }

    /// Compact form for chart axes: 12,3 k / 1,2 M.
    pub fn compact(&self, v: f64) -> String {
        let a = v.abs();
        let (x, suf) = if a >= 1e6 {
            (v / 1e6, "M")
        } else if a >= 1e3 {
            (v / 1e3, "k")
        } else {
            (v, "")
        };
        let s = if suf.is_empty() || x.abs() >= 100.0 { format!("{x:.0}") } else { format!("{x:.1}") };
        let s = s.replace('.', &self.decimal.to_string());
        if suf.is_empty() { s } else { format!("{s}\u{a0}{suf}") }
    }

    /// Percentage with locale decimal separator, e.g. `38,9 %`.
    pub fn percent(&self, v: f64, decimals: usize) -> String {
        format!("{v:.decimals$}\u{a0}%").replace('.', &self.decimal.to_string())
    }

    pub fn date(&self, d: NaiveDate) -> String {
        match self.order {
            DateOrder::Dmy => format!("{:02}/{:02}/{}", d.day(), d.month(), d.year()),
            DateOrder::Mdy => format!("{:02}/{:02}/{}", d.month(), d.day(), d.year()),
            DateOrder::Ymd => format!("{}-{:02}-{:02}", d.year(), d.month(), d.day()),
        }
    }

    /// Parses a typed date in the locale's order. Accepts `d/m/yyyy`,
    /// `d/m/yy`, `d/m` (year of `base`), `d` (month of `base`), with `/`, `.`,
    /// `-` or spaces as separators, and ISO `yyyy-mm-dd`.
    pub fn parse_date(&self, s: &str, base: NaiveDate) -> Option<NaiveDate> {
        let parts: Vec<&str> = s.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).collect();
        let nums: Vec<u32> = parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
        let year = |y: u32, len: usize| -> i32 {
            if len <= 2 {
                // Two-digit years: 00–49 → 2000s, 50–99 → 1900s.
                if y < 50 { 2000 + y as i32 } else { 1900 + y as i32 }
            } else {
                y as i32
            }
        };
        let (d, m, y) = match (nums.as_slice(), self.order) {
            ([y, m, d], _) if parts[0].len() == 4 => (*d, *m, *y as i32),
            ([a, b, c], DateOrder::Dmy) => (*a, *b, year(*c, parts[2].len())),
            ([a, b, c], DateOrder::Mdy) => (*b, *a, year(*c, parts[2].len())),
            ([a, b, c], DateOrder::Ymd) => (*c, *b, year(*a, parts[0].len())),
            ([a, b], DateOrder::Mdy) => (*b, *a, base.year()),
            ([a, b], DateOrder::Ymd) => (*b, *a, base.year()),
            ([a, b], DateOrder::Dmy) => (*a, *b, base.year()),
            ([d], _) => (*d, base.month(), base.year()),
            _ => return None,
        };
        NaiveDate::from_ymd_opt(y, m, d)
    }

    /// Placeholder showing the expected date order.
    pub fn date_hint(&self) -> &'static str {
        match self.order {
            DateOrder::Dmy => "dd/mm/yyyy",
            DateOrder::Mdy => "mm/dd/yyyy",
            DateOrder::Ymd => "yyyy-mm-dd",
        }
    }

    pub fn decimal(&self) -> char {
        self.decimal
    }

    /// Whether dates are written day before month.
    pub fn day_first(&self) -> bool {
        !matches!(self.order, DateOrder::Mdy)
    }

    /// Plain amount for an input field (no grouping), e.g. `1234,56`.
    pub fn amount_input(&self, a: Amount) -> String {
        a.format(self.decimal, None)
    }

    pub fn month(&self, m: u32) -> &'static str {
        self.months[(m.clamp(1, 12) - 1) as usize]
    }

    pub fn month_year(&self, y: i32, m: u32) -> String {
        format!("{} {y}", self.month(m))
    }
}
