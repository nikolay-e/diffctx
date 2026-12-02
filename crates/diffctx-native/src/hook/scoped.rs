//! What a search settles about its answer from where it looked.

use std::path::Path;

use super::{Scope, may_edit};

/// `names` split into those the pending change edits where the search looked
/// and the rest: the same name edited in another file is another symbol
/// (fj#337). `edited` holds the names it edits anywhere.
pub(super) fn split_edited(
    root: &Path,
    changed: &[String],
    scope: &Scope,
    names: Vec<String>,
    edited: &[String],
) -> (Vec<String>, Vec<String>) {
    let looked: Vec<String> = changed.iter().filter(|p| scope.holds(p)).cloned().collect();
    let asked: Vec<String> = names
        .iter()
        .filter(|n| edited.contains(n))
        .cloned()
        .collect();
    let here = may_edit(root, &looked, &asked);
    names.into_iter().partition(|n| here.contains(&n))
}

/// A lookup of a name defined only outside the few places the search read.
pub(super) fn none_in_scope(scope: &Scope, name: &str, defined: usize) -> Option<String> {
    let named = |p: &String| format!("`{p}`");
    let places = (1..=3).contains(&scope.0.len()) && !scope.0.contains(&String::new());
    (defined > 0 && places && diffctx_answer::impact::unanalysed::distinctive(name)).then(|| {
        let places: Vec<String> = scope.0.iter().map(named).collect();
        format!("diffctx: `{name}` has no definition in {}; `diffctx . --symbol {name} -f md` lists the {defined} elsewhere", places.join(", "))
    })
}
