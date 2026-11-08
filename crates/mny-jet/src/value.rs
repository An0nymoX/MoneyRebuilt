//! Column values and their on-disk decoding.

use std::fmt;

/// Jet column data types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColumnType {
    Bool,
    Byte,
    Int,
    Long,
    Money,
    Float,
    Double,
    DateTime,
    Binary,
    Text,
    Ole,
    Memo,
    Guid,
    Numeric,
    Unknown(u8),
}

impl ColumnType {
    pub(crate) fn from_code(c: u8) -> Self {
        match c {
            0x01 => Self::Bool,
            0x02 => Self::Byte,
            0x03 => Self::Int,
            0x04 => Self::Long,
            0x05 => Self::Money,
            0x06 => Self::Float,
            0x07 => Self::Double,
            0x08 => Self::DateTime,
            0x09 => Self::Binary,
            0x0A => Self::Text,
            0x0B => Self::Ole,
            0x0C => Self::Memo,
            0x0F => Self::Guid,
            0x10 => Self::Numeric,
            other => Self::Unknown(other),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Bool => "BOOL",
            Self::Byte => "BYTE",
            Self::Int => "INT",
            Self::Long => "LONG",
            Self::Money => "MONEY",
            Self::Float => "FLOAT",
            Self::Double => "DOUBLE",
            Self::DateTime => "DATETIME",
            Self::Binary => "BINARY",
            Self::Text => "TEXT",
            Self::Ole => "OLE",
            Self::Memo => "MEMO",
            Self::Guid => "GUID",
            Self::Numeric => "NUMERIC",
            Self::Unknown(_) => "UNKNOWN",
        }
    }

    /// Long-value types store their payload out of line (LVAL pages).
    pub(crate) fn is_long_value(self) -> bool {
        matches!(self, Self::Ole | Self::Memo)
    }
}

/// A decoded column value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Byte(u8),
    Int(i16),
    Long(i32),
    /// Currency: fixed-point, ten-thousandths of a unit.
    Money(i64),
    Float(f32),
    Double(f64),
    /// OLE automation date: days since 1899-12-30 (fraction = time of day).
    DateTime(f64),
    Binary(Vec<u8>),
    Text(String),
    Guid([u8; 16]),
    /// Unscaled 128-bit magnitude with sign, and decimal scale.
    Numeric {
        mantissa: i128,
        scale: u8,
    },
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// Integer view of any integral value (Byte/Int/Long).
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Value::Byte(v) => Some(v as i64),
            Value::Int(v) => Some(v as i64),
            Value::Long(v) => Some(v as i64),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        self.as_i64().map(|v| v as i32)
    }

    pub fn as_bool(&self) -> bool {
        match *self {
            Value::Bool(b) => b,
            Value::Byte(v) => v != 0,
            Value::Int(v) => v != 0,
            Value::Long(v) => v != 0,
            _ => false,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Value::Float(v) => Some(v as f64),
            Value::Double(v) => Some(v),
            Value::Money(v) => Some(v as f64 / 10_000.0),
            Value::DateTime(v) => Some(v),
            ref other => other.as_i64().map(|v| v as f64),
        }
    }

    /// Currency value in ten-thousandths.
    pub fn as_money(&self) -> Option<i64> {
        match *self {
            Value::Money(v) => Some(v),
            _ => None,
        }
    }

    /// OLE date serial, if this is a date column.
    pub fn as_date_serial(&self) -> Option<f64> {
        match *self {
            Value::DateTime(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Binary(b) => Some(b),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str(""),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Byte(v) => write!(f, "{v}"),
            Value::Int(v) => write!(f, "{v}"),
            Value::Long(v) => write!(f, "{v}"),
            Value::Money(v) => {
                let sign = if *v < 0 { "-" } else { "" };
                let a = v.unsigned_abs();
                write!(f, "{sign}{}.{:04}", a / 10_000, a % 10_000)
            }
            Value::Float(v) => write!(f, "{v}"),
            Value::Double(v) => write!(f, "{v}"),
            Value::DateTime(v) => match ole_date_to_ymd_hms(*v) {
                Some((y, m, d, hh, mm, ss)) => {
                    write!(f, "{y:04}-{m:02}-{d:02}")?;
                    if (hh, mm, ss) != (0, 0, 0) {
                        write!(f, " {hh:02}:{mm:02}:{ss:02}")?;
                    }
                    Ok(())
                }
                None => f.write_str("(no date)"),
            },
            Value::Binary(b) => {
                for x in b.iter().take(32) {
                    write!(f, "{x:02x}")?;
                }
                if b.len() > 32 {
                    write!(f, "…({} bytes)", b.len())?;
                }
                Ok(())
            }
            Value::Text(s) => f.write_str(s),
            Value::Guid(g) => {
                // Microsoft GUID layout: first three groups little-endian.
                write!(
                    f,
                    "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-",
                    u32::from_le_bytes([g[0], g[1], g[2], g[3]]),
                    u16::from_le_bytes([g[4], g[5]]),
                    u16::from_le_bytes([g[6], g[7]]),
                    g[8],
                    g[9]
                )?;
                for x in &g[10..] {
                    write!(f, "{x:02X}")?;
                }
                f.write_str("}")
            }
            Value::Numeric { mantissa, scale } => {
                let s = mantissa.unsigned_abs().to_string();
                let sign = if *mantissa < 0 { "-" } else { "" };
                let sc = *scale as usize;
                if sc == 0 {
                    write!(f, "{sign}{s}")
                } else {
                    let s = format!("{s:0>width$}", width = sc + 1);
                    let (i, d) = s.split_at(s.len() - sc);
                    write!(f, "{sign}{i}.{d}")
                }
            }
        }
    }
}

/// Converts an OLE automation date to (y, m, d, h, min, s).
/// Returns `None` outside years 100..=9999 (Money stores "no date" as a
/// far-future sentinel such as 2958524.0).
pub fn ole_date_to_ymd_hms(serial: f64) -> Option<(i32, u32, u32, u32, u32, u32)> {
    if !serial.is_finite() || !(-657_434.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let days = serial.trunc() as i64;
    let frac = (serial - serial.trunc()).abs();
    let mut secs = (frac * 86_400.0).round() as i64;
    if secs >= 86_400 {
        secs = 86_399;
    }
    // OLE day 0 is 1899-12-30; the Unix epoch is OLE day 25569.
    let (y, m, d) = civil_from_unix_days(days - 25_569);
    Some((y, m, d, (secs / 3600) as u32, ((secs / 60) % 60) as u32, (secs % 60) as u32))
}

/// Days since 1970-01-01 → civil date (proleptic Gregorian).
pub fn civil_from_unix_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

/// Decodes Jet 4 text: UTF-16LE, optionally "compressed" (0xFF 0xFE prefix,
/// alternating runs of 1-byte Latin-1 and 2-byte UTF-16 separated by 0x00).
pub(crate) fn decode_text(b: &[u8]) -> String {
    if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE {
        let mut out = String::with_capacity(b.len());
        let mut compressed = true;
        let mut i = 2;
        while i < b.len() {
            if b[i] == 0 {
                compressed = !compressed;
                i += 1;
                continue;
            }
            if compressed {
                out.push(b[i] as char);
                i += 1;
            } else {
                if i + 1 >= b.len() {
                    break;
                }
                let u = u16::from_le_bytes([b[i], b[i + 1]]);
                out.push(char::from_u32(u as u32).unwrap_or('\u{FFFD}'));
                i += 2;
            }
        }
        out
    } else {
        let units = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
        char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect()
    }
}

/// Decodes a fixed-size column payload.
pub(crate) fn decode_fixed(ty: ColumnType, scale: u8, b: &[u8]) -> Value {
    fn arr<const N: usize>(b: &[u8]) -> Option<[u8; N]> {
        b.get(..N).and_then(|s| s.try_into().ok())
    }
    let v = match ty {
        ColumnType::Byte => b.first().map(|&x| Value::Byte(x)),
        ColumnType::Int => arr::<2>(b).map(|a| Value::Int(i16::from_le_bytes(a))),
        ColumnType::Long => arr::<4>(b).map(|a| Value::Long(i32::from_le_bytes(a))),
        ColumnType::Money => arr::<8>(b).map(|a| Value::Money(i64::from_le_bytes(a))),
        ColumnType::Float => arr::<4>(b).map(|a| Value::Float(f32::from_le_bytes(a))),
        ColumnType::Double => arr::<8>(b).map(|a| Value::Double(f64::from_le_bytes(a))),
        ColumnType::DateTime => arr::<8>(b).map(|a| Value::DateTime(f64::from_le_bytes(a))),
        ColumnType::Guid => arr::<16>(b).map(Value::Guid),
        ColumnType::Numeric => arr::<17>(b).map(|a| {
            // byte 0: sign (0x80 = negative); then four little-endian u32
            // words, most-significant word first.
            let mut mag: u128 = 0;
            for w in 0..4 {
                let o = 1 + w * 4;
                let word = u32::from_le_bytes([a[o], a[o + 1], a[o + 2], a[o + 3]]) as u128;
                mag = (mag << 32) | word;
            }
            let m = mag.min(i128::MAX as u128) as i128;
            Value::Numeric { mantissa: if a[0] & 0x80 != 0 { -m } else { m }, scale }
        }),
        ColumnType::Text => Some(Value::Text(decode_text(b))),
        ColumnType::Binary | ColumnType::Unknown(_) => Some(Value::Binary(b.to_vec())),
        ColumnType::Bool | ColumnType::Ole | ColumnType::Memo => None,
    };
    v.unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ole_dates() {
        assert_eq!(ole_date_to_ymd_hms(0.0), Some((1899, 12, 30, 0, 0, 0)));
        assert_eq!(ole_date_to_ymd_hms(37_828.0), Some((2003, 7, 26, 0, 0, 0)));
        assert_eq!(ole_date_to_ymd_hms(2.5), Some((1900, 1, 1, 12, 0, 0)));
        assert_eq!(ole_date_to_ymd_hms(2_958_524.0), None);
    }

    #[test]
    fn text_plain_and_compressed() {
        let plain: Vec<u8> = "Intérêts".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode_text(&plain), "Intérêts");
        assert_eq!(decode_text(&[0xFF, 0xFE, b'a', 0xE9]), "aé");
    }

    #[test]
    fn money_display() {
        assert_eq!(Value::Money(-602_200).to_string(), "-60.2200");
    }
}
