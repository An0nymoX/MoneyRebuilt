//! The category tree: every question about the hierarchy (ancestors,
//! Category path, top category, subtree, roots, display order) and the one
//! rule for finding a category by its Category path.

use std::collections::HashMap;

use crate::search::fold;
use crate::{Amount, Book, Category, CategoryId, CategoryKind, Transaction};

/// Deepest chain walked before giving up on a damaged (cyclic) tree.
const MAX_DEPTH: usize = 16;

/// A category's rolled-up total: its own lines and its subcategories'.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rollup {
    pub total: Amount,
    /// How many lines make up the total.
    pub count: usize,
}

/// Category-bearing lines of a transaction: the splits, or the whole amount.
/// Transfers are not income or expense and are omitted.
pub fn category_lines(t: &Transaction) -> Vec<(Option<CategoryId>, Amount)> {
    lines_with_memo(t).into_iter().map(|(c, a, _)| (c, a)).collect()
}

/// [`category_lines`] with each line's memo (a split line's own, or else
/// the transaction's).
pub(crate) fn lines_with_memo(t: &Transaction) -> Vec<(Option<CategoryId>, Amount, &str)> {
    if t.is_split() {
        t.splits
            .iter()
            .filter(|s| s.transfer.is_none())
            .map(|s| (s.category, s.amount, if s.memo.is_empty() { t.memo.as_str() } else { s.memo.as_str() }))
            .collect()
    } else if t.transfer.is_some() || t.is_investment() {
        Vec::new()
    } else {
        vec![(t.category, t.amount, t.memo.as_str())]
    }
}

impl Book {
    /// The ancestors of a category, nearest first, ending with its income or
    /// expense root. Empty for a root or an unknown category.
    pub fn category_ancestors(&self, id: CategoryId) -> Vec<CategoryId> {
        let mut out = Vec::new();
        let mut cur = self.category(id).and_then(|c| c.parent).and_then(|p| self.category(p));
        while let Some(c) = cur {
            if out.len() > MAX_DEPTH {
                break;
            }
            out.push(c.id);
            cur = c.parent.and_then(|p| self.category(p));
        }
        out
    }

    /// The Category path, "Parent : Child", without the INCOME/EXPENSE root
    /// (a root itself is named as such).
    pub fn category_path(&self, id: CategoryId) -> String {
        let Some(c) = self.category(id) else { return String::new() };
        if c.level == 0 {
            return c.name.clone();
        }
        let ancestors = self.category_ancestors(id);
        let mut parts: Vec<&str> = ancestors.iter().filter_map(|a| self.category(*a)).filter(|a| a.level > 0).map(|a| a.name.as_str()).collect();
        parts.reverse();
        parts.push(c.name.as_str());
        parts.join(" : ")
    }

    /// Top-level (level-1) ancestor of a category, or the category itself
    /// when it is top-level, for roll-up reports. None for a root.
    pub fn top_category(&self, id: CategoryId) -> Option<CategoryId> {
        let c = self.category(id)?;
        if c.level == 1 {
            return Some(id);
        }
        self.category_ancestors(id).into_iter().find(|a| self.category(*a).is_some_and(|a| a.level == 1))
    }

    /// The level-0 root of income or expense categories.
    pub fn category_root(&self, kind: CategoryKind) -> Option<CategoryId> {
        self.categories.iter().find(|c| c.level == 0 && c.kind == kind).map(|c| c.id)
    }

    /// `id` and all its descendants.
    pub fn category_subtree(&self, id: CategoryId) -> Vec<CategoryId> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            let cur = out[i];
            out.extend(self.categories.iter().filter(|c| c.parent == Some(cur) && !out.contains(&c.id)).map(|c| c.id).collect::<Vec<_>>());
            i += 1;
        }
        out
    }

    /// Categories of `kind` (or all) in depth-first order, alphabetical among
    /// siblings, with their depth (0 = top-level category). The income and
    /// expense roots themselves are omitted.
    pub fn category_tree(&self, kind: Option<CategoryKind>) -> Vec<(&Category, usize)> {
        let mut children: HashMap<Option<CategoryId>, Vec<&Category>> = HashMap::new();
        for c in self.categories.iter().filter(|c| c.level > 0 && kind.is_none_or(|k| c.kind == k)) {
            let parent = c.parent.filter(|p| self.category(*p).is_some_and(|pc| pc.level > 0));
            children.entry(parent).or_default().push(c);
        }
        for v in children.values_mut() {
            v.sort_by_key(|c| (c.kind != CategoryKind::Expense, c.name.to_lowercase()));
        }
        let mut out = Vec::with_capacity(self.categories.len());
        let mut stack: Vec<(&Category, usize)> = children.get(&None).map(|v| v.iter().rev().map(|c| (*c, 0)).collect()).unwrap_or_default();
        while let Some((c, depth)) = stack.pop() {
            out.push((c, depth));
            if let Some(kids) = children.get(&Some(c.id)) {
                stack.extend(kids.iter().rev().map(|k| (*k, depth + 1)));
            }
        }
        out
    }

    /// Whether a line counts as income or expense: its category's kind, or,
    /// for an Uncategorised line, income when positive and expense when
    /// negative. (Transfers count as neither: [`Book::category_lines`]
    /// leaves them out.)
    pub fn line_kind(&self, category: Option<CategoryId>, amount: Amount) -> CategoryKind {
        match category.and_then(|c| self.category(c)) {
            Some(c) => c.kind,
            None if amount.is_negative() => CategoryKind::Expense,
            None => CategoryKind::Income,
        }
    }

    /// Totals of `lines` per category, each line added to its own category
    /// and to every ancestor below the income or expense root.
    pub fn roll_up(&self, lines: impl IntoIterator<Item = (CategoryId, Amount)>) -> HashMap<CategoryId, Rollup> {
        let mut out: HashMap<CategoryId, Rollup> = HashMap::new();
        for (c, amount) in lines {
            let Some(cat) = self.category(c) else { continue };
            let below_root = self.category_ancestors(c).into_iter().filter(|a| self.category(*a).is_some_and(|a| a.level > 0));
            for id in std::iter::once(cat.id).filter(|_| cat.level > 0).chain(below_root) {
                let e = out.entry(id).or_default();
                e.total += amount;
                e.count += 1;
            }
        }
        out
    }

    /// All-time totals of every categorised line in every account, rolled up
    /// the tree (signed like the transactions: expenses negative).
    pub fn category_totals(&self) -> HashMap<CategoryId, Rollup> {
        self.roll_up(self.transactions.iter().flat_map(category_lines).filter_map(|(c, a)| Some((c?, a))))
    }

    /// Finds a category by its Category path, such as `Food : Groceries` or
    /// the QIF form `food:groceries`: case and accents are ignored, and
    /// either `:` or ` : ` separates the parts.
    pub fn category_from_path(&self, path: &str) -> Option<CategoryId> {
        let want: Vec<String> = path.split(':').map(|p| fold(p.trim())).filter(|p| !p.is_empty()).collect();
        if want.is_empty() {
            return None;
        }
        self.categories.iter().filter(|c| c.level > 0).find_map(|c| {
            let have: Vec<String> = self.category_path(c.id).split(':').map(|p| fold(p.trim())).collect();
            (have == want).then_some(c.id)
        })
    }
}
