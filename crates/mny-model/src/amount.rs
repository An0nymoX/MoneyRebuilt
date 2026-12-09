//! Exact fixed-point money amounts.

use std::fmt;
use std::iter::Sum;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// A currency amount in ten-thousandths of a unit (Jet's CURRENCY type),
/// so arithmetic is exact.
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Amount(pub i64);

impl Amount {
    pub const ZERO: Amount = Amount(0);
    pub const SCALE: i64 = 10_000;

    pub fn from_units(units: i64) -> Self {
        Amount(units * Self::SCALE)
    }

    /// The amount for `quantity` shares at `price` each, rounded to the
    /// nearest ten-thousandth (half away from zero). The one rounding rule
    /// for every share value, in the model, the screens and the charts.
    pub fn of_shares(quantity: f64, price: f64) -> Self {
        Amount((quantity * price * Self::SCALE as f64).round() as i64)
    }

    /// Parses a user-typed amount such as `-1 234,56`, `1,234.56` or `12`.
    pub fn parse(s: &str) -> Option<Amount> {
        let mut t: String = s.chars().filter(|c| !c.is_whitespace() && *c != '\u{a0}' && *c != '\u{202f}').collect();
        t.retain(|c| c != '€' && c != '$' && c != '£');
        if t.is_empty() {
            return None;
        }
        // The last of ',' / '.' is the decimal separator if followed by 1–4 digits.
        let dec_pos = t.rfind([',', '.']).filter(|&p| {
            let tail = &t[p + 1..];
            !tail.is_empty() && tail.len() <= 4 && tail.chars().all(|c| c.is_ascii_digit())
        });
        let (int_part, frac_part) = match dec_pos {
            Some(p) => (t[..p].to_string(), t[p + 1..].to_string()),
            None => (t.clone(), String::new()),
        };
        let int_part: String = int_part.chars().filter(|c| *c != ',' && *c != '.' && *c != '\'').collect();
        let neg = int_part.starts_with('-') || int_part.starts_with('(');
        let digits: String = int_part.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() && frac_part.is_empty() {
            return None;
        }
        let i: i64 = if digits.is_empty() { 0 } else { digits.parse().ok()? };
        let frac = format!("{frac_part:0<4}");
        let f: i64 = frac[..4].parse().ok()?;
        let v = i.checked_mul(Self::SCALE)?.checked_add(f)?;
        Some(Amount(if neg { -v } else { v }))
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    pub fn is_negative(self) -> bool {
        self.0 < 0
    }

    pub fn abs(self) -> Amount {
        Amount(self.0.abs())
    }

    pub fn to_f64(self) -> f64 {
        self.0 as f64 / Self::SCALE as f64
    }

    /// Rounds to cents (half away from zero) and returns hundredths.
    pub fn cents(self) -> i64 {
        let q = self.0 / 100;
        let r = self.0 % 100;
        if r >= 50 {
            q + 1
        } else if r <= -50 {
            q - 1
        } else {
            q
        }
    }

    /// Formats with 2 decimals using the given separators, e.g. `1 234,56`.
    pub fn format(self, decimal: char, group: Option<char>) -> String {
        let c = self.cents();
        let neg = c < 0;
        let c = c.unsigned_abs();
        let int = (c / 100).to_string();
        let mut grouped = String::with_capacity(int.len() + int.len() / 3 + 4);
        for (i, ch) in int.chars().enumerate() {
            if i > 0 && (int.len() - i) % 3 == 0 {
                if let Some(g) = group {
                    grouped.push(g);
                }
            }
            grouped.push(ch);
        }
        format!("{}{grouped}{decimal}{:02}", if neg { "-" } else { "" }, c % 100)
    }
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format('.', None))
    }
}

impl Add for Amount {
    type Output = Amount;
    fn add(self, o: Amount) -> Amount {
        Amount(self.0 + o.0)
    }
}
impl Sub for Amount {
    type Output = Amount;
    fn sub(self, o: Amount) -> Amount {
        Amount(self.0 - o.0)
    }
}
impl Neg for Amount {
    type Output = Amount;
    fn neg(self) -> Amount {
        Amount(-self.0)
    }
}
impl AddAssign for Amount {
    fn add_assign(&mut self, o: Amount) {
        self.0 += o.0;
    }
}
impl SubAssign for Amount {
    fn sub_assign(&mut self, o: Amount) {
        self.0 -= o.0;
    }
}
impl Sum for Amount {
    fn sum<I: Iterator<Item = Amount>>(it: I) -> Amount {
        Amount(it.map(|a| a.0).sum())
    }
}
impl<'a> Sum<&'a Amount> for Amount {
    fn sum<I: Iterator<Item = &'a Amount>>(it: I) -> Amount {
        Amount(it.map(|a| a.0).sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting() {
        assert_eq!(Amount(14_280_700).format(',', Some(' ')), "1 428,07");
        assert_eq!(Amount(-602_200).format(',', Some(' ')), "-60,22");
        assert_eq!(Amount(123_456_789_000).format('.', Some(',')), "12,345,678.90");
        assert_eq!(Amount(5_000).to_string(), "0.50");
        assert_eq!(Amount(-50).to_string(), "-0.01");
    }

    #[test]
    fn parsing() {
        assert_eq!(Amount::parse("-1 234,56"), Some(Amount(-12_345_600)));
        assert_eq!(Amount::parse("1,234.5"), Some(Amount(12_345_000)));
        assert_eq!(Amount::parse("12"), Some(Amount(120_000)));
        assert_eq!(Amount::parse("1.234"), Some(Amount(12_340)));
        assert_eq!(Amount::parse("€ 3,00"), Some(Amount(30_000)));
        assert_eq!(Amount::parse("abc"), None);
    }
}
