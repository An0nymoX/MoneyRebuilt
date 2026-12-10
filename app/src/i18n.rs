//! Interface language.
//!
//! The English text in the code is the key. [`t`] translates fixed strings;
//! [`tr_dyn`] (and the [`trf!`] macro, a drop-in for `format!`) translates
//! finished text by matching it against patterns where `{}` stands for any
//! text, e.g. `{} of {} transactions` → `{} sur {} opérations`; `{2}` in a
//! translation picks a captured part by position.
//!
//! Translations live in `i18n_fr.txt`: one `English => French` pair per line.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Lang {
    En,
    Fr,
}

impl Lang {
    pub fn label(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Fr => "Français",
        }
    }

    /// The language of the system, French or else English. `MR_LANG` (en, fr) overrides it.
    pub fn from_system() -> Lang {
        // Developer and test override: MR_LANG=en|fr.
        match std::env::var("MR_LANG").as_deref() {
            Ok("en") => return Lang::En,
            Ok("fr") => return Lang::Fr,
            _ => {}
        }
        match sys_locale::get_locale() {
            Some(l) if l.to_lowercase().starts_with("fr") => Lang::Fr,
            _ => Lang::En,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(l: Lang) {
    LANG.store(if l == Lang::Fr { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 { Lang::Fr } else { Lang::En }
}

struct Dict {
    exact: HashMap<&'static str, &'static str>,
    /// (literal parts between `{}`, translation), most specific first.
    patterns: Vec<(Vec<&'static str>, &'static str)>,
}

static FR_TEXT: &str = include_str!("i18n_fr.txt");

fn fr() -> &'static Dict {
    static D: OnceLock<Dict> = OnceLock::new();
    D.get_or_init(|| {
        let mut exact = HashMap::new();
        let mut patterns = Vec::new();
        for line in FR_TEXT.lines() {
            let Some((en, fr)) = line.split_once(" => ") else { continue };
            if en.is_empty() || en.starts_with('#') {
                continue;
            }
            if en.contains("{}") {
                patterns.push((en.split("{}").collect::<Vec<_>>(), fr));
            } else {
                exact.insert(en, fr);
            }
        }
        // Longer literal text first, so specific patterns win.
        patterns.sort_by_key(|(parts, _)| std::cmp::Reverse(parts.iter().map(|p| p.len()).sum::<usize>()));
        Dict { exact, patterns }
    })
}

/// Translates a fixed string.
pub fn t(s: &'static str) -> &'static str {
    if lang() == Lang::En {
        return s;
    }
    fr().exact.get(s).copied().unwrap_or(s)
}

/// Splits `s` along a pattern's literal parts; returns the captured parts.
fn capture<'a>(parts: &[&str], s: &'a str) -> Option<Vec<&'a str>> {
    let (first, rest) = parts.split_first()?;
    let mut tail = s.strip_prefix(first)?;
    let mut caps = Vec::new();
    for (i, lit) in rest.iter().enumerate() {
        if i + 1 == rest.len() {
            // Last part: must end the string.
            let cap = tail.strip_suffix(lit)?;
            caps.push(cap);
            tail = "";
        } else {
            if lit.is_empty() {
                return None;
            }
            let at = tail.find(lit)?;
            caps.push(&tail[..at]);
            tail = &tail[at + lit.len()..];
        }
    }
    tail.is_empty().then_some(caps)
}

fn fill(template: &str, caps: &[&str]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = 0;
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) => {
                let inner = &after[..j];
                let idx = if inner.is_empty() {
                    next += 1;
                    next - 1
                } else {
                    inner.parse::<usize>().map(|n| n.saturating_sub(1)).unwrap_or(next)
                };
                out.push_str(caps.get(idx).copied().unwrap_or(""));
                rest = &after[j + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Translates finished text (from `format!`, or an error message).
pub fn tr_dyn(s: &str) -> String {
    if lang() == Lang::En {
        return s.to_string();
    }
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(s).cloned()) {
        return hit;
    }
    let d = fr();
    let out = match d.exact.get(s) {
        Some(x) => x.to_string(),
        None => d
            .patterns
            .iter()
            .find_map(|(parts, fr)| {
                capture(parts, s).map(|caps| {
                    // Captured parts that are themselves known texts are translated too.
                    let caps: Vec<&str> = caps.iter().map(|c| d.exact.get(c).copied().unwrap_or(c)).collect();
                    fill(fr, &caps)
                })
            })
            .unwrap_or_else(|| s.to_string()),
    };
    if let Ok(mut c) = cache.lock() {
        if c.len() > 20_000 {
            c.clear();
        }
        c.insert(s.to_string(), out.clone());
    }
    out
}

/// `format!`, then translated.
#[macro_export]
macro_rules! trf {
    ($($arg:tt)*) => {
        $crate::i18n::tr_dyn(&format!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `t("…")` literal and `trf!("…")` template of the interface has
    /// a French entry (templates without words of their own excepted).
    #[test]
    fn every_interface_string_is_translated() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        files.extend(std::fs::read_dir(dir.join("views")).unwrap().map(|e| e.unwrap().path()));
        let d = fr();
        let known_pattern = |p: &str| d.patterns.iter().any(|(parts, _)| parts.join("{}") == p);
        let mut missing = Vec::new();
        for f in files.iter().filter(|f| f.extension().is_some_and(|e| e == "rs")) {
            let src = std::fs::read_to_string(f).unwrap();
            for (marker, template) in [("crate::i18n::t(\"", false), ("crate::trf!(\"", true)] {
                for chunk in src.split(marker).skip(1) {
                    let Some(end) = chunk.find("\"") else { continue };
                    let raw = chunk[..end].replace("\\'", "'");
                    if template {
                        // Normalize placeholders to {}.
                        let mut norm = String::new();
                        let mut depth = 0;
                        for c in raw.chars() {
                            match c {
                                '{' => {
                                    depth += 1;
                                    if depth == 1 {
                                        norm.push_str("{}");
                                    }
                                }
                                '}' => depth -= 1,
                                _ if depth == 0 => norm.push(c),
                                _ => {}
                            }
                        }
                        let words = norm.replace("{}", "").chars().filter(|c| c.is_alphabetic()).count();
                        if words > 1
                            && !norm.contains("\\n")
                            && norm != "transfer virement {}"
                            && !known_pattern(&norm)
                            && !d.exact.contains_key(norm.as_str())
                        {
                            missing.push(norm);
                        }
                    } else if !d.exact.contains_key(raw.as_str()) && raw != "R" && raw != "MoneyRebuilt" {
                        missing.push(raw);
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "{} strings without French: {missing:#?}", missing.len());
    }

    #[test]
    fn patterns_capture_and_reorder() {
        assert_eq!(capture(&["", " of ", " transactions"], "12 of 300 transactions"), Some(vec!["12", "300"]));
        assert_eq!(fill("{} sur {} opérations", &["12", "300"]), "12 sur 300 opérations");
        assert_eq!(fill("{2} : {1}", &["a", "b"]), "b : a");
        assert_eq!(capture(&["Undo ", " (Ctrl+Z)"], "Undo new transaction (Ctrl+Z)"), Some(vec!["new transaction"]));
        assert_eq!(capture(&["Undo ", ""], "Redo x"), None);
    }

    #[test]
    fn reconciled_refusals_are_translated() {
        // Shown capitalized, as `Doc::apply` does.
        let d = fr();
        for e in [mny_model::edit::EditError::Reconciled, mny_model::edit::EditError::NeedsReconciliation] {
            let msg = e.to_string();
            let shown = format!("{}{}", msg[..1].to_uppercase(), &msg[1..]);
            assert!(d.exact.contains_key(shown.as_str()), "no French for {shown:?}");
        }
    }
}
