//! Saving a Book into a Money file: kept as an entry point. The save itself
//! is [`crate::money::save`].

use mny_jet::Database;

use crate::Book;

pub use crate::money::MnySaveError;
pub use crate::money::accounts::balance_cache_mismatches;

/// Writes `book` into a copy of `db`: see [`crate::money::save`].
pub fn save_to_money(db: &Database, book: &Book) -> Result<Database, MnySaveError> {
    crate::money::save(db, book)
}
