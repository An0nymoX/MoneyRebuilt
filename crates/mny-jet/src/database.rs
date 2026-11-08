//! Page store, header handling and the system catalog.

use std::collections::HashMap;
use std::path::Path;

use crate::crypto::{self, CryptoHeader, PageCodec};
use crate::error::{Error, Result, corrupt};
use crate::table::Table;

/// Jet 4 / MSISAM page size.
pub const PAGE_SIZE: usize = 4096;

const MAGIC: [u8; 4] = [0x00, 0x01, 0x00, 0x00];
const SIG_MSISAM: &[u8] = b"MSISAM Database";
const SIG_JET: &[u8] = b"Standard Jet DB";
const VERSION_OFFSET: usize = 0x14;
const JET4_DB_KEY_OFFSET: usize = 0x3E;
/// MSysObjects always starts on page 2.
const CATALOG_TDEF_PAGE: u32 = 2;

pub(crate) fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

pub(crate) fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Storage engine flavour named in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// Microsoft Money's ISAM ("MSISAM Database").
    Msisam,
    /// Plain Jet 4 ("Standard Jet DB", i.e. Access 2000–2003 .mdb).
    Jet4,
}

/// Facts about a file that can be read without its password.
#[derive(Debug, Clone)]
pub struct HeaderInfo {
    pub engine: Engine,
    pub page_count: u32,
    pub needs_password: bool,
}

/// One table listed in MSysObjects.
#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub name: String,
    pub tdef_page: u32,
    pub flags: u32,
}

impl CatalogEntry {
    /// Jet's system/hidden tables (MSys*).
    pub fn is_system(&self) -> bool {
        self.flags & 0x8000_0002 != 0 || self.name.starts_with("MSys")
    }
}

/// A row slot on a data page.
pub(crate) struct RowSlot<'a> {
    pub bytes: &'a [u8],
    pub deleted: bool,
    pub overflow: bool,
}

/// An opened, decrypted, read-only database held in memory.
pub struct Database {
    data: Vec<u8>,
    header: Box<[u8]>,
    decrypted: Vec<Box<[u8]>>,
    pub(crate) codec: Option<PageCodec>,
    engine: Engine,
    page_count: u32,
    catalog: Vec<CatalogEntry>,
    by_name: HashMap<String, usize>,
}

fn check_header(data: &[u8]) -> Result<(Engine, Box<[u8]>)> {
    if data.len() < PAGE_SIZE || data[..4] != MAGIC {
        return Err(Error::NotJet);
    }
    let engine = if data[4..4 + SIG_MSISAM.len()] == *SIG_MSISAM {
        Engine::Msisam
    } else if data[4..4 + SIG_JET.len()] == *SIG_JET {
        Engine::Jet4
    } else {
        return Err(Error::NotJet);
    };
    let version = u32_at(data, VERSION_OFFSET);
    if version != 1 {
        return Err(Error::UnsupportedVersion(version));
    }
    let mut header: Box<[u8]> = data[..PAGE_SIZE].into();
    crypto::unmask_header(&mut header);
    Ok((engine, header))
}

impl Database {
    /// Inspects a file's header without decrypting it.
    pub fn probe(path: impl AsRef<Path>) -> Result<HeaderInfo> {
        let data = std::fs::read(path)?;
        Self::probe_bytes(&data)
    }

    pub fn probe_bytes(data: &[u8]) -> Result<HeaderInfo> {
        let (engine, header) = check_header(data)?;
        let needs_password = match engine {
            Engine::Msisam => !CryptoHeader::parse(&header)?.opens_without_password(),
            Engine::Jet4 => false,
        };
        Ok(HeaderInfo { engine, page_count: (data.len() / PAGE_SIZE) as u32, needs_password })
    }

    /// Opens a database file. `password` is the file password the user set in
    /// Money (`None` or empty for unprotected files).
    pub fn open(path: impl AsRef<Path>, password: Option<&str>) -> Result<Self> {
        Self::from_bytes(std::fs::read(path)?, password)
    }

    pub fn from_bytes(data: Vec<u8>, password: Option<&str>) -> Result<Self> {
        let (engine, header) = check_header(&data)?;
        let page_count = (data.len() / PAGE_SIZE) as u32;

        let mut decrypted = Vec::new();
        let mut kept_codec = None;
        match engine {
            Engine::Msisam => {
                let codec = CryptoHeader::parse(&header)?.codec(password)?;
                kept_codec = codec.clone();
                if let Some(codec) = codec {
                    let last = crypto::MAX_ENCRYPTED_PAGE.min(page_count.saturating_sub(1));
                    for n in 1..=last {
                        let start = n as usize * PAGE_SIZE;
                        let mut page: Box<[u8]> = data[start..start + PAGE_SIZE].into();
                        debug_assert!(PageCodec::is_encrypted_page(n));
                        codec.decode(n, &mut page);
                        decrypted.push(page);
                    }
                }
            }
            Engine::Jet4 => {
                if u32_at(&header, JET4_DB_KEY_OFFSET) != 0 {
                    return Err(Error::UnsupportedEncryption(0));
                }
            }
        }

        let mut db = Database { data, header, decrypted, codec: kept_codec, engine, page_count, catalog: Vec::new(), by_name: HashMap::new() };
        db.load_catalog()?;
        Ok(db)
    }

    /// A database from a file's bytes and its already-decrypted pages
    /// (`pages[n]` for n ≥ 1), keeping `codec` for later writes.
    pub(crate) fn from_decoded(data: Vec<u8>, pages: &[Vec<u8>], codec: Option<PageCodec>) -> Result<Self> {
        let (engine, header) = check_header(&data)?;
        let page_count = (data.len() / PAGE_SIZE) as u32;
        let decrypted = if codec.is_some() {
            let last = crypto::MAX_ENCRYPTED_PAGE.min(page_count.saturating_sub(1)) as usize;
            pages[1..=last].iter().map(|p| p.clone().into_boxed_slice()).collect()
        } else {
            Vec::new()
        };
        let mut db = Database { data, header, decrypted, codec, engine, page_count, catalog: Vec::new(), by_name: HashMap::new() };
        db.load_catalog()?;
        Ok(db)
    }

    /// The file as stored (encrypted pages included).
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    fn load_catalog(&mut self) -> Result<()> {
        let sys = Table::load(self, "MSysObjects", CATALOG_TDEF_PAGE)?;
        let (c_type, c_name, c_id, c_flags) = (sys.col("Type"), sys.col("Name"), sys.col("Id"), sys.col("Flags"));
        let mut catalog = Vec::new();
        for row in sys.rows(self)? {
            if row.at(c_type).as_i64() != Some(1) {
                continue; // 1 = local table
            }
            let (Some(name), Some(id)) = (row.at(c_name).as_str(), row.at(c_id).as_i64()) else {
                continue;
            };
            catalog.push(CatalogEntry {
                name: name.to_string(),
                tdef_page: (id as u32) & 0x00FF_FFFF,
                flags: row.at(c_flags).as_i64().unwrap_or(0) as u32,
            });
        }
        catalog.sort_by_key(|e| e.name.to_lowercase());
        self.by_name = catalog.iter().enumerate().map(|(i, e)| (e.name.to_lowercase(), i)).collect();
        self.catalog = catalog;
        Ok(())
    }

    pub fn engine(&self) -> Engine {
        self.engine
    }

    pub fn page_count(&self) -> u32 {
        self.page_count
    }

    /// All tables, including system tables, sorted by name.
    pub fn catalog(&self) -> &[CatalogEntry] {
        &self.catalog
    }

    pub fn has_table(&self, name: &str) -> bool {
        self.by_name.contains_key(&name.to_lowercase())
    }

    /// Loads a table definition by (case-insensitive) name.
    pub fn table(&self, name: &str) -> Result<Table> {
        let idx = *self.by_name.get(&name.to_lowercase()).ok_or_else(|| Error::NoSuchTable(name.to_string()))?;
        let e = &self.catalog[idx];
        Table::load(self, &e.name, e.tdef_page)
    }

    /// Returns a decoded page.
    pub fn page(&self, n: u32) -> Result<&[u8]> {
        if n == 0 {
            return Ok(&self.header);
        }
        if PageCodec::is_encrypted_page(n) {
            if let Some(p) = self.decrypted.get(n as usize - 1) {
                return Ok(p);
            }
        }
        let start = n as usize * PAGE_SIZE;
        match self.data.get(start..start + PAGE_SIZE) {
            Some(p) => Ok(p),
            None => corrupt(n, "page number beyond end of file"),
        }
    }

    /// Locates row `row` on data page `page_no`.
    pub(crate) fn row_slot(&self, page_no: u32, row: u16) -> Result<RowSlot<'_>> {
        let p = self.page(page_no)?;
        if p[0] != 0x01 {
            return corrupt(page_no, "expected a data page");
        }
        let n = u16_at(p, 0x0C);
        if row >= n {
            return corrupt(page_no, "row number out of range");
        }
        let raw = u16_at(p, 0x0E + 2 * row as usize);
        let start = (raw & 0x1FFF) as usize;
        let end = if row == 0 { PAGE_SIZE } else { (u16_at(p, 0x0E + 2 * (row as usize - 1)) & 0x1FFF) as usize };
        if start < 0x0E + 2 * n as usize || start > end || end > PAGE_SIZE {
            return corrupt(page_no, "row offsets out of bounds");
        }
        Ok(RowSlot { bytes: &p[start..end], deleted: raw & 0x8000 != 0, overflow: raw & 0x4000 != 0 })
    }

    /// Raw (still masked) header page, as stored on disk.
    pub(crate) fn raw_header(&self) -> &[u8] {
        &self.data[..PAGE_SIZE]
    }

    /// Follows a 4-byte (row:8, page:24) pointer.
    pub(crate) fn row_at_pointer(&self, ptr: u32) -> Result<RowSlot<'_>> {
        self.row_slot(ptr >> 8, (ptr & 0xFF) as u16)
    }
}
