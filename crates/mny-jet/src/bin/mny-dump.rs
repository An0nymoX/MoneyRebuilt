//! Developer tool: inspect a Jet/MSISAM (.mny) file.
//!
//! ```text
//! mny-dump FILE info
//! mny-dump FILE tables [--all]
//! mny-dump FILE schema TABLE
//! mny-dump FILE rows TABLE [--limit N]
//! mny-dump FILE csv TABLE
//! ```
//! Password: set `MNY_PASSWORD`, or pass `--password-stdin` and type it.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use mny_jet::{Database, Value};

fn usage() -> ExitCode {
    eprintln!(
        "usage: mny-dump FILE (info | tables [--all] | schema TABLE | rows TABLE [--limit N] | csv TABLE)\n\
         password: env MNY_PASSWORD or --password-stdin"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let pw_stdin = take_flag(&mut args, "--password-stdin");
    let all = take_flag(&mut args, "--all");
    let limit = take_opt(&mut args, "--limit").and_then(|v| v.parse::<usize>().ok());
    if args.len() < 2 {
        return usage();
    }
    let password = if pw_stdin {
        eprint!("password: ");
        let mut line = String::new();
        let _ = io::stdin().lock().read_line(&mut line);
        Some(line.trim_end_matches(['\r', '\n']).to_string())
    } else {
        std::env::var("MNY_PASSWORD").ok()
    };

    let path = &args[0];
    if args[1] == "info" {
        return match Database::probe(path) {
            Ok(h) => {
                println!("engine: {:?}\npages: {}\nneeds password: {}", h.engine, h.page_count, h.needs_password);
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        };
    }

    let t0 = std::time::Instant::now();
    let db = match Database::open(path, password.as_deref()) {
        Ok(db) => db,
        Err(e) => return fail(e),
    };
    eprintln!("opened in {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0);

    let out = io::stdout();
    let mut out = io::BufWriter::new(out.lock());
    let res: mny_jet::Result<()> = (|| {
        match (args[1].as_str(), args.get(2)) {
            ("tables", _) => {
                for e in db.catalog() {
                    if !all && e.is_system() {
                        continue;
                    }
                    let t = db.table(&e.name)?;
                    let n = t.rows(&db)?.len();
                    writeln!(out, "{:<36} {:>7} rows  {:>3} cols  (tdef p{})", e.name, n, t.columns().len(), e.tdef_page).ok();
                }
            }
            ("schema", Some(name)) => {
                let t = db.table(name)?;
                for c in t.columns() {
                    writeln!(
                        out,
                        "{:>3}  {:<28} {:<9} size={:<4} {} sort={:#06x}/{}",
                        c.col_num,
                        c.name,
                        c.ty.name(),
                        c.size,
                        if c.is_fixed() { "fixed" } else { "var" },
                        c.sort_order,
                        c.sort_version
                    )
                    .ok();
                }
            }
            ("page", Some(n)) => {
                // Hex dump of one decoded page.
                let n: u32 = n.parse().unwrap_or(0);
                let p = db.page(n)?;
                for (i, chunk) in p.chunks(32).enumerate() {
                    if chunk.iter().all(|&b| b == 0) {
                        continue;
                    }
                    let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
                    writeln!(out, "{:04x}: {}", i * 32, hex.join(" ")).ok();
                }
            }
            ("indexes", name) => {
                // Every index of one table, or of all user tables.
                let names: Vec<String> = match name {
                    Some(n) => vec![n.clone()],
                    None => db.catalog().iter().filter(|e| all || !e.is_system()).map(|e| e.name.clone()).collect(),
                };
                for n in names {
                    let t = db.table(&n)?;
                    let s = t.schema();
                    for (ri, r) in s.real_indexes.iter().enumerate() {
                        let cols: Vec<String> = r
                            .columns
                            .iter()
                            .map(|(num, asc)| {
                                let c = t.columns().iter().find(|c| c.col_num == *num);
                                format!(
                                    "{}:{}{}",
                                    c.map_or("?", |c| c.name.as_str()),
                                    c.map_or("?", |c| c.ty.name()),
                                    if *asc { "" } else { " desc" }
                                )
                            })
                            .collect();
                        let logical: Vec<String> =
                            s.indexes.iter().filter(|l| l.real as usize == ri).map(|l| format!("{}(kind {})", l.name, l.kind)).collect();
                        writeln!(
                            out,
                            "{:<14} real#{ri} root=p{} flags={:#04x} entries={} map=({},{})  [{}]  {}",
                            s.name,
                            r.root_page,
                            r.flags,
                            r.row_count,
                            r.usage_map.0,
                            r.usage_map.1,
                            cols.join(", "),
                            logical.join(" ")
                        )
                        .ok();
                    }
                }
            }
            ("rows", Some(name)) => {
                let t = db.table(name)?;
                for (i, row) in t.rows(&db)?.iter().enumerate() {
                    if limit.is_some_and(|l| i >= l) {
                        break;
                    }
                    let parts: Vec<String> = t
                        .columns()
                        .iter()
                        .zip(row.values())
                        .filter(|(_, v)| !matches!(v, Value::Null | Value::Bool(false)))
                        .map(|(c, v)| format!("{}={}", c.name, v))
                        .collect();
                    writeln!(out, "{}", parts.join("  ")).ok();
                }
            }
            ("csv", Some(name)) => {
                let t = db.table(name)?;
                let header: Vec<String> = t.columns().iter().map(|c| csv_field(&c.name)).collect();
                writeln!(out, "{}", header.join(",")).ok();
                for row in t.rows(&db)? {
                    let f: Vec<String> = row.values().iter().map(|v| csv_field(&v.to_string())).collect();
                    writeln!(out, "{}", f.join(",")).ok();
                }
            }
            _ => {
                usage();
            }
        }
        Ok(())
    })();
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

fn fail(e: mny_jet::Error) -> ExitCode {
    eprintln!("error: {e}");
    ExitCode::FAILURE
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    if let Some(i) = args.iter().position(|a| a == flag) {
        args.remove(i);
        true
    } else {
        false
    }
}

fn take_opt(args: &mut Vec<String>, flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}
