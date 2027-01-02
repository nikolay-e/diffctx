//! Definitions the range removed: who still reads each of them at the head.

use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::decide::{self, changed::Changed};

use diffctx_base::changed_lines::HunkText;
use diffctx_base::types::{Fragment, FragmentId};

use diffctx_facts::facts::{EntryKind, Framework, Name};

use crate::answer::render::raw_place;

use super::super::callers::is_code_file;
use super::super::cells::{KEY_MATCH, cell_caller, cell_symbol, lifted_caller};
use super::super::changes::{changed_rels, head_of, lines_of, rel};
use super::super::coverage::unfinished_symbol;
use super::super::dispatch::{base_symbol, merge_by_symbol};
use super::super::output::{Caller, ChangedSymbol, Contract, Unknown};
use super::super::removed::{noted_or_default, removed_definitions};
use super::super::runs::route_requests;

use super::context::{Findings, Impact};
use super::targets::Targets;

/// Whether every line of the removed definition is among the lines its file gained, at
/// any indentation.
fn moved_as_it_was(entry: &Changed, hunks: &[HunkText]) -> bool {
    let of_file = || hunks.iter().filter(|h| h.path == entry.file);
    let gained: FxHashSet<&str> = of_file().flat_map(|h| &h.added).map(|l| l.trim()).collect();
    let mut lines = of_file()
        .flat_map(|h| (h.old_start..).zip(&h.removed))
        .filter(|(at, l)| (entry.lines.0..=entry.lines.1).contains(at) && !l.trim().is_empty())
        .peekable();
    lines.peek().is_some() && lines.all(|(_, l)| gained.contains(l.trim()))
}

pub(super) fn read(cx: &Impact<'_>, t: &Targets<'_>, found: &mut Findings) {
    let (state, query, cells, tests, by_id, analysed) = (
        cx.state,
        cx.query,
        cx.cells,
        &cx.tests,
        &cx.by_id,
        cx.analysed,
    );
    let (cell_removed, untraced, defined_in) = (&t.cell_removed, &t.untraced, &cx.defined_in);
    let in_a_hunk = |id: &FragmentId| cx.in_a_hunk(id);
    let link = |user: &Fragment, used: &Fragment| cx.link(user, used);
    let reaches_file = |test: &Fragment, caller: &Fragment| cx.reaches_file(test, caller);
    let _removed = diffctx_base::profile::phase("impact.removed");
    if query.is_none() {
        let mut defined: FxHashMap<&str, FxHashSet<String>> = FxHashMap::default();
        for (n, p) in defined_in {
            defined.entry(n.as_str()).or_default().insert(rel(state, p));
        }
        let head_rev = head_of(analysed);
        // The facts layer answers for the files of the cells' languages
        // (`cell_removed`).
        let read_off_facts = |path: &str| cells.of(path).is_some();
        let mut listed_alone: FxHashSet<(String, String)> = FxHashSet::default();
        let mut from_facts: Vec<(ChangedSymbol, Option<Contract>)> = Vec::new();
        let mut stops = None;
        // A removed name is listed with its readers, or with what could not be
        // told, or alone (#699), or as never searched once the run has stopped. A
        // removed public definition is a contract that moved, listed or not.
        from_facts.extend(cell_removed.iter().filter_map(|entry| {
            let cell = cells.of(&entry.file)?;
            let sym = if state.run.check() {
                let verdict = cell.verdict(entry);
                let mut sym = cell_symbol(entry, &verdict, "removed".to_string());
                untraced.name_removed(&mut sym, entry, &verdict);
                // A removed override was reached through the member it overrode: the
                // answer names that route, whatever else it could not tell.
                if let Some(via) = verdict.overridden_via() {
                    if matches!(sym.unresolved, None | Some(Unknown::Uncovered)) {
                        sym.unresolved = Some(Unknown::Overridable {
                            via: via.to_string(),
                        });
                    }
                }
                request_rows(cx, entry, &mut sym);
                // A member that went with its holder is the holder's row, and a private
                // definition moved as it was, into a function say, is not gone: unless
                // something may still use it.
                if sym.callers.is_empty()
                    && sym.missed_in.is_empty()
                    && matches!(sym.unresolved, None | Some(Unknown::CommonWord { .. }))
                    && (cell_removed.iter().any(|holder| holder.holds(entry))
                        || !entry.public && moved_as_it_was(entry, &state.hunk_texts))
                {
                    return None;
                }
                // Every removed definition of a cell language is reported, private
                // ones too: with the readers the head still has, or as one nothing
                // references.
                listed_alone.insert((sym.path.clone(), entry.display_name()));
                found.traced_names.push(entry.name.clone());
                sym
            } else {
                unfinished_symbol(
                    entry.file.clone(),
                    entry.symbol(),
                    format!("{}-{}", entry.lines.0, entry.lines.1),
                    "removed".to_string(),
                    stops.get_or_insert_with(|| state.run.stops(|_| false)),
                )
            };
            let contract = entry.public.then(|| Contract {
                path: sym.path.clone(),
                symbol: entry.symbol(),
                kind: "removed_api",
                overload: entry.overload.clone(),
            });
            Some((sym, contract))
        }));
        let by_rule = removed_definitions(
            state,
            &defined,
            head_rev.as_deref(),
            &in_a_hunk,
            &read_off_facts,
        );
        for (sym, contract) in by_rule.into_iter().chain(from_facts) {
            let mut sym = sym;
            // A caller of a removed definition is tested the way any caller
            // is: a test that reaches it, or the test file it sits in (#413).
            for c in &mut sym.callers {
                let Some(site) = c.sites.first().copied() else {
                    continue;
                };
                let native = diffctx_base::paths::join_native(&state.root_dir, &c.path);
                let held = cx.files.fragments.get(native.as_str());
                let Some(frag) = held
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|f| {
                        f.symbol_name == c.symbol && f.start_line() <= site && f.end_line() >= site
                    })
                    .min_by_key(|f| f.line_count())
                else {
                    continue;
                };
                let tested = tests.tested_by(frag, None, state, by_id, &link);
                c.file_tested = tested.is_empty() && tests.file_tested(frag, &reaches_file);
                c.tests_open = tested.is_empty() && tests.open_above(frag, &link, true);
                c.tests_partial =
                    !tested.is_empty() && tests.nearest_only(frag, None, state, by_id, &link);
                c.tests = tested;
            }
            if let Some(c) =
                contract.filter(|c| !diffctx_base::testfiles::is_test_path(Path::new(&c.path)))
            {
                found.contracts.push(c);
            }
            // Unresolved is an answer too: dropped, it read as no caller.
            let alone = sym
                .symbol
                .as_ref()
                .is_some_and(|name| listed_alone.contains(&(sym.path.clone(), name.clone())));
            if !sym.callers.is_empty() || sym.unresolved.is_some() || alone {
                found.changed.push(sym);
            }
        }
    }
}

/// A removed route handler is reached over HTTP by clients no import or name ties to
/// it: the lines of code that request its route are its possible callers, unless
/// another handler of the range serves the route now.
fn request_rows(cx: &Impact<'_>, entry: &Changed, sym: &mut ChangedSymbol) {
    let state = cx.state;
    let Some(cell) = cx.cells.of(&entry.file) else {
        return;
    };
    let removed = cell.removed_entries_at(&entry.file, base_symbol(&entry.name), entry.lines);
    let routes: Vec<Framework> = noted_or_default(state, removed)
        .into_iter()
        .filter(|(kind, _)| *kind == EntryKind::Route)
        .map(|(_, route)| route)
        .filter(|route| {
            !changed_rels(state).any(|file| {
                let cell = cx.cells.of(&file);
                cell.is_some_and(|c| noted_or_default(state, c.serves(&file, route)))
            })
        })
        .collect();
    if routes.is_empty() {
        return;
    }
    if sym.unresolved.is_none() {
        sym.unresolved = Some(Unknown::Uncovered);
        sym.coverage = decide::coverage::Coverages::partial(decide::gap::Gap::NotTraced);
    }
    let asked: Vec<(Option<&str>, &str)> = routes
        .iter()
        .filter_map(|r| Some((r.verb.as_ref().map(Name::as_str), r.label.as_deref()?)))
        .collect();
    for (path, line) in route_requests(state, cx.analysed, &asked) {
        if path == entry.file || !is_code_file(&path) {
            continue;
        }
        let native = diffctx_base::paths::join_native(&state.root_dir, &path);
        let held = cx.files.fragments.get(native.as_str());
        let holder = held.and_then(|f| Some(lifted_caller(f, cell_caller(f, line)?, &cx.tests)));
        let symbol = holder.and_then(|f| f.symbol_name.clone());
        let lines = holder.map_or_else(|| format!("{line}-{line}"), |f| lines_of(&f.id));
        if holder.is_some_and(|f| cx.in_a_hunk(&f.id)) {
            let place = raw_place(&path, symbol.as_deref(), &lines);
            sym.possibly_also_changed.push(place);
            continue;
        }
        sym.callers.push(Caller {
            reason: Some(KEY_MATCH),
            ..Caller::at_line(path, symbol, lines, "candidate", "call", line)
        });
    }
    sym.callers = merge_by_symbol(std::mem::take(&mut sym.callers));
}
