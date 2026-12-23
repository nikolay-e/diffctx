use rustc_hash::FxHashMap;

use crate::types::{Fragment, FragmentId, FragmentKind};

/// The fragments of each file, in their order.
pub fn by_path<'a>(
    all: impl IntoIterator<Item = &'a Fragment>,
) -> FxHashMap<&'a str, Vec<&'a Fragment>> {
    let mut files: FxHashMap<&str, Vec<&Fragment>> = FxHashMap::default();
    for fragment in all {
        files.entry(fragment.path()).or_default().push(fragment);
    }
    files
}

/// The fragment itself when it is a named container, else the smallest
/// named container in the same file that encloses it. `files` is [`by_path`],
/// built once: a search of every fragment per core outlasts a wide change.
pub fn named_container_of<'a>(
    core: &'a Fragment,
    files: &FxHashMap<&str, Vec<&'a Fragment>>,
) -> Option<&'a Fragment> {
    let is_named = |f: &Fragment| f.kind.is_definition_kind() && f.symbol_name.is_some();
    if is_named(core) {
        return Some(core);
    }
    files
        .get(core.path())
        .into_iter()
        .flatten()
        .copied()
        .filter(|f| {
            is_named(f)
                && f.id.start_line <= core.id.start_line
                && f.id.end_line >= core.id.end_line
                && f.id != core.id
        })
        .min_by_key(|f| f.line_count())
        // A module-level `export const f = (…) => …` is a definition in all
        // but kind: nothing encloses it, and its importers are its callers
        // (#324). Inside a function a variable is the function's business.
        .or_else(|| {
            (core.kind == FragmentKind::Variable && core.symbol_name.is_some()).then_some(core)
        })
}

/// Of fragments nested in one another (a method and its impl, a function
/// and its enclosing class), the innermost is the one that says where. One
/// pass, not a pair test: 60 000 changed definitions made 3.6e9 (gh#619).
pub fn innermost<'a>(mut frags: Vec<&'a Fragment>) -> Vec<&'a Fragment> {
    frags.sort_by(|a, b| a.id.cmp(&b.id));
    // Sorted by path, start, end: what a fragment holds starts later in its
    // file (`after`, their least end), or at its start and first there.
    let mut keep = Vec::with_capacity(frags.len());
    let (mut path, mut after) = ("", u32::MAX);
    for group in frags
        .chunk_by(|a, b| a.id.path == b.id.path && a.id.start_line == b.id.start_line)
        .rev()
    {
        if group[0].path() != path {
            (path, after) = (group[0].path(), u32::MAX);
        }
        let first = group[0].id.end_line;
        keep.extend(
            group
                .iter()
                .rev()
                .map(|f| first >= f.id.end_line && after > f.id.end_line),
        );
        after = after.min(first);
    }
    keep.reverse();
    frags
        .into_iter()
        .zip(keep)
        .filter_map(|(f, k)| k.then_some(f))
        .collect()
}

pub fn within(id: &FragmentId, outer: &Fragment) -> bool {
    id.path.as_ref() == outer.path()
        && id.start_line >= outer.start_line()
        && id.end_line <= outer.end_line()
}
