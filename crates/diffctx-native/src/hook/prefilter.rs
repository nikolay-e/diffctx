//! What the names of a search settle before a snapshot is built: whether a
//! file the search looked in defines or calls them (#667, fj#367). A lookup
//! the answer would end `out-of-scope` costs a snapshot of the whole tree to
//! find out, seconds a search; the files that spell a name are found by one
//! `git grep` and read in milliseconds.

#![allow(
    clippy::disallowed_methods,
    reason = "a pre-filter: None sends every name to the full lookup, which reads through the snapshot"
)]

use std::path::Path;

use rustc_hash::FxHashSet;

use super::Scope;
use diffctx_base::languages::{file_ext, get_language_for_file};
use diffctx_config::config::extensions::DOC_EXTENSIONS;
use diffctx_snapshot::snapshot as snap;

/// Past a few files the reading costs what the lookup would.
const MAX_PLACES: usize = 20;

/// Files that spell a name in the directories a search looked in.
const MAX_SPELLING: usize = 40;

/// Each name is one `git grep`.
const MAX_NAMES: usize = 6;

/// A file no definition or call comes from: prose, plain text (`.log` is
/// language `text`), or one in no language at all (an output dump). A name
/// with no extension may be a script, so it is not one (gh#860, fj#220).
pub(super) fn holds_no_code(place: &str) -> bool {
    let ext = file_ext(Path::new(place));
    DOC_EXTENSIONS.contains(ext.as_str())
        || (!ext.is_empty() && matches!(get_language_for_file(place), None | Some("text")))
}

/// Whether every place the search looked is a file holding no code: settled
/// from the names alone, before git is asked about the pending change.
pub(super) fn looked_only_at_inert(root: &Path, scope: &Scope) -> bool {
    let inert = |p: &String| !p.is_empty() && root.join(p).is_file() && holds_no_code(p);
    !scope.0.is_empty() && scope.0.iter().all(inert)
}

/// The names among `names` that a file the search looked in defines or
/// references, when every place it looked is settled: a file whose language
/// the facts layer reads, or a directory whose files that spell a name are
/// such files or prose. A name its matched lines spell only in a comment or a
/// string has no definition and no caller there: the answer ends
/// `out-of-scope`. `None` when a place cannot be settled (a file of a
/// language the facts do not read, one that did not parse whole, a place that
/// is gone): the lookup decides.
///
/// `hinted` names are those the lookup answers even with no definition
/// anywhere (a line that says they are named textually): they stay in the
/// answer for a directory, which that line is about.
///
/// A search that looked in no place of this repository (a path outside it)
/// has no definition or caller to answer with.
pub(super) fn named_in_scope(
    root: &Path,
    scope: &Scope,
    names: &[String],
    hinted: impl Fn(&str) -> bool,
) -> Option<FxHashSet<String>> {
    let hinted_names = || names.iter().filter(|n| hinted(n.as_str())).cloned();
    if scope.0.is_empty() {
        return Some(hinted_names().collect());
    }
    let mut files: Vec<String> = Vec::new();
    let mut dirs: Vec<String> = Vec::new();
    for place in &scope.0 {
        let path = root.join(place);
        if place.is_empty() || path.is_dir() {
            dirs.push(place.clone());
        } else if path.is_file() {
            files.push(place.clone());
        } else {
            return None;
        }
    }
    files.retain(|p| !holds_no_code(p));
    if files.len() > MAX_PLACES {
        return None;
    }
    let mut spelled: FxHashSet<String> = FxHashSet::default();
    read_facts(root, &files, names, &mut spelled)?;
    if !dirs.is_empty() {
        if names.len() > MAX_NAMES {
            return None;
        }
        let pathspec: Vec<String> = if dirs.iter().any(String::is_empty) {
            Vec::new()
        } else {
            dirs
        };
        let mut spelling: Vec<String> = Vec::new();
        for name in names {
            spelling.extend(snap::files_with_word_any_case(root, name, &pathspec).ok()?);
        }
        spelling.retain(|p| !holds_no_code(p));
        spelling.sort_unstable();
        spelling.dedup();
        if spelling.len() > MAX_SPELLING {
            return None;
        }
        read_facts(root, &spelling, names, &mut spelled)?;
        if !spelling.is_empty() {
            spelled.extend(hinted_names());
        }
    }
    Some(spelled)
}

/// Adds to `spelled` each of `names` that a definition or a reference in
/// `files` carries. `None` when a file cannot be read whole as code.
fn read_facts(
    root: &Path,
    files: &[String],
    names: &[String],
    spelled: &mut FxHashSet<String>,
) -> Option<()> {
    use diffctx_facts::facts::Fact;
    const MAX_READ: u64 = 1024 * 1024;
    let registry = diffctx_facts::facts::lang::builtin();
    for place in files {
        let path = root.join(place);
        if place.is_empty() || !path.is_file() || std::fs::metadata(&path).ok()?.len() > MAX_READ {
            return None;
        }
        let language =
            diffctx_facts::facts::Language::from_path(&snap::RepoPath::new(place).ok()?)?;
        let bytes = std::fs::read(&path).ok()?;
        let blob = registry
            .get(language)?
            .extract(&bytes, &diffctx_snapshot::snapshot::RunBudget::default());
        if !blob.losses.is_empty() {
            return None;
        }
        for fact in &blob.facts {
            let name = match fact {
                Fact::Definition(def) => def.local.name.as_str(),
                Fact::Reference(reference) => reference.name.as_str(),
                _ => continue,
            };
            if names.iter().any(|n| n == name) {
                spelled.insert(name.to_string());
            }
        }
    }
    Some(())
}
