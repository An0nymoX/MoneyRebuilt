//! An open document: a Money file (read-only) or a MoneyRebuilt file
//! (editable, saved automatically, with undo/redo).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate};
use mny_model::edit::EditResult;
use mny_model::store::{self, Sealer, StoreError};
use mny_model::{AccountId, Book, LoadError, TxnId};

use crate::fmt::Fmt;

/// Number of undo steps kept.
const UNDO_DEPTH: usize = 100;
/// Edits are written to disk this long after the last change.
const SAVE_DELAY: Duration = Duration::from_millis(700);
/// Backups kept next to a MoneyRebuilt file (one per opening).
const BACKUPS: usize = 10;

/// What an edit produced, so the screen can follow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Txn(TxnId),
    Account(AccountId),
    Id(i32),
}

struct Snapshot {
    label: String,
    book: Book,
}

pub struct Doc {
    pub path: PathBuf,
    /// Decoded storage of a Money file, for the data inspector.
    pub db: Option<mny_jet::Database>,
    pub book: Book,
    pub fmt: Fmt,
    pub load_ms: f64,
    /// "Today" for relative views; the last transaction date if the data is old.
    pub as_of: NaiveDate,
    pub stale: bool,
    /// False for Money files, which are never written.
    pub editable: bool,
    /// Bumped on every change so views can refresh cached results.
    pub revision: u64,
    sealer: Option<Sealer>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    save_due: Option<Instant>,
    pub save_error: Option<String>,
    pub backup: Option<PathBuf>,
}

impl Doc {
    fn with_book(path: &Path, book: Book, db: Option<mny_jet::Database>, editable: bool, load_ms: f64) -> Doc {
        let fmt = Fmt::from_lcid(book.info.lcid);
        let mut doc = Doc {
            path: path.to_path_buf(),
            db,
            book,
            fmt,
            load_ms,
            as_of: Local::now().date_naive(),
            stale: false,
            editable,
            revision: 0,
            sealer: None,
            undo: Vec::new(),
            redo: Vec::new(),
            save_due: None,
            save_error: None,
            backup: None,
        };
        doc.refresh_as_of();
        doc
    }

    /// Opens a Money file, read-only.
    pub fn open_money(path: &Path, password: Option<&str>) -> Result<Doc, LoadError> {
        let t0 = Instant::now();
        let db = mny_jet::Database::open(path, password)?;
        let book = Book::from_database(&db)?;
        Ok(Doc::with_book(path, book, Some(db), false, t0.elapsed().as_secs_f64() * 1000.0))
    }

    /// For a Money file opened with a password: keeps a key derived from it
    /// (not the password itself), so that a conversion stays protected by
    /// the same password.
    pub fn keep_money_key(&mut self, password: Option<&str>) -> Result<(), String> {
        if let Some(pw) = password.filter(|p| !p.is_empty()) {
            self.sealer = Some(Sealer::new(pw).map_err(|e| e.to_string())?);
        }
        Ok(())
    }

    /// Opens a MoneyRebuilt file for editing, after backing it up.
    pub fn open_native(path: &Path, password: Option<&str>) -> Result<Doc, StoreError> {
        let t0 = Instant::now();
        let data = std::fs::read(path)?;
        let (book, sealer) = store::open_bytes(&data, password)?;
        let mut doc = Doc::with_book(path, book, None, true, t0.elapsed().as_secs_f64() * 1000.0);
        doc.sealer = sealer;
        doc.backup = store::backup(path, BACKUPS).ok();
        Ok(doc)
    }

    /// Creates a new MoneyRebuilt file, encrypted when `sealer` is given.
    pub fn create(path: &Path, book: Book, sealer: Option<Sealer>) -> Result<Doc, StoreError> {
        store::save_sealed(&book, path, sealer.as_ref())?;
        let mut doc = Doc::with_book(path, book, None, true, 0.0);
        doc.sealer = sealer;
        Ok(doc)
    }

    /// Writes this book as a new MoneyRebuilt file. A file opened with a
    /// password gives a file protected by the same password.
    pub fn convert_to(&self, path: &Path) -> Result<Doc, StoreError> {
        Doc::create(path, self.book.clone(), self.sealer.clone())
    }

    pub fn is_money(&self) -> bool {
        !self.editable
    }

    pub fn is_protected(&self) -> bool {
        self.sealer.is_some()
    }

    pub fn sym(&self, acct: AccountId) -> &str {
        self.book.account_currency(acct).map_or("", |c| c.symbol())
    }

    pub fn default_sym(&self) -> &str {
        self.book.info.default_currency.and_then(|c| self.book.currency(c)).map_or("", |c| c.symbol())
    }

    pub fn file_name(&self) -> String {
        self.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn refresh_as_of(&mut self) {
        let today = Local::now().date_naive();
        let last = self.book.date_range().map(|r| r.1);
        (self.as_of, self.stale) = match last {
            Some(l) if !self.editable && l < today - chrono::Duration::days(45) => (l, true),
            _ => (today, false),
        };
    }

    /// Applies an edit atomically: on error the book is left unchanged.
    pub fn apply(&mut self, label: impl Into<String>, f: impl FnOnce(&mut Book) -> EditResult<Outcome>) -> Result<Outcome, String> {
        if !self.editable {
            return Err(crate::i18n::t("This Money file is read-only. Convert it to a MoneyRebuilt file to edit it.").into());
        }
        let before = self.book.clone();
        match f(&mut self.book) {
            Ok(outcome) => {
                self.undo.push(Snapshot { label: label.into(), book: before });
                if self.undo.len() > UNDO_DEPTH {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.changed();
                Ok(outcome)
            }
            Err(e) => {
                self.book = before;
                Err(crate::i18n::tr_dyn(&capitalize(&e.to_string())))
            }
        }
    }

    fn changed(&mut self) {
        self.revision += 1;
        self.save_due = Some(Instant::now() + SAVE_DELAY);
        self.refresh_as_of();
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }

    pub fn undo(&mut self) -> Option<String> {
        let s = self.undo.pop()?;
        let current = std::mem::replace(&mut self.book, s.book);
        self.redo.push(Snapshot { label: s.label.clone(), book: current });
        self.changed();
        Some(s.label)
    }

    pub fn redo(&mut self) -> Option<String> {
        let s = self.redo.pop()?;
        let current = std::mem::replace(&mut self.book, s.book);
        self.undo.push(Snapshot { label: s.label.clone(), book: current });
        self.changed();
        Some(s.label)
    }

    pub fn has_unsaved(&self) -> bool {
        self.save_due.is_some()
    }

    /// Saves if a save is due; returns how long until the next one.
    pub fn tick(&mut self) -> Option<Duration> {
        let due = self.save_due?;
        let now = Instant::now();
        if now >= due {
            self.save_now();
            None
        } else {
            Some(due - now)
        }
    }

    /// Whether this is a Money file being edited in place.
    pub fn is_money_direct(&self) -> bool {
        self.editable && self.db.is_some()
    }

    /// Starts editing a Money file in place: checks that Money does not hold
    /// it, then backs it up before the first change is written.
    pub fn enable_money_editing(&mut self) -> Result<(), String> {
        if self.editable || self.db.is_none() {
            return Ok(());
        }
        // Money keeps its file open for writing; so would a second writer.
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.path)
            .map_err(|e| crate::trf!("{} is in use or read-only ({e}). Close Money first.", self.file_name()))?;
        self.backup = Some(store::backup(&self.path, BACKUPS).map_err(|e| crate::trf!("Could not back up {}: {e}", self.path.display()))?);
        self.editable = true;
        self.refresh_as_of();
        Ok(())
    }

    /// Writes the book into the Money file (changed tables only, indexes
    /// rebuilt, read back and checked before the file is replaced).
    fn save_money(&mut self) -> Result<(), String> {
        let db = self.db.as_ref().ok_or(crate::i18n::t("no Money file"))?;
        let saved = mny_model::mnysave::save_to_money(db, &self.book).map_err(|e| e.to_string())?;
        store::write_atomic(&self.path, saved.bytes()).map_err(|e| e.to_string())?;
        self.db = Some(saved);
        Ok(())
    }

    pub fn save_now(&mut self) {
        if !self.editable || self.save_due.is_none() {
            return;
        }
        let result = if self.db.is_some() {
            self.save_money()
        } else {
            store::save_sealed(&self.book, &self.path, self.sealer.as_ref()).map_err(|e| e.to_string())
        };
        match result {
            Ok(()) => {
                self.save_due = None;
                self.save_error = None;
            }
            Err(e) => {
                // Keep the edits in memory and retry later.
                self.save_error = Some(crate::trf!("Could not save {}: {e}", self.path.display()));
                self.save_due = Some(Instant::now() + Duration::from_secs(10));
            }
        }
    }

    /// Writes a copy elsewhere and continues working on it.
    pub fn save_as(&mut self, path: &Path) -> Result<(), String> {
        store::save_sealed(&self.book, path, self.sealer.as_ref()).map_err(|e| e.to_string())?;
        self.path = path.to_path_buf();
        self.save_due = None;
        Ok(())
    }

    /// Sets, changes or (with `None`) removes the file's password.
    pub fn set_password(&mut self, password: Option<&str>) -> Result<(), String> {
        let sealer = match password.filter(|p| !p.is_empty()) {
            Some(pw) => Some(Sealer::new(pw).map_err(|e| e.to_string())?),
            None => None,
        };
        store::save_sealed(&self.book, &self.path, sealer.as_ref()).map_err(|e| e.to_string())?;
        // The backups follow, so that no earlier copy stays readable
        // without the new password.
        let backups = store::reseal_backups(&self.path, self.sealer.as_ref(), sealer.as_ref());
        self.sealer = sealer;
        self.save_due = None;
        backups.map(|_| ()).map_err(|e| crate::trf!("Saved, but the backups could not all be updated: {e}"))
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        self.save_now();
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mrb-doc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn converting_keeps_the_money_password() {
        let dir = temp_dir("convert");
        // A Money file opened with a password, and one opened without.
        let mut protected = Doc::with_book(&dir.join("locked.mny"), Book::new_empty(0x040C), None, false, 0.0);
        protected.keep_money_key(Some("secret")).unwrap();
        let mut open = Doc::with_book(&dir.join("open.mny"), Book::new_empty(0x040C), None, false, 0.0);
        open.keep_money_key(None).unwrap();

        let target = dir.join("locked.mrb");
        let converted = protected.convert_to(&target).unwrap();
        assert!(converted.is_protected());
        assert!(store::is_encrypted(&target).unwrap());
        assert!(matches!(store::load(&target, None), Err(StoreError::PasswordRequired)));
        assert!(store::load(&target, Some("secret")).is_ok());

        let target = dir.join("open.mrb");
        assert!(!open.convert_to(&target).unwrap().is_protected());
        assert!(!store::is_encrypted(&target).unwrap());
        drop(converted);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_new_password_covers_the_backups() {
        let dir = temp_dir("password");
        let path = dir.join("Finances.mrb");
        drop(Doc::create(&path, Book::new_empty(0x040C), None).unwrap());
        // Opening makes a plain backup.
        let mut doc = Doc::open_native(&path, None).unwrap();
        let backup = doc.backup.clone().unwrap();
        assert!(!store::is_encrypted(&backup).unwrap());
        doc.set_password(Some("secret")).unwrap();
        assert!(store::is_encrypted(&path).unwrap());
        assert!(store::is_encrypted(&backup).unwrap());
        assert!(store::load(&backup, Some("secret")).is_ok());
        doc.set_password(None).unwrap();
        assert!(!store::is_encrypted(&backup).unwrap());
        drop(doc);
        std::fs::remove_dir_all(&dir).ok();
    }
}
