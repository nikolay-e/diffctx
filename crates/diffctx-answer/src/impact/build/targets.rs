//! Which definitions the range changed, and which of them the answer traces: the fragments the hunks
//! seed, the entries of the facts layer anchored on them, and the namers of what they spell.

use std::borrow::Cow;
use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::decide::{self};
use crate::run_provenance::state::ScoredState;

use diffctx_base::container::{by_path, innermost, named_container_of, within};
use diffctx_base::types::{Fragment, FragmentId, FragmentKind};

use super::super::MAX_DEFINITIONS_SEARCHED;
use super::super::cells::{cell_anchor, is_module_block_binding};
use super::super::changes::{
    lines_of, moved_verbatim, rel, set_aside_by_hunks, without_decorators,
};
use super::super::coverage::unfinished_symbol;
use super::super::dispatch::{base_symbol, enclosing_class, indent_of, is_constructor};
use super::super::output::ChangedSymbol;
use super::super::symbol::parse_symbol_query;
use super::super::unanalysed::{UntracedNamers, left_words, spelled_name, spelled_word};
use super::context::{Findings, Impact, held_name};
use super::{apart, definition};

/// How many of the definitions past the search bound are listed by name; the rest are counted.
/// The delivery fit sheds listed rows one at a time, so thousands of them would outlast the run.
const MAX_UNSEARCHED_LISTED: usize = 40;

/// The definitions to trace, and what the facts layer says of the ones with no fragment of their own.
pub(super) struct Targets<'a> {
    pub(super) cores: Vec<&'a Fragment>,
    pub(super) cell_defs: FxHashMap<&'a FragmentId, decide::changed::Changed>,
    pub(super) cell_apart: Vec<decide::changed::Changed>,
    pub(super) cell_removed: Vec<decide::changed::Changed>,
    pub(super) cell_untracked: Vec<&'a Fragment>,
    pub(super) cell_unread: Vec<(&'a Fragment, decide::gap::Reason)>,
    pub(super) cell_unmodelled: Vec<&'a Fragment>,
    pub(super) cell_lost: Vec<&'a Fragment>,
    pub(super) not_searched: usize,
    pub(super) bordering: FxHashSet<&'a FragmentId>,
    pub(super) held: FxHashMap<String, Vec<(u32, u32)>>,
    pub(super) untraced: UntracedNamers,
}

/// A hunk inside a function body seeds a nested fragment — a `let`, an
/// inner block — that nobody calls; the symbol a reader knows, and the one
/// the callers link to, is the named container around it. A queried run chose its cores
/// itself: one no named container encloses (the stand-in for a definition in a language cut
/// as text) is kept, never dropped.
pub(super) fn named_cores<'a>(
    state: &'a ScoredState,
    by_id: &FxHashMap<&FragmentId, &'a Fragment>,
    symbol_mode: bool,
) -> Vec<&'a Fragment> {
    // One search of its file per core: past the deadline a core stands as seeded.
    let files = by_path(&state.all_fragments);
    let mut searched = 0u64;
    let mut cores: Vec<&Fragment> = state
        .core_ids
        .iter()
        .filter_map(|id| by_id.get(id).copied())
        .filter_map(|f| {
            if !state.run.check() {
                return Some(f);
            }
            searched += 1;
            named_container_of(f, &files).or_else(|| symbol_mode.then_some(f))
        })
        .collect();
    diffctx_base::profile::count("impact.cores_searched", searched);
    cores.sort_by(|a, b| a.id.cmp(&b.id));
    cores.dedup_by(|a, b| a.id == b.id);
    cores
}

pub(super) fn read<'a>(
    cx: &Impact<'a>,
    cores: Vec<&'a Fragment>,
    found: &mut Findings,
) -> Targets<'a> {
    let (state, query, cells, files, analysed) =
        (cx.state, cx.query, cx.cells, &cx.files, cx.analysed);
    let file_of = |f: &Fragment| cx.file_of(f);
    let hunks_in = |core: &Fragment| cx.hunks_in(core);
    let layout_only = &mut found.layout_only;
    let mut held: FxHashMap<String, Vec<(u32, u32)>> = FxHashMap::default();
    for c in &cores {
        held.entry(rel(state, c.path()))
            .or_default()
            .push((c.start_line(), c.end_line()));
    }
    // A field changes its class too: how the class is built (a dataclass's
    // constructor, a column's default) is its callers' business, and what
    // reads the field is the field's (#388, #488); so does an attribute the
    // method around it sets (#426). A query names one definition.
    let holding: Vec<&Fragment> = cores
        .iter()
        .filter(|f| query.is_none() && f.kind == FragmentKind::Property)
        .filter_map(|f| {
            file_of(f)
                .iter()
                .copied()
                .filter(|c| {
                    c.id != f.id
                        && (c.kind.is_container() || c.kind == FragmentKind::Function)
                        && c.symbol_name.is_some()
                        && within(&f.id, c)
                })
                .min_by_key(|c| c.line_count())
        })
        .collect();
    let mut cores = innermost(cores);
    cores.extend(holding);
    // An `impl` block extends the type it names: with that type among the
    // cores, a second entry for the block repeats the type (#403).
    let types: FxHashSet<(&str, &str)> = cores
        .iter()
        .filter(|c| c.kind != FragmentKind::Impl)
        .filter_map(|c| Some((c.path(), c.symbol_name.as_deref()?)))
        .collect();
    let cores: Vec<&Fragment> = cores
        .into_iter()
        .filter(|c| {
            c.kind != FragmentKind::Impl
                || !c
                    .symbol_name
                    .as_deref()
                    .is_some_and(|s| types.contains(&(c.path(), s)))
        })
        .collect();
    // A deletion that only borders a definition removed whatever followed
    // it, at its own indentation or shallower: the definitions it took are
    // reported as removed, this one did not change — and it is no part of
    // the diff when it calls another changed symbol. Lines removed between
    // two lines the definition spans are its own body, at any indentation
    // (a dedented SQL string). A core no hunk overlaps was attached to a
    // deletion beside it: the hunks name its file, never its lines.
    let borders_only = |core: &Fragment| -> bool {
        let core_hunks = hunks_in(core);
        if core_hunks.is_empty() {
            let core_path = rel(state, core.path());
            return state.hunk_texts.iter().any(|h| h.path == core_path);
        }
        let header_indent = indent_of(without_decorators(&core.content));
        core_hunks.iter().all(|h| {
            let interior = core.start_line() <= h.new_start && core.end_line() > h.new_start;
            h.added.is_empty()
                && !interior
                && h.removed
                    .iter()
                    .find(|l| !l.trim().is_empty())
                    .is_some_and(|l| indent_of(l) <= header_indent)
        })
    };
    let bordering: FxHashSet<&FragmentId> = cores
        .iter()
        .filter(|c| borders_only(c))
        .map(|c| &c.id)
        .collect();
    // A constructor is called by its class's name (`cp.ComponentModel(b, 1)`,
    // `new Store()`): its callers are the class's (#318). Mapped after the
    // bordering test, which a class header with no hunk of its own would fail.
    // The span of the constructor a class stands for, so that a queried `A.__init__` is
    // defined by the constructor (and the `super()` calls of subclasses reach it), not by
    // the class header alone.
    let mut constructor_spans: FxHashMap<&FragmentId, (u32, u32)> = FxHashMap::default();
    let cores: Vec<&Fragment> = {
        let mut seen: FxHashSet<&FragmentId> = FxHashSet::default();
        cores
            .into_iter()
            .map(|c| {
                let constructor = c
                    .symbol_name
                    .as_deref()
                    .is_some_and(|s| is_constructor(c.path(), s));
                let class = constructor
                    .then(|| enclosing_class(c, file_of(c)))
                    .flatten();
                if let Some(class) = class {
                    constructor_spans.insert(&class.id, (c.start_line(), c.end_line()));
                }
                class.unwrap_or(c)
            })
            .filter(|c| seen.insert(&c.id))
            .collect()
    };
    // The definitions of the cells' languages are the facts layer's: one entry
    // per changed definition, anchored on the fragment that spans it, so the
    // roles, test links and contracts built on fragments still reach it.
    let mut cores = cores;
    let mut cell_defs: FxHashMap<&FragmentId, decide::changed::Changed> = FxHashMap::default();
    let mut cell_apart: Vec<decide::changed::Changed> = Vec::new();
    // A file over the size cap is named as such; its definitions, one per
    // unanchored entry, are not each traced apart (gh#619).
    let over_the_cap = state
        .run
        .limited_by(diffctx_snapshot::resource::LimitReason::FileTooLarge);
    let mut cell_removed: Vec<decide::changed::Changed> = Vec::new();
    let mut cell_untracked: Vec<&Fragment> = Vec::new();
    // A queried name in a file its cell lost (a syntax error, a read): the
    // definition is not in the facts, and the file's loss is the answer.
    let mut cell_unread: Vec<(&Fragment, decide::gap::Reason)> = Vec::new();
    // A core of the queried run that no cell stands a definition behind and no loss
    // explains: said as not modelled, never dropped.
    let mut cell_unmodelled: Vec<&Fragment> = Vec::new();
    let asked = query
        .and_then(parse_symbol_query)
        .and_then(|(_, segments)| segments.last().copied());
    for cell in cells.iter() {
        let mut entries: Vec<decide::changed::Changed> = Vec::new();
        if query.is_some() {
            for core in cores.iter().filter(|c| cell.owns(&rel(state, c.path()))) {
                let (file, lines) = (
                    rel(state, core.path()),
                    (core.start_line(), core.end_line()),
                );
                let mut defined = cell.define(
                    &file,
                    core.symbol_name.as_deref().map_or("", base_symbol),
                    lines,
                );
                // A second declarator on the fragment's lines is the queried
                // name, which the fragment is not named for.
                let own = asked.map_or_else(Vec::new, |name| {
                    let span = constructor_spans.get(&core.id).copied().unwrap_or(lines);
                    cell.define(&file, name, span)
                });
                if !own.is_empty() {
                    defined = own;
                }
                // A name asked for that no definition stands for is said, not
                // left out: an empty answer would read as "no callers".
                if defined.is_empty() && is_module_block_binding(core, file_of(core)) {
                    cell_untracked.push(core);
                } else if defined.is_empty() {
                    let core: &Fragment = core;
                    match cell.loss_about(&rel(state, core.path())) {
                        Some(reason) => cell_unread.push((core, reason)),
                        None => cell_unmodelled.push(core),
                    }
                }
                entries.extend(defined);
            }
        } else {
            entries.extend(cell.changed().iter().cloned());
        }
        let (owned, rest): (Vec<&Fragment>, Vec<&Fragment>) = std::mem::take(&mut cores)
            .into_iter()
            .partition(|c| cell.owns(&rel(state, c.path())));
        cores = rest;
        let mut seen_entries: FxHashSet<(String, String, (u32, u32))> = FxHashSet::default();
        for entry in entries {
            if !seen_entries.insert((entry.file.clone(), entry.name.clone(), entry.lines)) {
                continue;
            }
            if entry.how == decide::changed::How::Removed {
                cell_removed.push(entry);
                continue;
            }
            let anchor = files
                .fragments
                .get(diffctx_base::paths::join_native(&state.root_dir, &entry.file).as_str())
                .and_then(|frags| cell_anchor(frags, &entry));
            match anchor {
                Some(f) if !cell_defs.contains_key(&f.id) => {
                    cores.push(f);
                    cell_defs.insert(&f.id, entry);
                }
                None if over_the_cap.contains(&entry.file) => {}
                _ => cell_apart.push(entry),
            }
        }
        // A definition the facts layer reports no change in, whose hunks are
        // only what a formatter makes (a trailing space, a comma), is layout.
        if query.is_none() {
            // A data member's place is its type's layout: when the type is listed
            // as not set aside, a member that only moved is the type's change and
            // no caller-invisible one of its own, whichever line git calls moved.
            let carried = |core: &Fragment, hunks: &[&diffctx_base::changed_lines::HunkText]| {
                matches!(core.kind, FragmentKind::Variable | FragmentKind::Property)
                    && !hunks.is_empty()
                    && hunks.iter().all(|h| moved_verbatim(h, &state.hunk_texts))
                    && cell_defs.values().chain(&cell_apart).any(|c| {
                        c.not_layout
                            && c.file == rel(state, core.path())
                            && c.lines.0 <= core.start_line()
                            && core.end_line() <= c.lines.1
                            && c.lines != (core.start_line(), core.end_line())
                    })
            };
            for core in owned {
                if cell_defs.contains_key(&core.id) {
                    continue;
                }
                let hunks = hunks_in(core);
                if carried(core, &hunks) {
                    continue;
                }
                if set_aside_by_hunks(&hunks, &state.hunk_texts, None) {
                    let named = cx.told_apart(core, None);
                    if !layout_only.contains(&named) {
                        layout_only.push(named);
                    }
                }
            }
        }
    }
    // A family the run could not resolve: its definitions are named as not
    // determined, never answered by the paths the cells replaced.
    let (cell_lost, kept): (Vec<&Fragment>, Vec<&Fragment>) = std::mem::take(&mut cores)
        .into_iter()
        .partition(|c| cells.lost(&rel(state, c.path())));
    cores = kept;
    let (untraced, not_searched) = {
        let _t = diffctx_base::profile::detail("impact.setup.untraced", "");
        // `own` is taken before the cap: a definition that is not searched still spells its name.
        let own: Vec<super::super::keys::OwnSpan> = cell_defs
            .values()
            .chain(&cell_apart)
            .filter_map(|e| spelled_word(e).map(|name| (e.file.clone(), name.to_string(), e.lines)))
            .chain(
                cores
                    .iter()
                    .filter(|c| !cell_defs.contains_key(&c.id))
                    .map(|c| {
                        let name = spelled_name(c).unwrap_or("");
                        (
                            rel(state, c.path()),
                            name.to_string(),
                            (c.start_line(), c.end_line()),
                        )
                    }),
            )
            .collect();
        let (aside, aside_apart, not_searched) = cap(
            cx,
            &bordering,
            &mut cores,
            &mut cell_defs,
            &mut cell_apart,
            &mut found.changed,
        );
        let removed: Vec<Cow<'_, str>> = cell_removed
            .iter()
            .chain(&cell_apart)
            .filter_map(spelled_word)
            .collect();
        let left: Vec<Cow<'_, str>> = cell_defs
            .values()
            .chain(&cell_apart)
            .flat_map(left_words)
            .collect();
        let untraced = UntracedNamers::build(state, cells, &cores, &removed, &left, &own, analysed);
        cores.extend(aside);
        cell_apart.extend(aside_apart);
        (untraced, not_searched)
    };
    Targets {
        cores,
        cell_defs,
        cell_apart,
        cell_removed,
        cell_untracked,
        cell_unread,
        cell_unmodelled,
        cell_lost,
        not_searched,
        bordering,
        held,
        untraced,
    }
}

/// Keeps `MAX_DEFINITIONS_SEARCHED` of the edited and added definitions that will be searched, those
/// of test files given up first. The first of those left out are listed as never searched, and how
/// many more there are is returned. What is set aside takes none of the bound: it comes back apart,
/// to be listed once the names to search are read. Removed names are searched together, under their
/// own bound.
fn cap<'a>(
    cx: &Impact<'a>,
    bordering: &FxHashSet<&'a FragmentId>,
    cores: &mut Vec<&'a Fragment>,
    defs: &mut FxHashMap<&'a FragmentId, decide::changed::Changed>,
    apart: &mut Vec<decide::changed::Changed>,
    listed: &mut Vec<ChangedSymbol>,
) -> (Vec<&'a Fragment>, Vec<decide::changed::Changed>, usize) {
    if cores.len() + apart.len() <= MAX_DEFINITIONS_SEARCHED {
        return (Vec::new(), Vec::new(), 0);
    }
    let state = cx.state;
    let in_test = |path: &str| diffctx_base::testfiles::is_test_path(Path::new(path));
    cores.sort_by_cached_key(|c| in_test(&rel(state, c.path())));
    apart.sort_by_cached_key(|e| in_test(&e.file));
    let (aside, mut searched): (Vec<&Fragment>, Vec<&Fragment>) =
        std::mem::take(cores).into_iter().partition(|core| {
            let def = defs.get(&core.id);
            definition::only_borders(cx, bordering, core, def)
                || definition::layout_only(cx, &cx.hunks_in(core), def)
        });
    let (aside_apart, mut searched_apart): (Vec<_>, Vec<_>) = std::mem::take(apart)
        .into_iter()
        .partition(|entry| apart::layout_only(cx, entry));
    let dropped = searched.split_off(MAX_DEFINITIONS_SEARCHED.min(searched.len()));
    let room = MAX_DEFINITIONS_SEARCHED - searched.len();
    let dropped_apart = searched_apart.split_off(room.min(searched_apart.len()));
    (*cores, *apart) = (searched, searched_apart);
    let beyond = dropped.len() + dropped_apart.len();
    if beyond == 0 {
        return (aside, aside_apart, 0);
    }
    let stops = [diffctx_snapshot::resource::LimitReason::CandidateLimit];
    state.run.note(stops[0]);
    let unsearched = |file: String, name: Option<String>, lines: String, kind: String| {
        unfinished_symbol(file, name, lines, kind.to_lowercase(), &stops)
    };
    let rows = dropped.iter().map(|core| {
        let name = held_name(core, defs.get(&core.id));
        let kind = format!("{:?}", core.kind);
        unsearched(rel(state, core.path()), name, lines_of(&core.id), kind)
    });
    let rows_apart = dropped_apart.iter().map(|entry| {
        let lines = format!("{}-{}", entry.lines.0, entry.lines.1);
        let kind = format!("{:?}", entry.kind);
        unsearched(entry.file.clone(), entry.symbol(), lines, kind)
    });
    let before = listed.len();
    listed.extend(rows.chain(rows_apart).take(MAX_UNSEARCHED_LISTED));
    for core in dropped {
        defs.remove(&core.id);
    }
    (aside, aside_apart, beyond - (listed.len() - before))
}
