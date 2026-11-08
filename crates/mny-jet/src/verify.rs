//! Structural integrity check of a database: what Jet relies on.

use std::collections::HashMap;

use crate::database::{Database, PAGE_SIZE, u16_at, u32_at};
use crate::error::Result;
use crate::index::{OFFSET_NEXT, OFFSET_PREV, PAGE_LEAF, PAGE_NODE, page_entries, read_index};

impl Database {
    /// Checks every table: its data pages are owned by it, every index holds
    /// exactly the keys computed from the rows (in order, with the right row
    /// pointers), index pages are linked consistently, no page is claimed by
    /// two structures, and pages marked free in the global map are not in
    /// use. Returns the problems found (empty when the file is consistent).
    pub fn verify(&self) -> Result<Vec<String>> {
        self.verify_tables(None)
    }

    /// Like [`Database::verify`], recomputing index keys only for the
    /// tables named in `only` (page ownership is still checked everywhere).
    pub fn verify_tables(&self, only: Option<&[&str]>) -> Result<Vec<String>> {
        let deep = |name: &str| only.is_none_or(|names| names.iter().any(|n| n.eq_ignore_ascii_case(name)));
        let mut problems = Vec::new();
        let mut owner: HashMap<u32, String> = HashMap::new();
        let mut claim = |p: u32, who: String, problems: &mut Vec<String>| {
            if let Some(prev) = owner.insert(p, who.clone()) {
                problems.push(format!("page {p} claimed by {prev} and {who}"));
            }
        };
        for e in self.catalog() {
            let t = self.table(&e.name)?;
            let s = t.schema();
            for p in t.data_pages(self)? {
                let pg = self.page(p)?;
                if pg[0] != 0x01 || u32_at(pg, 4) != s.tdef_page {
                    problems.push(format!("{}: page {p} in its usage map is not one of its data pages", s.name));
                }
                claim(p, format!("{} data", s.name), &mut problems);
            }
            let deep = deep(&s.name);
            let rows = if deep { t.rows_with_pos(self)? } else { Vec::new() };
            for (ri, idx) in s.real_indexes.iter().enumerate() {
                let label = format!("{} index #{ri}", s.name);
                let stored = match read_index(self, idx) {
                    Ok(v) => v,
                    Err(err) => {
                        problems.push(format!("{label}: {err}"));
                        continue;
                    }
                };
                if !deep {
                    // Structure only (below).
                } else {
                    match t.index_entries(idx, &rows) {
                        Some(want) => {
                            let got: Vec<(Vec<u8>, (u32, u16))> = stored.into_iter().map(|e| (e.key, (e.page, e.row as u16))).collect();
                            if got != want {
                                problems.push(format!("{label}: {} entries stored, {} expected, or different keys", got.len(), want.len()));
                            }
                        }
                        None => problems.push(format!("{label}: keys cannot be computed")),
                    }
                }
                // Walk the tree: every page owned by the table, levels linked.
                let mut level = vec![idx.root_page];
                let mut depth = 0;
                while !level.is_empty() && depth < 32 {
                    let mut next = Vec::new();
                    for (i, &p) in level.iter().enumerate() {
                        let pg = self.page(p)?;
                        if !matches!(pg[0], PAGE_LEAF | PAGE_NODE) || u32_at(pg, 4) != s.tdef_page {
                            problems.push(format!("{label}: page {p} is not one of its index pages"));
                            continue;
                        }
                        claim(p, label.clone(), &mut problems);
                        let prev = u32_at(pg, OFFSET_PREV);
                        let nxt = u32_at(pg, OFFSET_NEXT);
                        let want_prev = if i > 0 { level[i - 1] } else { 0 };
                        let want_next = level.get(i + 1).copied().unwrap_or(0);
                        if prev != want_prev || nxt != want_next {
                            problems.push(format!("{label}: page {p} links {prev}/{nxt}, expected {want_prev}/{want_next}"));
                        }
                        let free = u16_at(pg, 2) as usize;
                        if free > PAGE_SIZE {
                            problems.push(format!("{label}: page {p} free space {free}"));
                        }
                        if pg[0] == PAGE_NODE {
                            for en in page_entries(pg, p)? {
                                next.extend(en.child);
                            }
                            let tail = u32_at(pg, 20);
                            if tail != 0 {
                                next.push(tail);
                            }
                        }
                    }
                    level = next;
                    depth += 1;
                }
            }
        }
        // Pages marked free must not be in use.
        let free = self.free_pages()?;
        for p in free {
            if let Some(who) = owner.get(&p) {
                problems.push(format!("page {p} is marked free but belongs to {who}"));
            }
        }
        Ok(problems)
    }

    /// Pages marked free in the global usage map (page 1, row 0).
    pub fn free_pages(&self) -> Result<Vec<u32>> {
        let slot = self.row_slot(1, 0)?;
        let m = slot.bytes;
        let mut out = Vec::new();
        let mut add = |bitmap: &[u8], base: u32| {
            for (i, &b) in bitmap.iter().enumerate() {
                for bit in 0..8 {
                    if b & (1 << bit) != 0 {
                        out.push(base + (i * 8 + bit) as u32);
                    }
                }
            }
        };
        match m.first() {
            Some(0) if m.len() >= 5 => add(&m[5..], u32_at(m, 1)),
            Some(1) => {
                let per = ((PAGE_SIZE - 4) * 8) as u32;
                for (k, c) in m[1..].chunks_exact(4).enumerate() {
                    let bp = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                    if bp != 0 && bp < self.page_count() {
                        let page = self.page(bp)?;
                        add(&page[4..], k as u32 * per);
                    }
                }
            }
            _ => {}
        }
        out.retain(|&p| p < self.page_count());
        Ok(out)
    }
}
