//! Read-only reader for Jet 4 / MSISAM database files — the storage format of
//! Microsoft Money `.mny` files.
//!
//! ```no_run
//! let db = mny_jet::Database::open("sample.mny", None)?;
//! for row in db.table("ACCT")?.rows(&db)? {
//!     println!("{}", row.get("szFull"));
//! }
//! # Ok::<(), mny_jet::Error>(())
//! ```
//!
//! The whole file is loaded into memory; only pages 1–14 are encrypted, so
//! opening is essentially a single file read.

mod collation;
mod crypto;
mod database;
mod error;
mod index;
mod rc4;
mod table;
mod value;
mod verify;
mod writer;

pub use collation::text_key;
pub use database::{CatalogEntry, Database, Engine, HeaderInfo, PAGE_SIZE};
pub use error::{Corruption, Error, Result};
pub use index::{IndexEntry, encode_key, encode_key_part, page_entries, read_index};
pub use table::{Column, LogicalIndex, RealIndex, Row, Table, TableSchema};
pub use value::{ColumnType, Value, civil_from_unix_days, ole_date_to_ymd_hms};
pub use writer::Builder;
