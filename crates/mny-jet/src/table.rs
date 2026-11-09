//! Table definitions (TDEF pages) and row decoding.

use std::collections::HashMap;
use std::sync::Arc;

use crate::database::{Database, PAGE_SIZE, u16_at, u32_at};
use crate::error::{Result, corrupt};
use crate::value::{ColumnType, Value, decode_fixed, decode_text};

const COL_ENTRY_SIZE: usize = 25;
/// Per physical index: 4 unknown bytes, the entry count, 4 unknown bytes.
const REAL_INDEX_ENTRY_SIZE: usize = 12;
/// Physical index definition: 4 unknown bytes, 10 × (column u16, flags u8:
/// 0x01 = ascending), usage map pointer, root page, 4 unknown bytes, flags,
/// 5 unknown bytes.
const REAL_INDEX_DEF_SIZE: usize = 52;
/// Logical index definition.
const LOGICAL_INDEX_DEF_SIZE: usize = 28;

/// A column definition.
#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub ty: ColumnType,
    /// Position in the row's null mask (and logical column number).
    pub col_num: u16,
    /// Index into the row's variable-length offset table.
    pub var_index: u16,
    /// Byte offset within the fixed-length area (after the 2-byte column count).
    pub fixed_offset: u16,
    pub size: u16,
    pub flags: u8,
    pub precision: u8,
    pub scale: u8,
    /// Text columns: collation LCID (bytes 11–12 of the definition, where
    /// numeric columns keep precision and scale) and its version.
    pub sort_order: u16,
    pub sort_version: u8,
}

impl Column {
    pub fn is_fixed(&self) -> bool {
        self.flags & 0x01 != 0
    }
}

/// Index entries: (key, (data page, row)), in index order.
pub type IndexKeys = Vec<(Vec<u8>, (u32, u16))>;

/// A physical ("real") index: the B-tree shared by one or more logical
/// indexes with the same columns.
#[derive(Debug, Clone)]
pub struct RealIndex {
    /// Indexed columns: (`col_num`, ascending).
    pub columns: Vec<(u16, bool)>,
    /// Usage map of the index's pages (row, page).
    pub usage_map: (u16, u32),
    /// Root page of the B-tree.
    pub root_page: u32,
    /// 0x01 unique, 0x02 ignore nulls, 0x08 required.
    pub flags: u8,
    /// Entry count recorded in the definition.
    pub row_count: u32,
    /// Offset of the definition in the (concatenated) TDEF.
    pub(crate) def_offset: usize,
}

/// A named index as seen by applications.
#[derive(Debug, Clone)]
pub struct LogicalIndex {
    pub name: String,
    pub number: u32,
    /// Position in [`TableSchema::real_indexes`].
    pub real: u32,
    /// 1 = primary key, 2 = foreign key reference, 0 = plain.
    pub kind: u8,
}

#[derive(Debug)]
pub struct TableSchema {
    pub name: String,
    pub tdef_page: u32,
    /// Row count recorded in the definition (may lag deletions).
    pub row_count: u32,
    pub columns: Vec<Column>,
    pub real_indexes: Vec<RealIndex>,
    pub indexes: Vec<LogicalIndex>,
    pub(crate) num_var_cols: u16,
    pub(crate) usage_map: (u16, u32),
    /// Pages of the table with free space (row, page).
    pub(crate) free_map: (u16, u32),
    by_name: HashMap<String, usize>,
}

/// A table definition, cheap to clone.
#[derive(Debug, Clone)]
pub struct Table {
    schema: Arc<TableSchema>,
}

/// A decoded row. Values are in `schema().columns` order.
#[derive(Debug, Clone)]
pub struct Row {
    schema: Arc<TableSchema>,
    values: Vec<Value>,
}

static NULL: Value = Value::Null;

impl Row {
    /// Value of the named column (case-insensitive); `Null` if absent.
    pub fn get(&self, column: &str) -> &Value {
        self.schema.by_name.get(&column.to_lowercase()).map_or(&NULL, |&i| &self.values[i])
    }

    /// Value by column index (from [`Table::col`]); `Null` if `None`.
    pub fn at(&self, idx: Option<usize>) -> &Value {
        idx.and_then(|i| self.values.get(i)).unwrap_or(&NULL)
    }

    pub fn values(&self) -> &[Value] {
        &self.values
    }

    pub fn schema(&self) -> &TableSchema {
        &self.schema
    }
}

impl Table {
    pub fn schema(&self) -> &TableSchema {
        &self.schema
    }

    pub fn name(&self) -> &str {
        &self.schema.name
    }

    pub fn columns(&self) -> &[Column] {
        &self.schema.columns
    }

    /// Index of a column by case-insensitive name.
    pub fn col(&self, name: &str) -> Option<usize> {
        self.schema.by_name.get(&name.to_lowercase()).copied()
    }

    pub(crate) fn load(db: &Database, name: &str, tdef_page: u32) -> Result<Table> {
        let def = read_tdef_chain(db, tdef_page)?;
        let need = |n: usize| -> Result<()> { if def.len() < n { corrupt(tdef_page, "table definition truncated") } else { Ok(()) } };
        need(63)?;
        let row_count = u32_at(&def, 16);
        let num_var_cols = u16_at(&def, 43);
        let num_cols = u16_at(&def, 45) as usize;
        let num_idx = u32_at(&def, 47) as usize;
        let num_real_idx = u32_at(&def, 51) as usize;
        let usage_map = (def[55] as u16, u32::from_le_bytes([def[56], def[57], def[58], 0]));
        let free_map = (def[59] as u16, u32::from_le_bytes([def[60], def[61], def[62], 0]));
        if num_idx > 1000 || num_real_idx > 1000 {
            return corrupt(tdef_page, "implausible index count");
        }
        need(63 + num_real_idx * REAL_INDEX_ENTRY_SIZE)?;
        let real_counts: Vec<u32> = (0..num_real_idx).map(|i| u32_at(&def, 63 + i * REAL_INDEX_ENTRY_SIZE + 4)).collect();

        let mut off = 63 + num_real_idx * REAL_INDEX_ENTRY_SIZE;
        need(off + num_cols * COL_ENTRY_SIZE)?;
        let mut columns = Vec::with_capacity(num_cols);
        for _ in 0..num_cols {
            let c = &def[off..off + COL_ENTRY_SIZE];
            columns.push(Column {
                name: String::new(),
                ty: ColumnType::from_code(c[0]),
                col_num: u16_at(c, 5),
                var_index: u16_at(c, 7),
                precision: c[11],
                scale: c[12],
                flags: c[15],
                fixed_offset: u16_at(c, 21),
                size: u16_at(c, 23),
                sort_order: u16_at(c, 11),
                sort_version: c[13],
            });
            off += COL_ENTRY_SIZE;
        }
        for col in &mut columns {
            need(off + 2)?;
            let len = u16_at(&def, off) as usize;
            off += 2;
            need(off + len)?;
            col.name = decode_text(&def[off..off + len]);
            off += len;
        }
        columns.sort_by_key(|c| c.col_num);
        let by_name = columns.iter().enumerate().map(|(i, c)| (c.name.to_lowercase(), i)).collect();

        // Physical index definitions.
        let mut real_indexes = Vec::with_capacity(num_real_idx);
        for count in &real_counts {
            need(off + REAL_INDEX_DEF_SIZE)?;
            let d = &def[off..off + REAL_INDEX_DEF_SIZE];
            let mut cols = Vec::new();
            for k in 0..10 {
                let col = u16_at(d, 4 + k * 3);
                if col != 0xFFFF {
                    cols.push((col, d[4 + k * 3 + 2] & 0x01 != 0));
                }
            }
            real_indexes.push(RealIndex {
                columns: cols,
                usage_map: (d[34] as u16, u32::from_le_bytes([d[35], d[36], d[37], 0])),
                root_page: u32_at(d, 38),
                flags: d[46],
                row_count: *count,
                def_offset: off,
            });
            off += REAL_INDEX_DEF_SIZE;
        }
        // Logical index definitions, then their names.
        let mut indexes = Vec::with_capacity(num_idx);
        for _ in 0..num_idx {
            need(off + LOGICAL_INDEX_DEF_SIZE)?;
            let d = &def[off..off + LOGICAL_INDEX_DEF_SIZE];
            indexes.push(LogicalIndex { name: String::new(), number: u32_at(d, 4), real: u32_at(d, 8), kind: d[23] });
            off += LOGICAL_INDEX_DEF_SIZE;
        }
        for idx in &mut indexes {
            need(off + 2)?;
            let len = u16_at(&def, off) as usize;
            off += 2;
            need(off + len)?;
            idx.name = decode_text(&def[off..off + len]);
            off += len;
        }

        Ok(Table {
            schema: Arc::new(TableSchema {
                name: name.to_string(),
                tdef_page,
                row_count,
                columns,
                real_indexes,
                indexes,
                num_var_cols,
                usage_map,
                free_map,
                by_name,
            }),
        })
    }

    /// Pages owned by this table, from its usage map.
    pub fn data_pages(&self, db: &Database) -> Result<Vec<u32>> {
        let (row, page) = self.schema.usage_map;
        let map = db.row_slot(page, row)?.bytes;
        let mut pages = Vec::new();
        match map.first() {
            Some(0) if map.len() >= 5 => {
                // Inline bitmap: start page + bits.
                let start = u32_at(map, 1);
                push_bits(&map[5..], start, &mut pages);
            }
            Some(1) => {
                // Reference map: list of bitmap pages, each covering (PAGE_SIZE-4)*8 pages.
                let per = ((PAGE_SIZE - 4) * 8) as u32;
                for (k, chunk) in map[1..].chunks_exact(4).enumerate() {
                    let mp = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    if mp == 0 {
                        continue;
                    }
                    let bp = db.page(mp)?;
                    if bp[0] != 0x05 {
                        return corrupt(mp, "expected a usage-bitmap page");
                    }
                    push_bits(&bp[4..], k as u32 * per, &mut pages);
                }
            }
            _ => return corrupt(page, "unknown usage map type"),
        }
        pages.retain(|&p| p > 0 && p < db.page_count());
        Ok(pages)
    }

    /// The entries an index should hold for `rows` (with their positions),
    /// in index order: (key, (page, row)). `None` if a key cannot be encoded.
    pub fn index_entries(&self, idx: &RealIndex, rows: &[((u32, u16), Row)]) -> Option<IndexKeys> {
        self.index_entries_of(idx, rows.iter().map(|(pos, r)| (*pos, r.values.as_slice())))
    }

    /// Like [`Table::index_entries`], from rows of values in column order.
    pub fn index_entries_of<'a>(&self, idx: &RealIndex, rows: impl IntoIterator<Item = ((u32, u16), &'a [Value])>) -> Option<IndexKeys> {
        let cols: Vec<(usize, ColumnType, bool)> = idx
            .columns
            .iter()
            .map(|(num, asc)| {
                let i = self.schema.columns.iter().position(|c| c.col_num == *num)?;
                Some((i, self.schema.columns[i].ty, *asc))
            })
            .collect::<Option<_>>()?;
        let ignore_nulls = idx.flags & 0x02 != 0;
        let mut out = Vec::new();
        for (pos, values) in rows {
            if ignore_nulls && cols.iter().all(|(i, ty, _)| *ty != ColumnType::Bool && values[*i].is_null()) {
                continue;
            }
            let mut key = Vec::new();
            for (i, ty, asc) in &cols {
                crate::index::encode_key_part(&mut key, *ty, &values[*i], *asc)?;
            }
            out.push((key, pos));
        }
        out.sort();
        Some(out)
    }

    /// Reads every live row.
    pub fn rows(&self, db: &Database) -> Result<Vec<Row>> {
        Ok(self.rows_with_pos(db)?.into_iter().map(|(_, r)| r).collect())
    }

    /// Reads every live row with its position (data page, row number), the
    /// address index entries point at.
    pub fn rows_with_pos(&self, db: &Database) -> Result<Vec<((u32, u16), Row)>> {
        let s = &self.schema;
        // The stored count is only a hint: a damaged file must not make us
        // reserve gigabytes up front.
        let mut out = Vec::with_capacity((s.row_count as usize).min(1 << 16));
        for pg in self.data_pages(db)? {
            let p = db.page(pg)?;
            if p[0] != 0x01 || u32_at(p, 4) != s.tdef_page {
                continue;
            }
            for r in 0..u16_at(p, 0x0C) {
                let slot = db.row_slot(pg, r)?;
                if slot.deleted {
                    continue;
                }
                let bytes = if slot.overflow {
                    if slot.bytes.len() < 4 {
                        return corrupt(pg, "short overflow pointer");
                    }
                    db.row_at_pointer(u32_at(slot.bytes, 0))?.bytes
                } else {
                    slot.bytes
                };
                out.push(((pg, r), self.crack(db, pg, bytes)?));
            }
        }
        Ok(out)
    }

    fn crack(&self, db: &Database, pg: u32, r: &[u8]) -> Result<Row> {
        let s = &self.schema;
        if r.len() < 2 {
            return corrupt(pg, "row too short");
        }
        let ncols = u16_at(r, 0) as usize;
        let nb = ncols.div_ceil(8);
        if r.len() < 2 + nb {
            return corrupt(pg, "row shorter than its null mask");
        }
        let null_mask = &r[r.len() - nb..];
        let last = r.len() - 1;

        let mut var_offsets: Vec<usize> = Vec::new();
        let mut nvar = 0usize;
        if s.num_var_cols > 0 {
            let pos = last.checked_sub(nb + 1).filter(|&p| p >= 2);
            let Some(pos) = pos else { return corrupt(pg, "row var-column table missing") };
            nvar = u16_at(r, pos) as usize;
            for i in 0..=nvar {
                let Some(o) = last.checked_sub(nb + 3 + i * 2) else {
                    return corrupt(pg, "row var-column offsets out of bounds");
                };
                var_offsets.push(u16_at(r, o) as usize);
            }
        }
        let nfixed = ncols.saturating_sub(nvar);

        let mut fixed_seen = 0usize;
        let mut values = Vec::with_capacity(s.columns.len());
        for c in &s.columns {
            let bit = c.col_num as usize;
            let present = null_mask.get(bit / 8).is_some_and(|m| m & (1 << (bit % 8)) != 0);
            let fixed_idx = if c.is_fixed() {
                fixed_seen += 1;
                Some(fixed_seen - 1)
            } else {
                None
            };
            let v = if c.ty == ColumnType::Bool {
                Value::Bool(present)
            } else if !present {
                Value::Null
            } else if let Some(idx) = fixed_idx {
                let start = 2 + c.fixed_offset as usize;
                match r.get(start..start + c.size as usize) {
                    Some(b) if idx < nfixed => decode_fixed(c.ty, c.scale, b),
                    _ => Value::Null,
                }
            } else if (c.var_index as usize) < nvar {
                let (a, b) = (var_offsets[c.var_index as usize], var_offsets[c.var_index as usize + 1]);
                match r.get(a..b) {
                    Some(bytes) if c.ty.is_long_value() => read_long_value(db, c.ty, bytes)?,
                    Some(bytes) => decode_fixed(c.ty, c.scale, bytes),
                    None => Value::Null,
                }
            } else {
                Value::Null
            };
            values.push(v);
        }
        Ok(Row { schema: self.schema.clone(), values })
    }
}

fn push_bits(bitmap: &[u8], base: u32, out: &mut Vec<u32>) {
    for (i, &byte) in bitmap.iter().enumerate() {
        if byte == 0 {
            continue;
        }
        for bit in 0..8 {
            if byte & (1 << bit) != 0 {
                out.push(base + (i * 8 + bit) as u32);
            }
        }
    }
}

/// Concatenates a TDEF and its continuation pages (8-byte headers skipped).
fn read_tdef_chain(db: &Database, first: u32) -> Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(PAGE_SIZE);
    let mut pg = first;
    let mut hops = 0;
    while pg != 0 {
        let p = db.page(pg)?;
        if p[0] != 0x02 {
            return corrupt(pg, "expected a table-definition page");
        }
        buf.extend_from_slice(if pg == first { p } else { &p[8..] });
        pg = u32_at(p, 4);
        hops += 1;
        if hops > 1024 {
            return corrupt(first, "table-definition chain loops");
        }
    }
    Ok(buf)
}

/// Reads a MEMO/OLE value from its 12-byte LVAL header.
fn read_long_value(db: &Database, ty: ColumnType, b: &[u8]) -> Result<Value> {
    if b.len() < 12 {
        return Ok(Value::Null);
    }
    let raw = u32_at(b, 0);
    let len = (raw & 0x3FFF_FFFF) as usize;
    let data: Vec<u8> = if raw & 0x8000_0000 != 0 {
        b[12..b.len().min(12 + len)].to_vec()
    } else if raw & 0x4000_0000 != 0 {
        let slot = db.row_at_pointer(u32_at(b, 4))?;
        slot.bytes[..slot.bytes.len().min(len)].to_vec()
    } else {
        let mut ptr = u32_at(b, 4);
        // Grows with the segments actually read; `len` comes from the file.
        let mut buf = Vec::with_capacity(len.min(1 << 20));
        let mut hops = 0;
        while ptr != 0 && buf.len() < len {
            let slot = db.row_at_pointer(ptr)?;
            if slot.bytes.len() < 4 {
                return corrupt(ptr >> 8, "short long-value segment");
            }
            ptr = u32_at(slot.bytes, 0);
            buf.extend_from_slice(&slot.bytes[4..]);
            hops += 1;
            if hops > 100_000 {
                return corrupt(ptr >> 8, "long-value chain loops");
            }
        }
        buf.truncate(len);
        buf
    };
    Ok(match ty {
        ColumnType::Memo => Value::Text(decode_text(&data)),
        _ => Value::Binary(data),
    })
}
