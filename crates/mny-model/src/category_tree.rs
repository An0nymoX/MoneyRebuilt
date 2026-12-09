//! The category tree: every question about the hierarchy (ancestors,
//! Category path, top category, subtree, roots, display order) and the one
//! rule for finding a category by its Category path.

use std::collections::{HashMap, HashSet};

use crate::search::fold;
use crate::{Book, Category, CategoryId, CategoryKind};

/// Repairs a category tree read from a file, which may be damaged: the
/// level-0 categories are the roots; a cycle is broken at its top-most
/// member (lowest stored level), and that member and every orphan (a
/// missing parent, or none) are attached to the root of their kind. Then
/// each category takes the level of its depth and the kind of its root.
///
/// Runs once whenever a Book is built from a file, so that no walk up the
/// tree needs a guard afterwards.
pub(crate) fn repair(categories: &mut [Category]) {
    let index: HashMap<CategoryId, usize> = categories.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    let root_of_kind = |kind: CategoryKind| {
        let roots = || categories.iter().filter(|c| c.level == 0);
        roots().find(|c| c.kind == kind).or_else(|| roots().next()).map(|c| c.id)
    };
    let roots: Vec<Option<CategoryId>> = [CategoryKind::Income, CategoryKind::Expense].into_iter().map(root_of_kind).collect();
    let attach = |c: &mut Category| {
        let root = if c.kind == CategoryKind::Income { roots[0] } else { roots[1] };
        c.parent = root.filter(|r| *r != c.id);
    };

    let mut sound: HashSet<usize> = HashSet::new();
    for (i, c) in categories.iter_mut().enumerate() {
        if c.level == 0 {
            c.parent = None;
            sound.insert(i);
        }
    }
    for start in 0..categories.len() {
        let mut path: Vec<usize> = Vec::new();
        let mut cur = start;
        while !sound.contains(&cur) {
            if let Some(pos) = path.iter().position(|&p| p == cur) {
                let cut = path[pos..].iter().copied().min_by_key(|&p| (categories[p].level, categories[p].id)).expect("a cycle has members");
                attach(&mut categories[cut]);
                break;
            }
            path.push(cur);
            match categories[cur].parent.and_then(|p| index.get(&p).copied()) {
                Some(p) => cur = p,
                None => {
                    attach(&mut categories[cur]);
                    break;
                }
            }
        }
        sound.extend(path);
    }

    // The tree is now sound: each walk up ends at a root or at a parentless
    // category (only when the file has no root at all).
    for i in 0..categories.len() {
        if categories[i].level == 0 {
            continue;
        }
        let mut depth = 1;
        let mut top = i;
        while let Some(p) = categories[top].parent.and_then(|p| index.get(&p).copied()) {
            top = p;
            depth += 1;
        }
        if categories[top].level == 0 {
            categories[i].level = depth - 1;
            categories[i].kind = categories[top].kind;
        } else {
            categories[i].level = depth;
        }
    }
}

impl Book {
    /// The ancestors of a category, nearest first, ending with its income or
    /// expense root. Empty for a root or an unknown category.
    pub fn category_ancestors(&self, id: CategoryId) -> Vec<CategoryId> {
        let mut out = Vec::new();
        let mut cur = self.category(id).and_then(|c| c.parent).and_then(|p| self.category(p));
        while let Some(c) = cur {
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
