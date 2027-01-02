//! The caller rows of a changed definition: one per fragment and kind of use, with their test links.

use rustc_hash::{FxHashMap, FxHashSet};

use diffctx_base::container::within;

use diffctx_base::types::{Fragment, FragmentId, FragmentKind};

use super::super::callers::first_naming_line;
use super::super::cells::Reach;
use super::super::changes::{lines_of, rel};
use super::super::dispatch::{base_symbol, enclosing, merge_by_symbol};
use super::super::output::Caller;

use super::context::Impact;
use super::definition::Core;

pub(super) fn of<'a>(
    cx: &Impact<'a>,
    c: &Core<'a, '_>,
    mut sources: Vec<(&'a Fragment, f64, Option<Reach>)>,
    loose: Vec<Caller>,
) -> Vec<Caller> {
    let state = cx.state;
    let weights: FxHashMap<&FragmentId, f64> =
        sources.iter().map(|(f, w, _)| (&f.id, *w)).collect();
    let findings: FxHashMap<&FragmentId, Reach> = sources
        .iter()
        .filter_map(|(f, _, finding)| finding.clone().map(|x| (&f.id, x)))
        .collect();
    // A fragment that reads the definition one way and calls it another
    // has a row for each kind the cell states; with no kind stated it is
    // one row, as the finding above says.
    let mut other_kinds: FxHashMap<&FragmentId, Vec<(&'static str, Reach)>> = FxHashMap::default();
    for (frag, _, finding) in &sources {
        let Some(finding) = finding else { continue };
        let Some(kind) = finding.stated_kind(&rel(state, frag.path())) else {
            continue;
        };
        let rows = other_kinds.entry(&frag.id).or_default();
        match rows.iter_mut().find(|(stated, _)| *stated == kind) {
            Some(row) => row.1 = finding.clone(),
            None => rows.push((kind, finding.clone())),
        }
    }
    // A name match links an import line too, at the import weight; the
    // function that makes the call is the caller, the import is how it got
    // the name. A binding finding skips import lines, so the module-level
    // code it names calls the definition beside that function (#449).
    let named_files: FxHashSet<&str> = sources
        .iter()
        .filter(|(f, _, _)| f.symbol_name.is_some())
        .map(|(f, _, _)| f.path())
        .collect();
    sources.retain(|(f, _, found)| {
        f.symbol_name.is_some() || found.is_some() || !named_files.contains(f.path())
    });
    let rows = diffctx_base::profile::detail("impact.callers.rows", "");
    // A container's row repeats its nested definitions' unless a line of its own uses the name.
    let mut frags: Vec<&Fragment> = sources.iter().map(|(f, _, _)| *f).collect();
    frags.sort_by(|a, b| a.id.cmp(&b.id));
    let repeats = |f: &Fragment, file: &[&Fragment]| {
        let nested = file.iter().filter(|g| g.id != f.id && within(&g.id, f));
        let holds = |line| {
            nested
                .clone()
                .any(|g| (g.start_line()..=g.end_line()).contains(line))
        };
        let found = findings.get(&f.id);
        nested.clone().next().is_some() && found.is_none_or(|by| by.lines.iter().all(holds))
    };
    let callers: Vec<Caller> = frags
        .chunk_by(|a, b| a.path() == b.path())
        .flat_map(|file| file.iter().filter(|f| !repeats(f, file)))
        .flat_map(|&frag| {
            let path = rel(state, frag.path());
            let row = Caller {
                symbol: frag.symbol_name.clone(),
                lines: lines_of(&frag.id),
                weight: (weights[&frag.id] * 1e3).round() / 1e3,
                evidence: "name",
                relation: "call",
                ..cx.test_links(frag, Some(c.core))
            };
            let Some(found) = findings.get(&frag.id) else {
                // A word match cites the line that spells the name, not the
                // start of the function around it.
                let site = c
                    .symbol
                    .and_then(|name| first_naming_line(frag, base_symbol(name)));
                let sites = site.into_iter().collect();
                return vec![Caller { path, sites, ..row }];
            };
            let kind = found.stated_kind(&path);
            let others = other_kinds.get(&frag.id).into_iter().flatten();
            let others = others.map(|(stated, by)| (Some(*stated), by));
            std::iter::once((kind, found))
                .chain(others.filter(|(stated, _)| *stated != kind))
                .map(|(kind, by)| Caller {
                    path: path.clone(),
                    evidence: by.evidence(),
                    reason: by.reason(),
                    relation: by.relation,
                    kind,
                    folded_by: by.fold.map(|(rule, _, _)| rule),
                    fold_kind: by.fold.map(|(_, kind, _)| kind),
                    fold_share: by.fold.map_or(0, |(_, _, share)| share),
                    sites: by.lines.clone(),
                    ..row.clone()
                })
                .collect()
        })
        .chain(loose)
        .collect();
    drop(rows);
    let mut callers = merge_by_symbol(callers);
    callers.sort_by(|a, b| {
        b.weight
            .total_cmp(&a.weight)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.lines.cmp(&b.lines))
    });
    callers
}

/// Two types of one file may each have the method: a row another of its file and name
/// stands beside says whose it is.
pub(super) fn name_holders(cx: &Impact<'_>, rows: &mut [Caller]) {
    let mut named: FxHashMap<(String, Option<String>), usize> = FxHashMap::default();
    for row in rows.iter() {
        *named
            .entry((row.path.clone(), row.symbol.clone()))
            .or_default() += 1;
    }
    for row in rows {
        if named[&(row.path.clone(), row.symbol.clone())] < 2 {
            continue;
        }
        let path = diffctx_base::paths::join_native(&cx.state.root_dir, &row.path);
        let file = cx.files.fragments.get(path.as_str());
        let file = file.map_or(&[][..], Vec::as_slice);
        let holds = |f: &&&Fragment| {
            f.symbol_name == row.symbol
                && (row.sites.iter()).any(|l| (f.start_line()..=f.end_line()).contains(l))
        };
        // A function between the two holds the row, not the type above them both.
        let holder = (file.iter().find(holds))
            .and_then(|f| enclosing(f, file, FragmentKind::is_definition_kind))
            .filter(|c| c.kind.is_container() || c.kind == FragmentKind::Impl)
            .and_then(|c| c.symbol_name.as_deref());
        if let (Some(holder), Some(name)) = (holder, &mut row.symbol) {
            *name = format!("{holder}.{name}");
        }
    }
}
