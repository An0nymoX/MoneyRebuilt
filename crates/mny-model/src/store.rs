//! MoneyRebuilt's own file format (`.mrb`).
//!
//! * Plain files are JSON: `{"format":"moneyrebuilt","version":1,"book":{…}}`.
//! * Protected files are `MRBENC01` + 16-byte salt + 12-byte nonce + the same
//!   JSON encrypted with AES-256-GCM, keyed by Argon2id(password, salt).
//!
//! Saves are atomic: the file is written next to the target and renamed.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Nonce};
use serde::{Deserialize, Serialize};

use crate::Book;

pub const EXTENSION: &str = "mrb";
const MAGIC: &[u8; 8] = b"MRBENC01";
const FORMAT: &str = "moneyrebuilt";
const VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a MoneyRebuilt file: {0}")]
    Format(String),
    #[error("this file is password-protected; a password is required")]
    PasswordRequired,
    #[error("incorrect password")]
    BadPassword,
    #[error("this file was written by a newer version (format {0})")]
    TooNew(u32),
}

#[derive(Serialize)]
struct FileOut<'a> {
    format: &'static str,
    version: u32,
    saved: String,
    book: &'a Book,
}

#[derive(Deserialize)]
struct FileIn {
    format: String,
    version: u32,
    book: serde_json::Value,
}

/// Files written before ADR-0001 carry Money's raw bits: `flags` on accounts
/// and transactions, and `status` on Scheduled transactions. The facts the
/// model keeps are derived from them once, here, and the bits are dropped.
fn upgrade_old_shape(book: &mut serde_json::Value) {
    use serde_json::Value;
    /// `ACCT.grfFlags`: Money's watch list.
    const WATCH_LIST: u64 = 0x200;
    /// `TRN.grftt`: the Mirror leg of a Transfer.
    const TRANSFER_TO: u64 = 0x04;
    fn take_flags(o: &mut serde_json::Map<String, Value>) -> Option<u64> {
        o.remove("flags").and_then(|f| f.as_u64())
    }
    let mut upgrade_txn = |t: &mut Value| {
        if let Some(o) = t.as_object_mut()
            && let Some(f) = take_flags(o)
        {
            o.entry("mirror").or_insert(Value::Bool(f & TRANSFER_TO != 0));
        }
    };
    if let Some(list) = book.get_mut("transactions").and_then(Value::as_array_mut) {
        list.iter_mut().for_each(&mut upgrade_txn);
        name_leg_links(list);
    }
    if let Some(list) = book.get_mut("scheduled").and_then(Value::as_array_mut) {
        for s in list.iter_mut().filter_map(Value::as_object_mut) {
            s.remove("status");
            if let Some(t) = s.get_mut("template") {
                upgrade_txn(t);
            }
        }
    }
    if let Some(list) = book.get_mut("accounts").and_then(Value::as_array_mut) {
        for o in list.iter_mut().filter_map(Value::as_object_mut) {
            if let Some(f) = take_flags(o) {
                o.entry("watch_list").or_insert(Value::Bool(f & WATCH_LIST != 0));
            }
        }
    }
}

/// Files written before the Leg links were named carry one `peer` field on
/// transactions: the other Leg of a Transfer, or, on the Mirror leg of a
/// split's transfer line, the split. It is the split when one of that
/// transaction's lines links back here (split lines read their old `peer`
/// as `other_leg` through a serde alias).
fn name_leg_links(transactions: &mut [serde_json::Value]) {
    use serde_json::Value;
    let as_id = |v: Option<&Value>| v.and_then(Value::as_i64);
    let mut split_lines: HashSet<(i64, i64)> = HashSet::new();
    for t in transactions.iter() {
        let Some(parent) = as_id(t.get("id")) else { continue };
        for s in t.get("splits").and_then(Value::as_array).into_iter().flatten() {
            if let Some(leg) = as_id(s.get("peer").or_else(|| s.get("other_leg"))) {
                split_lines.insert((parent, leg));
            }
        }
    }
    for o in transactions.iter_mut().filter_map(Value::as_object_mut) {
        let Some(link) = o.remove("peer") else { continue };
        let me = as_id(o.get("id"));
        let field = match (as_id(Some(&link)), me) {
            (Some(p), Some(me)) if split_lines.contains(&(p, me)) => "split_parent",
            _ => "other_leg",
        };
        o.entry(field).or_insert(link);
    }
}

fn derive_key(password: &str, salt: &[u8]) -> Result<[u8; 32], StoreError> {
    let mut key = [0u8; 32];
    argon2::Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| StoreError::Format(format!("key derivation failed: {e}")))?;
    Ok(key)
}

/// An encryption key derived from a password, with its salt. Keeping it
/// (instead of the password) lets every save re-encrypt without re-running
/// the deliberately slow key derivation; each save uses a fresh nonce.
#[derive(Clone)]
pub struct Sealer {
    salt: [u8; 16],
    key: [u8; 32],
}

impl Sealer {
    /// Derives a key for `password` with a new random salt.
    pub fn new(password: &str) -> Result<Sealer, StoreError> {
        let mut salt = [0u8; 16];
        aes_gcm::aead::rand_core::RngCore::fill_bytes(&mut OsRng, &mut salt);
        Ok(Sealer { salt, key: derive_key(password, &salt)? })
    }

    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, StoreError> {
        let cipher = Aes256Gcm::new_from_slice(&self.key).expect("32-byte key");
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ct = cipher.encrypt(&nonce, plain).map_err(|_| StoreError::Format("encryption failed".into()))?;
        let mut out = Vec::with_capacity(8 + 16 + 12 + ct.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// Decrypts `data` if it was sealed with this key (same salt).
    fn unseal(&self, data: &[u8]) -> Option<Vec<u8>> {
        let rest = data.strip_prefix(MAGIC)?;
        if rest.len() < 16 + 12 + 16 || rest[..16] != self.salt {
            return None;
        }
        let (nonce, ct) = rest[16..].split_at(12);
        Aes256Gcm::new_from_slice(&self.key).ok()?.decrypt(Nonce::from_slice(nonce), ct).ok()
    }
}

impl Drop for Sealer {
    fn drop(&mut self) {
        // Best effort: do not leave the key in freed memory.
        for b in &mut self.key {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

impl std::fmt::Debug for Sealer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sealer(..)")
    }
}

fn to_json(book: &Book) -> Result<Vec<u8>, StoreError> {
    let saved = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    serde_json::to_vec(&FileOut { format: FORMAT, version: VERSION, saved, book }).map_err(|e| StoreError::Format(e.to_string()))
}

/// Serialises a book, encrypted when a (non-empty) password is given.
pub fn to_bytes(book: &Book, password: Option<&str>) -> Result<Vec<u8>, StoreError> {
    match password.filter(|p| !p.is_empty()) {
        None => to_json(book),
        Some(pw) => Sealer::new(pw)?.seal(&to_json(book)?),
    }
}

/// Serialises a book, encrypted with `sealer` when given.
pub fn to_bytes_sealed(book: &Book, sealer: Option<&Sealer>) -> Result<Vec<u8>, StoreError> {
    let json = to_json(book)?;
    match sealer {
        None => Ok(json),
        Some(s) => s.seal(&json),
    }
}

pub fn from_bytes(data: &[u8], password: Option<&str>) -> Result<Book, StoreError> {
    open_bytes(data, password).map(|(book, _)| book)
}

/// Like [`from_bytes`], also returning the key of a protected file so later
/// saves can reuse it.
pub fn open_bytes(data: &[u8], password: Option<&str>) -> Result<(Book, Option<Sealer>), StoreError> {
    let mut sealer = None;
    let json: std::borrow::Cow<[u8]> = if data.starts_with(MAGIC) {
        let pw = password.filter(|p| !p.is_empty()).ok_or(StoreError::PasswordRequired)?;
        if data.len() < 8 + 16 + 12 + 16 {
            return Err(StoreError::Format("truncated file".into()));
        }
        let (salt, rest) = data[8..].split_at(16);
        let (nonce, ct) = rest.split_at(12);
        let s = Sealer { salt: salt.try_into().expect("16 bytes"), key: derive_key(pw, salt)? };
        let cipher = Aes256Gcm::new_from_slice(&s.key).expect("32-byte key");
        let plain = cipher.decrypt(Nonce::from_slice(nonce), ct).map_err(|_| StoreError::BadPassword)?;
        sealer = Some(s);
        plain.into()
    } else {
        data.into()
    };
    let file: FileIn = serde_json::from_slice(&json).map_err(|e| StoreError::Format(e.to_string()))?;
    if file.format != FORMAT {
        return Err(StoreError::Format(format!("unexpected format “{}”", file.format)));
    }
    if file.version > VERSION {
        return Err(StoreError::TooNew(file.version));
    }
    let mut raw = file.book;
    upgrade_old_shape(&mut raw);
    let mut parts: crate::Parts = serde_json::from_value(raw).map_err(|e| StoreError::Format(e.to_string()))?;
    crate::category_tree::repair(&mut parts.categories);
    Ok((Book::from_parts(parts), sealer))
}

pub fn is_encrypted(path: &Path) -> std::io::Result<bool> {
    let mut head = [0u8; 8];
    let mut f = std::fs::File::open(path)?;
    let n = std::io::Read::read(&mut f, &mut head)?;
    Ok(n == 8 && &head == MAGIC)
}

/// Writes atomically (temporary file, then rename).
pub fn save(book: &Book, path: &Path, password: Option<&str>) -> Result<(), StoreError> {
    write_atomic(path, &to_bytes(book, password)?)
}

/// Writes atomically, encrypted with `sealer` when given.
pub fn save_sealed(book: &Book, path: &Path, sealer: Option<&Sealer>) -> Result<(), StoreError> {
    write_atomic(path, &to_bytes_sealed(book, sealer)?)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let tmp = path.with_extension(format!("{EXTENSION}.tmp"));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load(path: &Path, password: Option<&str>) -> Result<Book, StoreError> {
    from_bytes(&std::fs::read(path)?, password)
}

/// Copies `path` into a sibling "<name> backups" folder, keeping the most
/// recent `keep` copies. Returns the backup's path.
pub fn backup(path: &Path, keep: usize) -> std::io::Result<PathBuf> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "book".into());
    let dir = backup_dir(path);
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y-%m-%d %H%M%S");
    // Same extension as the file (.mrb, or .mny for Money files).
    let ext = path.extension().map_or_else(|| EXTENSION.to_string(), |e| e.to_string_lossy().into_owned());
    let target = dir.join(format!("{stem} {stamp}.{ext}"));
    std::fs::copy(path, &target)?;
    let mut existing: Vec<PathBuf> =
        std::fs::read_dir(&dir)?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| *x == *ext)).collect();
    existing.sort();
    while existing.len() > keep {
        let old = existing.remove(0);
        std::fs::remove_file(old).ok();
    }
    Ok(target)
}

/// The folder [`backup`] writes into: "<name> backups" next to the file.
pub fn backup_dir(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "book".into());
    path.with_file_name(format!("{stem} backups"))
}

/// After the password of `path` changed from `old` to `new` (`None`: no
/// password), rewrites its backups to match, so that no earlier copy stays
/// readable without the new password. Backups sealed with yet another
/// password cannot be opened and are left as they are. Returns how many
/// backups were rewritten.
pub fn reseal_backups(path: &Path, old: Option<&Sealer>, new: Option<&Sealer>) -> Result<usize, StoreError> {
    let Ok(entries) = std::fs::read_dir(backup_dir(path)) else { return Ok(0) };
    let mut rewritten = 0;
    for file in entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| *x == *EXTENSION)) {
        let data = std::fs::read(&file)?;
        let plain = if data.starts_with(MAGIC) {
            match old.and_then(|s| s.unseal(&data)) {
                Some(plain) => plain,
                None => continue,
            }
        } else if new.is_some() && data.first() == Some(&b'{') {
            data
        } else {
            continue;
        };
        let out = match new {
            Some(s) => s.seal(&plain)?,
            None => plain,
        };
        write_atomic(&file, &out)?;
        rewritten += 1;
    }
    Ok(rewritten)
}
