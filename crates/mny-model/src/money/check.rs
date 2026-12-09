//! The read-back check: after a save, the file is read again and must hold
//! what was meant to be saved.

use crate::Book;

/// A value the read-back check leaves out, and why. `field` and `reason`
/// are there for the reader of [`NOT_COMPARED`].
#[allow(dead_code)]
struct NotCompared {
    /// Entity and field, as named in a mismatch message.
    field: &'static str,
    /// Why it legitimately differs after a round trip.
    reason: &'static str,
    /// Resets it on both sides before comparing.
    clear: fn(&mut Book),
}

/// Everything the read-back check does not compare. Any other field of the
/// book, including one added later, is compared.
const NOT_COMPARED: &[NotCompared] =
    &[NotCompared { field: "skipped", reason: "only kept in memory: the count of lines skipped while loading", clear: |b| b.skipped = 0 }];

/// Compares what was meant to be saved with what was read back: the whole
/// book, entity by entity, after trimming text (the saver trims it) and
/// leaving out [`NOT_COMPARED`]. The error names the first difference.
pub(super) fn compare(want: &Book, got: &Book) -> Result<(), String> {
    match first_difference("", &snapshot(want)?, &snapshot(got)?) {
        Some(diff) => Err(diff),
        None => Ok(()),
    }
}

/// The book as compared: exclusions cleared, the saver's own normalizations
/// applied, lists without ids in a stable order, text trimmed.
fn snapshot(book: &Book) -> Result<serde_json::Value, String> {
    let mut b = book.clone();
    for x in NOT_COMPARED {
        (x.clear)(&mut b);
    }
    // The saver writes the file's default currency for an account without one.
    for a in &mut b.accounts {
        a.currency = a.currency.or(b.info.default_currency);
    }
    for prices in b.prices.values_mut() {
        prices.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)));
        prices.dedup_by_key(|p| p.0);
    }
    b.prices.retain(|_, p| !p.is_empty());
    for budget in &mut b.budgets {
        // Items have no id: Money keeps them by (category, name).
        budget.items.sort_by(|x, y| (x.category, x.name.trim()).cmp(&(y.category, y.name.trim())));
    }
    let mut v = serde_json::to_value(&b).map_err(|e| format!("cannot compare: {e}"))?;
    trim_text(&mut v);
    Ok(v)
}

fn trim_text(v: &mut serde_json::Value) {
    use serde_json::Value as J;
    match v {
        J::String(s) => *s = s.trim().to_string(),
        J::Array(items) => items.iter_mut().for_each(trim_text),
        J::Object(fields) => fields.values_mut().for_each(trim_text),
        _ => {}
    }
}

/// The first difference between two snapshots, as `path: expected …, read …`.
/// Entities (objects with an `id`) are matched by id, so the path names the
/// entity: `accounts[id 5].credit_limit`.
fn first_difference(path: &str, want: &serde_json::Value, got: &serde_json::Value) -> Option<String> {
    use serde_json::Value as J;
    let at = |key: &str| if path.is_empty() { key.to_string() } else { format!("{path}.{key}") };
    match (want, got) {
        (J::Object(w), J::Object(g)) => {
            let null = J::Null;
            let mut keys: Vec<&String> = w.keys().chain(g.keys()).collect();
            keys.sort();
            keys.dedup();
            keys.into_iter().find_map(|k| first_difference(&at(k), w.get(k).unwrap_or(&null), g.get(k).unwrap_or(&null)))
        }
        (J::Array(w), J::Array(g)) if is_entity_list(w) && is_entity_list(g) => {
            let id = |e: &J| e.get("id").cloned().unwrap_or_default();
            for e in w {
                match g.iter().find(|x| id(x) == id(e)) {
                    Some(x) => {
                        if let Some(d) = first_difference(&format!("{path}[id {}]", id(e)), e, x) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}[id {}]: expected {e}, not read back", id(e))),
                }
            }
            g.iter().find(|x| !w.iter().any(|e| id(e) == id(x))).map(|x| format!("{path}[id {}]: not expected, read {x}", id(x)))
        }
        (J::Array(w), J::Array(g)) if w.len() == g.len() => {
            w.iter().zip(g).enumerate().find_map(|(i, (a, b))| first_difference(&format!("{path}[{i}]"), a, b))
        }
        (J::Array(w), J::Array(g)) => Some(format!("{path}: expected {} items, read {}: expected {want}, read {got}", w.len(), g.len())),
        _ if want == got => None,
        _ => Some(format!("{path}: expected {want}, read {got}")),
    }
}

fn is_entity_list(items: &[serde_json::Value]) -> bool {
    !items.is_empty() && items.iter().all(|e| e.get("id").is_some())
}
