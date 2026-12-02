//! What a search settles about its answer from where it looked.

use std::path::{Path, PathBuf};

use diffctx_answer::impact::output::ChangedSymbol;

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

/// What a search's output names at the head of its lines (`path:line:text`,
/// `path` alone for `-l`): the files, as paths under `at` (none when no line
/// names one: a single file's matches, a count), and the `file:line` pairs it
/// printed.
pub(super) fn named_in(output: &str, at: &Path) -> (Option<Vec<String>>, Vec<(PathBuf, usize)>) {
    if output.trim().is_empty() {
        return (Some(Vec::new()), Vec::new());
    }
    let (mut files, mut printed) = (Vec::new(), Vec::new());
    for row in output.lines().take(2000) {
        let mut parts = row.splitn(3, ':');
        let head = parts.next().unwrap_or("").trim();
        let path = at.join(head.strip_prefix("./").unwrap_or(head));
        if head.is_empty() || !path.is_file() {
            continue;
        }
        files.push(path.to_string_lossy().into_owned());
        if let (Some(n), Some(_)) = (parts.next().and_then(|n| n.parse().ok()), parts.next()) {
            printed.extend(dunce::canonicalize(&path).ok().map(|p| (p, n)));
        }
    }
    files.sort();
    files.dedup();
    ((!files.is_empty()).then_some(files), printed)
}

/// The printed pairs under the repository root, as the answer's paths are.
pub(super) fn relative(printed: &[(PathBuf, usize)], root: &Path) -> Vec<(String, usize)> {
    let root = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    printed
        .iter()
        .filter_map(|(file, n)| {
            let rel = file.strip_prefix(&root).ok()?;
            Some((rel.to_string_lossy().replace('\\', "/"), *n))
        })
        .collect()
}

/// Drops the caller rows on lines the search printed: grep showed them, and
/// the answer adds what it cannot. Says how many went, or nothing.
pub(super) fn drop_printed(changed: &mut [ChangedSymbol], printed: &[(String, usize)]) -> String {
    let mut dropped = 0;
    for symbol in changed {
        let before = symbol.callers.len();
        symbol.callers.retain(|k| {
            let (from, to) = k
                .lines
                .split_once('-')
                .unwrap_or((k.lines.as_str(), k.lines.as_str()));
            let (Ok(from), Ok(to)) = (from.parse::<usize>(), to.parse::<usize>()) else {
                return true;
            };
            !printed
                .iter()
                .any(|(p, n)| *p == k.path && (from..=to).contains(n))
        });
        dropped += before - symbol.callers.len();
    }
    match dropped {
        0 => String::new(),
        n => format!(", without the {n} caller(s) on lines your search printed"),
    }
}
