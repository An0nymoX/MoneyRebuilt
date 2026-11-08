//! Shows the shape of an index B-tree: per node entry, the child page and
//! whether the entry equals the child's first or last entry; page fill.
//!
//! `cargo run -p mny-jet --example tree_info -- file TABLE real#`

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let db = mny_jet::Database::open(&a[1], std::env::var("MNY_PASSWORD").ok().as_deref()).expect("open");
    let t = db.table(&a[2]).expect("table");
    let idx = &t.schema().real_indexes[a[3].parse::<usize>().expect("index #")];
    let mut level = vec![idx.root_page];
    let mut depth = 0;
    while !level.is_empty() {
        let mut next = Vec::new();
        let mut sizes = Vec::new();
        for &pg in &level {
            let p = db.page(pg).expect("page");
            let entries = mny_jet::page_entries(p, pg).expect("entries");
            let free = u16::from_le_bytes([p[2], p[3]]);
            let prefix = u16::from_le_bytes([p[24], p[25]]);
            let link = |o: usize| u32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]]);
            sizes.push(format!(
                "p{pg}:{}e free={free} pre={prefix} prev={} next={} tail={} b8={:08x}",
                entries.len(),
                link(12),
                link(16),
                link(20),
                link(8)
            ));
            if p[0] == 0x03 {
                for e in &entries {
                    let c = e.child.expect("child");
                    let cp = db.page(c).expect("child page");
                    let ce = mny_jet::page_entries(cp, c).expect("child entries");
                    let same = |x: &mny_jet::IndexEntry| x.key == e.key && x.page == e.page && x.row == e.row;
                    // Largest entry of the child's subtree: follow tails down to a leaf.
                    let mut sub = c;
                    loop {
                        let sp = db.page(sub).expect("page");
                        if sp[0] == 0x04 {
                            break;
                        }
                        let tail = u32::from_le_bytes([sp[20], sp[21], sp[22], sp[23]]);
                        sub = if tail != 0 { tail } else { mny_jet::page_entries(sp, sub).expect("e").last().and_then(|e| e.child).expect("child") };
                    }
                    let max = mny_jet::page_entries(db.page(sub).expect("p"), sub).expect("e").last().cloned();
                    let tag = if ce.last().is_some_and(same) {
                        "=last"
                    } else if ce.first().is_some_and(same) {
                        "=first"
                    } else if max.as_ref().is_some_and(same) {
                        "=subtree max"
                    } else {
                        "?"
                    };
                    if depth == 0 || next.len() < 3 {
                        println!("  node p{pg} → child p{c} {tag}");
                    }
                    next.push(c);
                }
                let tail = link(20);
                if tail != 0 && !next.contains(&tail) {
                    println!("  node p{pg} tail p{tail} (no entry)");
                    next.push(tail);
                }
            }
        }
        println!("level {depth}: {} pages", level.len());
        for s in sizes.iter().take(4) {
            println!("   {s}");
        }
        level = next;
        depth += 1;
    }
}
