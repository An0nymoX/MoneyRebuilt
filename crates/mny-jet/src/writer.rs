//! Rewriting tables of a database, as the Jet engine would leave them.
//!
//! [`Builder::rewrite_table`] replaces every row of a table and rebuilds all
//! of its indexes:
//! * rows are encoded in the reader's exact layout and packed into data
//!   pages; long values over 256 bytes go on chained `LVAL` pages;
//! * each index is rebuilt as a B-tree with Jet's layout (leaves packed full,
//!   node entries holding their subtree's largest entry, the rightmost child
//!   in the node's "tail", pages linked per level, shared-prefix compression);
//! * the table definition gets the new row and entry counts, index roots, and
//!   usage maps (pages owned) and free-space maps;
//! * the old data and index pages are cleared and returned to the global
//!   free-page map (page 1), from which new pages are taken first.
//!
//! The whole file is produced in memory; pages 1–14 are re-encrypted with the
//! file's key for Money files.

use std::collections::BTreeSet;
use std::path::Path;

use crate::crypto::PageCodec;
use crate::database::{Database, PAGE_SIZE, u16_at, u32_at};
use crate::error::{Error, Result};
use crate::index::{ENTRIES_START, OFFSET_MASK, OFFSET_NEXT, OFFSET_PREFIX_LEN, OFFSET_PREV, OFFSET_TAIL, PAGE_LEAF, PAGE_NODE};
use crate::table::{Column, Table, TableSchema};
use crate::value::{ColumnType, Value};

/// Most rows Jet puts on one data page.
const MAX_ROWS_PER_PAGE: usize = 255;
const DATA_PAGE_HEADER: usize = 14;
/// Pages covered by one usage-bitmap page (type 0x05, 4-byte header).
const PAGES_PER_BITMAP: u32 = ((PAGE_SIZE - 4) * 8) as u32;
/// Where the global free-page map lives.
const GLOBAL_MAP: (u16, u32) = (0, 1);
/// A data page with at least this much room is listed in the table's
/// free-space map.
const FREE_SPACE_THRESHOLD: usize = 64;

fn werr<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Write(msg.into()))
}

/// A mutable, decoded copy of a database's pages.
pub struct Builder {
    raw_header: Vec<u8>,
    /// Decoded pages; index 0 is unused (the raw header is kept instead).
    pages: Vec<Vec<u8>>,
    codec: Option<PageCodec>,
    /// Pages that may be reused.
    free: BTreeSet<u32>,
    /// Free pages beyond the end of the file recorded in the global map.
    free_beyond: BTreeSet<u32>,
}

/// A parsed usage map.
struct UsageMap {
    /// Pages whose bit is set.
    pages: BTreeSet<u32>,
    /// Bitmap pages of a reference map.
    bitmap_pages: Vec<u32>,
}

impl Database {
    /// Starts a writable copy of this database.
    pub fn builder(&self) -> Result<Builder> {
        let mut pages = Vec::with_capacity(self.page_count() as usize);
        pages.push(Vec::new());
        for n in 1..self.page_count() {
            pages.push(self.page(n)?.to_vec());
        }
        let mut b =
            Builder { raw_header: self.raw_header().to_vec(), pages, codec: self.codec.clone(), free: BTreeSet::new(), free_beyond: BTreeSet::new() };
        let global = b.read_map(GLOBAL_MAP)?;
        let n = b.pages.len() as u32;
        b.free = global.pages.iter().copied().filter(|&p| p > 14 && p < n).collect();
        b.free_beyond = global.pages.into_iter().filter(|&p| p >= n).collect();
        Ok(b)
    }
}

impl Builder {
    pub fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    // ---- pages ---------------------------------------------------------------

    /// A page for new content: a free one if any, else a new one at the end.
    fn alloc(&mut self) -> u32 {
        if let Some(p) = self.free.pop_first() {
            self.pages[p as usize] = vec![0u8; PAGE_SIZE];
            return p;
        }
        let p = self.pages.len() as u32;
        self.pages.push(vec![0u8; PAGE_SIZE]);
        self.free_beyond.remove(&p);
        p
    }

    /// Clears a page and makes it available again.
    fn release(&mut self, p: u32) {
        if p > 14 && (p as usize) < self.pages.len() {
            self.pages[p as usize] = vec![0u8; PAGE_SIZE];
            self.free.insert(p);
        }
    }

    // ---- usage maps ----------------------------------------------------------

    fn map_row(&self, at: (u16, u32)) -> Result<std::ops::Range<usize>> {
        let page = self.pages.get(at.1 as usize).ok_or_else(|| Error::Write("usage map page missing".into()))?;
        row_range(page, at.0)
    }

    fn read_map(&self, at: (u16, u32)) -> Result<UsageMap> {
        let range = self.map_row(at)?;
        let m = &self.pages[at.1 as usize][range];
        let mut out = UsageMap { pages: BTreeSet::new(), bitmap_pages: Vec::new() };
        match m.first() {
            Some(0) if m.len() >= 5 => {
                let start = u32_at(m, 1);
                bits(&m[5..], start, &mut out.pages);
            }
            Some(1) => {
                for (k, c) in m[1..].chunks_exact(4).enumerate() {
                    let bp = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                    if bp == 0 {
                        continue;
                    }
                    let page = self.pages.get(bp as usize).ok_or_else(|| Error::Write("usage bitmap page missing".into()))?;
                    if page[0] != 0x05 {
                        return werr(format!("page {bp} is not a usage bitmap"));
                    }
                    out.bitmap_pages.push(bp);
                    bits(&page[4..], k as u32 * PAGES_PER_BITMAP, &mut out.pages);
                }
            }
            _ => return werr(format!("unknown usage map type at page {}", at.1)),
        }
        Ok(out)
    }

    /// Replaces the contents of a usage map with `pages`: inline when they
    /// fit the row's bitmap, otherwise a reference map with bitmap pages.
    fn write_map(&mut self, at: (u16, u32), pages: &BTreeSet<u32>) -> Result<()> {
        for bp in self.read_map(at)?.bitmap_pages {
            self.release(bp);
        }
        let range = self.map_row(at)?;
        let row_len = range.len();
        if row_len < 5 {
            return werr("usage map row too short");
        }
        let span = ((row_len - 5) * 8) as u32;
        let start = pages.first().map_or(0, |p| p / 8 * 8);
        let mut row = vec![0u8; row_len];
        if pages.last().is_none_or(|&last| last < start + span) {
            row[1..5].copy_from_slice(&start.to_le_bytes());
            for &p in pages {
                let i = (p - start) as usize;
                row[5 + i / 8] |= 1 << (i % 8);
            }
        } else {
            row[0] = 0x01;
            let needed: BTreeSet<u32> = pages.iter().map(|p| p / PAGES_PER_BITMAP).collect();
            if let Some(&k) = needed.last()
                && 1 + 4 * (k as usize + 1) > row_len
            {
                return werr("file too large for this usage map");
            }
            for k in needed {
                let bp = self.alloc();
                let page = &mut self.pages[bp as usize];
                page[0] = 0x05;
                page[1] = 0x01;
                for &p in pages.iter().filter(|p| *p / PAGES_PER_BITMAP == k) {
                    let i = (p - k * PAGES_PER_BITMAP) as usize;
                    page[4 + i / 8] |= 1 << (i % 8);
                }
                let o = 1 + 4 * k as usize;
                row[o..o + 4].copy_from_slice(&bp.to_le_bytes());
            }
        }
        self.pages[at.1 as usize][range].copy_from_slice(&row);
        Ok(())
    }

    /// Records the free pages in the global map, keeping its layout.
    fn write_global_map(&mut self) -> Result<()> {
        let range = self.map_row(GLOBAL_MAP)?;
        let n = self.pages.len() as u32;
        let free: BTreeSet<u32> = self.free.iter().chain(self.free_beyond.iter().filter(|&&p| p >= n)).copied().collect();
        let row = self.pages[GLOBAL_MAP.1 as usize][range.clone()].to_vec();
        match row.first() {
            Some(0) => {
                let start = u32_at(&row, 1);
                let mut new = row.clone();
                new[5..].fill(0);
                for &p in free.iter().filter(|&&p| p >= start) {
                    let i = (p - start) as usize;
                    if 5 + i / 8 < new.len() {
                        new[5 + i / 8] |= 1 << (i % 8);
                    }
                }
                self.pages[GLOBAL_MAP.1 as usize][range].copy_from_slice(&new);
            }
            Some(1) => {
                for (k, c) in row[1..].chunks_exact(4).enumerate() {
                    let bp = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize;
                    if bp == 0 || bp >= self.pages.len() {
                        continue;
                    }
                    let base = k as u32 * PAGES_PER_BITMAP;
                    let page = &mut self.pages[bp];
                    page[4..].fill(0);
                    for &p in free.iter().filter(|&&p| p >= base && p < base + PAGES_PER_BITMAP) {
                        let i = (p - base) as usize;
                        page[4 + i / 8] |= 1 << (i % 8);
                    }
                }
            }
            _ => return werr("unknown global usage map type"),
        }
        Ok(())
    }

    // ---- table definitions ---------------------------------------------------

    /// Writes bytes at an offset of a (possibly multi-page) table definition.
    fn write_tdef(&mut self, tdef: u32, offset: usize, bytes: &[u8]) -> Result<()> {
        for (i, &b) in bytes.iter().enumerate() {
            let mut off = offset + i;
            let mut page = tdef;
            if off >= PAGE_SIZE {
                off -= PAGE_SIZE;
                page = u32_at(&self.pages[page as usize], 4);
                while off >= PAGE_SIZE - 8 {
                    off -= PAGE_SIZE - 8;
                    page = u32_at(&self.pages[page as usize], 4);
                    if page == 0 {
                        return werr("table definition shorter than expected");
                    }
                }
                off += 8;
            }
            self.pages[page as usize][off] = b;
        }
        Ok(())
    }

    // ---- tables --------------------------------------------------------------

    /// Replaces every row of `table` (read from the database this builder
    /// came from) and rebuilds its indexes. Each row has one value per
    /// column, in `table.columns()` order.
    pub fn rewrite_table(&mut self, table: &Table, rows: &[Vec<Value>]) -> Result<()> {
        let s = table.schema();
        let err = |i: usize, e: String| Error::Write(format!("{}: row {i}: {e}", s.name));

        // Old pages go back to the free list first, so they can be reused.
        let old_data = self.read_map(s.usage_map)?.pages;
        for p in old_data {
            let owned = self.pages.get(p as usize).is_some_and(|pg| pg[0] == 0x01 && u32_at(pg, 4) == s.tdef_page);
            if owned {
                self.release(p);
            }
        }
        for idx in &s.real_indexes {
            for p in self.read_map(idx.usage_map)?.pages {
                let owned = self.pages.get(p as usize).is_some_and(|pg| matches!(pg[0], PAGE_LEAF | PAGE_NODE) && u32_at(pg, 4) == s.tdef_page);
                if owned {
                    self.release(p);
                }
            }
        }

        // Rows.
        let mut encoded = Vec::with_capacity(rows.len());
        for (i, r) in rows.iter().enumerate() {
            if r.len() != s.columns.len() {
                return Err(err(i, format!("{} values for {} columns", r.len(), s.columns.len())));
            }
            let bytes = self.encode_row(s, r).map_err(|e| err(i, e))?;
            if bytes.len() + 2 > PAGE_SIZE - DATA_PAGE_HEADER {
                return Err(err(i, format!("row too large ({} bytes)", bytes.len())));
            }
            encoded.push(bytes);
        }
        let mut groups: Vec<Vec<Vec<u8>>> = Vec::new();
        let mut used = DATA_PAGE_HEADER;
        for r in encoded {
            let full = groups.last().is_none_or(|g| used + r.len() + 2 > PAGE_SIZE || g.len() >= MAX_ROWS_PER_PAGE);
            if full {
                groups.push(Vec::new());
                used = DATA_PAGE_HEADER;
            }
            used += r.len() + 2;
            groups.last_mut().expect("group").push(r);
        }
        let mut data_pages = BTreeSet::new();
        let mut with_room = BTreeSet::new();
        let mut positions = Vec::with_capacity(rows.len());
        for g in &groups {
            let p = self.alloc();
            let (page, free) = data_page(s.tdef_page.to_le_bytes(), g);
            self.pages[p as usize] = page;
            for k in 0..g.len() {
                positions.push((p, k as u16));
            }
            data_pages.insert(p);
            if free >= FREE_SPACE_THRESHOLD {
                with_room.insert(p);
            }
        }
        self.write_map(s.usage_map, &data_pages)?;
        self.write_map(s.free_map, &with_room)?;
        self.write_tdef(s.tdef_page, 16, &(rows.len() as u32).to_le_bytes())?;

        // Indexes.
        for (ri, idx) in s.real_indexes.iter().enumerate() {
            let entries = table
                .index_entries_of(idx, positions.iter().copied().zip(rows.iter().map(|r| r.as_slice())))
                .ok_or_else(|| Error::Write(format!("{}: a value of index #{ri} cannot be encoded", s.name)))?;
            if idx.flags & 0x01 != 0 {
                // Keys with a NULL column never conflict.
                let cols: Vec<usize> = idx.columns.iter().filter_map(|(n, _)| s.columns.iter().position(|c| c.col_num == *n)).collect();
                let key_of: std::collections::HashMap<(u32, u16), &Vec<u8>> = entries.iter().map(|(k, p)| (*p, k)).collect();
                let mut seen = std::collections::HashSet::new();
                for (pos, r) in positions.iter().zip(rows) {
                    if cols.iter().any(|&i| s.columns[i].ty != ColumnType::Bool && r[i].is_null()) {
                        continue;
                    }
                    if let Some(k) = key_of.get(pos)
                        && !seen.insert(*k)
                    {
                        return werr(format!("{}: duplicate value in unique index #{ri}", s.name));
                    }
                }
            }
            let (root, pages) = self.build_index(s.tdef_page, &entries)?;
            self.write_map(idx.usage_map, &pages)?;
            self.write_tdef(s.tdef_page, idx.def_offset + 38, &root.to_le_bytes())?;
            // Statistics: the number of distinct keys.
            let distinct = entries.windows(2).filter(|w| w[0].0 != w[1].0).count() + usize::from(!entries.is_empty());
            self.write_tdef(s.tdef_page, 63 + ri * 12 + 4, &(distinct as u32).to_le_bytes())?;
        }
        Ok(())
    }

    /// Kept for the test-fixture generator: same as [`Builder::rewrite_table`].
    pub fn replace_rows(&mut self, table: &Table, rows: &[Vec<Value>]) -> Result<()> {
        self.rewrite_table(table, rows)
    }

    /// Builds an index B-tree from sorted entries; returns its root and pages.
    fn build_index(&mut self, tdef: u32, entries: &[(Vec<u8>, (u32, u16))]) -> Result<(u32, BTreeSet<u32>)> {
        let mut all = BTreeSet::new();
        // Leaf entries: key, 3-byte page, 1-byte row.
        let mut level: Vec<Vec<Vec<u8>>> = Vec::new();
        let mut packer = Packer::default();
        for (key, (page, row)) in entries {
            if *row > 0xFF || *page > 0xFF_FFFF {
                return werr("row address out of range for an index");
            }
            let mut e = key.clone();
            e.extend_from_slice(&page.to_be_bytes()[1..]);
            e.push(*row as u8);
            if !packer.fits(&e) {
                level.push(packer.take());
            }
            packer.push(e);
        }
        level.push(packer.take());
        // Each level: (page number, entries, subtree's largest leaf entry, tail).
        let mut ids: Vec<u32> = level.iter().map(|_| self.alloc()).collect();
        for (i, group) in level.iter().enumerate() {
            let prev = if i > 0 { ids[i - 1] } else { 0 };
            let next = ids.get(i + 1).copied().unwrap_or(0);
            self.pages[ids[i] as usize] = index_page(PAGE_LEAF, tdef, prev, next, 0, group)?;
        }
        all.extend(&ids);
        let mut maxima: Vec<Vec<u8>> = level.iter().map(|g| g.last().cloned().unwrap_or_default()).collect();
        while ids.len() > 1 {
            // Node entry for a child: its subtree's largest entry + child page.
            let child_entries: Vec<Vec<u8>> = ids
                .iter()
                .zip(&maxima)
                .map(|(&child, max)| {
                    let mut e = max.clone();
                    e.extend_from_slice(&child.to_be_bytes());
                    e
                })
                .collect();
            // Group children into node pages: every child but the last of a
            // group is listed; the last becomes the page's tail.
            let mut groups: Vec<std::ops::Range<usize>> = Vec::new();
            let mut start = 0;
            let mut packer = Packer::default();
            for (k, entry) in child_entries.iter().enumerate() {
                if k + 1 == ids.len() {
                    groups.push(start..k + 1);
                } else if !packer.fits(entry) {
                    // Child k cannot be listed: it closes this page as its tail.
                    groups.push(start..k + 1);
                    start = k + 1;
                    packer.take();
                } else {
                    packer.push(entry.clone());
                }
            }
            // Avoid a last page holding only a tail: take the previous page's tail.
            if groups.len() >= 2 && groups[groups.len() - 1].len() == 1 && groups[groups.len() - 2].len() >= 2 {
                let n = groups.len();
                groups[n - 2].end -= 1;
                groups[n - 1].start -= 1;
            }
            let nodes: Vec<(Vec<Vec<u8>>, u32, Vec<u8>)> = groups
                .iter()
                .map(|g| {
                    let listed = child_entries[g.start..g.end - 1].to_vec();
                    (listed, ids[g.end - 1], maxima[g.end - 1].clone())
                })
                .collect();
            let new_ids: Vec<u32> = nodes.iter().map(|_| self.alloc()).collect();
            for (i, (group, tail, _)) in nodes.iter().enumerate() {
                let prev = if i > 0 { new_ids[i - 1] } else { 0 };
                let next = new_ids.get(i + 1).copied().unwrap_or(0);
                self.pages[new_ids[i] as usize] = index_page(PAGE_NODE, tdef, prev, next, *tail, group)?;
            }
            all.extend(&new_ids);
            maxima = nodes.into_iter().map(|(_, _, m)| m).collect();
            ids = new_ids;
        }
        Ok((ids[0], all))
    }

    // ---- rows ----------------------------------------------------------------

    /// Encodes a row in the Jet 4 layout read by `Table::crack`:
    /// `[ncols u16][fixed area][var data][var offsets, last first][nvar u16][null mask]`.
    fn encode_row(&mut self, s: &TableSchema, values: &[Value]) -> std::result::Result<Vec<u8>, String> {
        let cols = &s.columns;
        let ncols = cols.iter().map(|c| c.col_num as usize + 1).max().unwrap_or(0);
        let mut mask = vec![0u8; ncols.div_ceil(8)];
        let set = |mask: &mut Vec<u8>, bit: u16| mask[bit as usize / 8] |= 1 << (bit % 8);

        let fixed_len =
            cols.iter().filter(|c| c.is_fixed() && c.ty != ColumnType::Bool).map(|c| c.fixed_offset as usize + c.size as usize).max().unwrap_or(0);
        let mut row = vec![0u8; 2 + fixed_len];
        row[0..2].copy_from_slice(&(ncols as u16).to_le_bytes());

        // Fixed columns and booleans go in place; variable columns are collected
        // by their var index so that every slot (even empty) gets an offset.
        let nvar = s.num_var_cols as usize;
        let mut by_index: Vec<Option<(&Column, &Value)>> = vec![None; nvar];
        for (c, v) in cols.iter().zip(values) {
            if c.ty == ColumnType::Bool {
                if v.as_bool() {
                    set(&mut mask, c.col_num);
                }
            } else if c.is_fixed() {
                if !v.is_null() {
                    let b = self.encode_value(c, v)?;
                    let start = 2 + c.fixed_offset as usize;
                    let n = b.len().min(c.size as usize);
                    row[start..start + n].copy_from_slice(&b[..n]);
                    set(&mut mask, c.col_num);
                }
            } else if (c.var_index as usize) < nvar {
                by_index[c.var_index as usize] = Some((c, v));
            } else {
                return Err(format!("column {} has var index {} beyond {nvar}", c.name, c.var_index));
            }
        }

        let mut offsets = Vec::with_capacity(nvar + 1);
        for slot in by_index {
            offsets.push(row.len());
            if let Some((c, v)) = slot
                && !v.is_null()
            {
                row.extend(self.encode_value(c, v)?);
                set(&mut mask, c.col_num);
            }
        }
        offsets.push(row.len());
        if nvar > 0 {
            for o in offsets.iter().rev() {
                if *o > u16::MAX as usize {
                    return Err("row too large".into());
                }
                row.extend_from_slice(&(*o as u16).to_le_bytes());
            }
            row.extend_from_slice(&(nvar as u16).to_le_bytes());
        }
        row.extend_from_slice(&mask);
        Ok(row)
    }

    /// Encodes a MEMO/OLE payload: a 12-byte header, followed by the data when
    /// inline; otherwise the data goes on a chain of LVAL pages, one row each,
    /// every row starting with the 4-byte pointer to the next.
    fn long_value(&mut self, data: &[u8]) -> std::result::Result<Vec<u8>, String> {
        if data.len() > 0x3FFF_FFFF {
            return Err("long value too large".into());
        }
        let mut b = Vec::with_capacity(12 + data.len().min(INLINE_LIMIT));
        if data.len() <= INLINE_LIMIT {
            b.extend_from_slice(&((data.len() as u32) | 0x8000_0000).to_le_bytes());
            b.extend_from_slice(&[0u8; 8]);
            b.extend_from_slice(data);
            return Ok(b);
        }
        const CHUNK: usize = PAGE_SIZE - DATA_PAGE_HEADER - 2 - 4;
        let chunks: Vec<&[u8]> = data.chunks(CHUNK).collect();
        let ids: Vec<u32> = chunks.iter().map(|_| self.alloc()).collect();
        for (i, chunk) in chunks.iter().enumerate() {
            let next: u32 = ids.get(i + 1).map_or(0, |p| p << 8);
            let mut row = next.to_le_bytes().to_vec();
            row.extend_from_slice(chunk);
            self.pages[ids[i] as usize] = data_page(*b"LVAL", &[row]).0;
        }
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&(ids[0] << 8).to_le_bytes());
        b.extend_from_slice(&[0u8; 4]);
        Ok(b)
    }

    fn encode_value(&mut self, c: &Column, v: &Value) -> std::result::Result<Vec<u8>, String> {
        let int = || v.as_i64().ok_or_else(|| format!("{}: expected an integer, got {v:?}", c.name));
        let float = || v.as_f64().ok_or_else(|| format!("{}: expected a number, got {v:?}", c.name));
        Ok(match c.ty {
            ColumnType::Byte => vec![int()? as u8],
            ColumnType::Int => (int()? as i16).to_le_bytes().to_vec(),
            ColumnType::Long => (int()? as i32).to_le_bytes().to_vec(),
            ColumnType::Money => match v {
                Value::Money(m) => m.to_le_bytes().to_vec(),
                other => ((other.as_f64().ok_or("money expected")? * 10_000.0).round() as i64).to_le_bytes().to_vec(),
            },
            ColumnType::Float => (float()? as f32).to_le_bytes().to_vec(),
            ColumnType::Double | ColumnType::DateTime => float()?.to_le_bytes().to_vec(),
            ColumnType::Guid => match v {
                Value::Guid(g) => g.to_vec(),
                _ => return Err(format!("{}: expected a GUID", c.name)),
            },
            ColumnType::Text => {
                let s = v.as_str().ok_or_else(|| format!("{}: expected text", c.name))?;
                let mut b = utf16(s);
                b.truncate((c.size as usize) & !1);
                b
            }
            ColumnType::Memo => {
                let data = utf16(v.as_str().ok_or_else(|| format!("{}: expected text", c.name))?);
                self.long_value(&data)?
            }
            ColumnType::Ole => {
                let data = v.as_bytes().ok_or_else(|| format!("{}: expected bytes", c.name))?.to_vec();
                self.long_value(&data)?
            }
            ColumnType::Binary | ColumnType::Unknown(_) => v.as_bytes().ok_or_else(|| format!("{}: expected bytes", c.name))?.to_vec(),
            ColumnType::Numeric => match *v {
                Value::Numeric { mantissa, .. } => {
                    let mut b = vec![0u8; 17];
                    if mantissa < 0 {
                        b[0] = 0x80;
                    }
                    let m = mantissa.unsigned_abs();
                    for w in 0..4 {
                        let word = (m >> (32 * (3 - w))) as u32;
                        b[1 + w * 4..5 + w * 4].copy_from_slice(&word.to_le_bytes());
                    }
                    b
                }
                _ => return Err(format!("{}: expected a numeric", c.name)),
            },
            ColumnType::Bool => Vec::new(),
        })
    }

    // ---- output --------------------------------------------------------------

    /// The finished file.
    pub fn to_bytes(&mut self) -> Result<Vec<u8>> {
        self.write_global_map()?;
        let mut out = Vec::with_capacity(self.pages.len() * PAGE_SIZE);
        out.extend_from_slice(&self.raw_header);
        for (n, page) in self.pages.iter().enumerate().skip(1) {
            match &self.codec {
                // RC4 is symmetric: decoding a plain page encrypts it.
                Some(codec) if PageCodec::is_encrypted_page(n as u32) => {
                    let mut p = page.clone();
                    codec.decode(n as u32, &mut p);
                    out.extend_from_slice(&p);
                }
                _ => out.extend_from_slice(page),
            }
        }
        Ok(out)
    }

    /// The written database, opened from the decoded pages (no password
    /// needed); it keeps the file's encryption for later writes.
    pub fn reopen(&mut self) -> Result<Database> {
        let bytes = self.to_bytes()?;
        Database::from_decoded(bytes, &self.pages, self.codec.clone())
    }

    pub fn write(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let bytes = self.to_bytes()?;
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

fn bits(bitmap: &[u8], base: u32, out: &mut BTreeSet<u32>) {
    for (i, &byte) in bitmap.iter().enumerate() {
        if byte == 0 {
            continue;
        }
        for bit in 0..8 {
            if byte & (1 << bit) != 0 {
                out.insert(base + (i * 8 + bit) as u32);
            }
        }
    }
}

fn row_range(page: &[u8], row: u16) -> Result<std::ops::Range<usize>> {
    if page.first() != Some(&0x01) {
        return werr("usage map is not on a data page");
    }
    let n = u16_at(page, 0x0C);
    if row >= n {
        return werr("usage map row out of range");
    }
    let start = (u16_at(page, 0x0E + 2 * row as usize) & 0x1FFF) as usize;
    let end = if row == 0 { PAGE_SIZE } else { (u16_at(page, 0x0E + 2 * (row as usize - 1)) & 0x1FFF) as usize };
    if start > end || end > PAGE_SIZE {
        return werr("usage map row offsets invalid");
    }
    Ok(start..end)
}

/// Builds a data page; rows are stored from the end of the page backwards.
/// `owner` is the owning table's TDEF page, or `b"LVAL"` for long values.
/// Returns the page and its free space.
fn data_page(owner: [u8; 4], rows: &[Vec<u8>]) -> (Vec<u8>, usize) {
    let mut p = vec![0u8; PAGE_SIZE];
    p[0] = 0x01;
    p[1] = 0x01;
    p[4..8].copy_from_slice(&owner);
    p[12..14].copy_from_slice(&(rows.len() as u16).to_le_bytes());
    let mut end = PAGE_SIZE;
    for (i, r) in rows.iter().enumerate() {
        let start = end - r.len();
        p[start..end].copy_from_slice(r);
        let o = 0x0E + 2 * i;
        p[o..o + 2].copy_from_slice(&(start as u16).to_le_bytes());
        end = start;
    }
    let free = end - (DATA_PAGE_HEADER + 2 * rows.len());
    p[2..4].copy_from_slice(&(free as u16).to_le_bytes());
    (p, free)
}

/// Length of the prefix shared by every entry.
fn common_prefix(entries: &[Vec<u8>]) -> usize {
    let Some(first) = entries.first() else { return 0 };
    let mut n = first.len();
    for e in &entries[1..] {
        n = n.min(lcp(first, e));
    }
    n
}

fn lcp(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// Fills an index page, tracking the shared prefix as entries are added.
#[derive(Default)]
struct Packer {
    entries: Vec<Vec<u8>>,
    total: usize,
    prefix: usize,
}

impl Packer {
    /// Room kept free on each page, as Jet does.
    const LIMIT: usize = PAGE_SIZE - ENTRIES_START - 16;

    fn fits(&self, e: &[u8]) -> bool {
        let Some(first) = self.entries.first() else { return e.len() <= Self::LIMIT };
        let prefix = self.prefix.min(lcp(first, e));
        self.total + e.len() - prefix * self.entries.len() <= Self::LIMIT
    }

    fn push(&mut self, e: Vec<u8>) {
        self.prefix = match self.entries.first() {
            None => e.len(),
            Some(first) => self.prefix.min(lcp(first, &e)),
        };
        self.total += e.len();
        self.entries.push(e);
    }

    fn take(&mut self) -> Vec<Vec<u8>> {
        self.total = 0;
        self.prefix = 0;
        std::mem::take(&mut self.entries)
    }
}

/// Builds an index page holding `entries` (full bytes, pointers included).
fn index_page(kind: u8, tdef: u32, prev: u32, next: u32, tail: u32, entries: &[Vec<u8>]) -> Result<Vec<u8>> {
    let mut p = vec![0u8; PAGE_SIZE];
    p[0] = kind;
    p[1] = 0x01;
    p[4..8].copy_from_slice(&tdef.to_le_bytes());
    p[OFFSET_PREV..OFFSET_PREV + 4].copy_from_slice(&prev.to_le_bytes());
    p[OFFSET_NEXT..OFFSET_NEXT + 4].copy_from_slice(&next.to_le_bytes());
    p[OFFSET_TAIL..OFFSET_TAIL + 4].copy_from_slice(&tail.to_le_bytes());
    let prefix = common_prefix(entries);
    if prefix > u16::MAX as usize {
        return werr("index prefix too long");
    }
    p[OFFSET_PREFIX_LEN..OFFSET_PREFIX_LEN + 2].copy_from_slice(&(prefix as u16).to_le_bytes());
    let mut pos = ENTRIES_START;
    for (i, e) in entries.iter().enumerate() {
        let body = if i == 0 { &e[..] } else { &e[prefix..] };
        if pos + body.len() > PAGE_SIZE {
            return werr("index entries overflow the page");
        }
        p[pos..pos + body.len()].copy_from_slice(body);
        pos += body.len();
        let bit = pos - ENTRIES_START;
        p[OFFSET_MASK + bit / 8] |= 1 << (bit % 8);
    }
    let free = PAGE_SIZE - pos;
    p[2..4].copy_from_slice(&(free as u16).to_le_bytes());
    Ok(p)
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// Values up to this size are stored inside the row.
const INLINE_LIMIT: usize = 256;
