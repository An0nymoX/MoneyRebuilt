use std::fmt;

/// Errors produced while opening or reading a Jet/MSISAM database.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("not a Jet 4 / MSISAM database")]
    NotJet,

    #[error("unsupported database format version {0} (only Jet 4 / MSISAM is supported)")]
    UnsupportedVersion(u32),

    #[error("this file is password-protected; a password is required")]
    PasswordRequired,

    #[error("incorrect password")]
    BadPassword,

    #[error("unsupported encryption scheme (flags {0:#04x})")]
    UnsupportedEncryption(u8),

    #[error("corrupt database: {0}")]
    Corrupt(Corruption),

    #[error("no such table: {0}")]
    NoSuchTable(String),

    #[error("cannot write: {0}")]
    Write(String),
}

/// Describes where a structural inconsistency was found.
#[derive(Debug, Clone)]
pub struct Corruption {
    pub page: u32,
    pub what: &'static str,
}

impl fmt::Display for Corruption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (page {})", self.what, self.page)
    }
}

pub(crate) fn corrupt<T>(page: u32, what: &'static str) -> Result<T> {
    Err(Error::Corrupt(Corruption { page, what }))
}

pub type Result<T> = std::result::Result<T, Error>;
