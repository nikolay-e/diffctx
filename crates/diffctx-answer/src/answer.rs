//! What an impact answer says, and what its text may print.
//!
//! The document is [`v2::ImpactV2`]; a renderer prints only facts that document
//! carries, with the presentation parameters of a [`RenderCtx`]. A number it
//! prints is a field of [`Tally`], computed here from the leaves the document
//! stores (rows, folds, the shed ledger), or a view of one list ([`Page`]):
//! never a count taken where it is printed (gh#721).
//!
//! A failed read is never an empty value in this module or its children: the lint
//! that says so is denied here.

#![deny(clippy::disallowed_methods)]

pub mod envelope;
pub mod render;
pub mod v2;

use diffctx_resolve::resolve::Relation;
use diffctx_resolve::vocabulary::{self, Absence};
use rustc_hash::FxHashSet;

use crate::impact::callers::is_code_file;

use v2::{Basis, Bound, Class, Count, Definition, ImpactV2, Row, ShedRows, Standing};

/// What the text of an answer varies by, apart from the answer.
#[derive(Clone, Debug, Default)]
pub struct RenderCtx {
    /// The range as the header names it, when the door knows it better than the
    /// document does (the hook's session edits).
    pub label: Option<String>,
    /// The hook's profile: candidates counted, not listed.
    pub compact: bool,
}

/// An impact document and its totals: what every renderer reads.
pub struct Answer<'a> {
    pub doc: &'a ImpactV2,
    pub ctx: &'a RenderCtx,
    pub tally: Tally,
}

impl<'a> Answer<'a> {
    pub fn of(doc: &'a ImpactV2, ctx: &'a RenderCtx) -> Self {
        Self {
            doc,
            ctx,
            tally: Tally::of(doc),
        }
    }

    /// The files no tier reads that the answer speaks of, for Tier 3 claims no
    /// absence (fj#497, fj#499), how many the listings left out, and whether they
    /// are all it speaks of. Alone: the files it read as text, then the changed,
    /// untracked, deleted and lock files. Beside a tier's bound or a listed
    /// definition: such files of code, its count standing only for the rest.
    pub(crate) fn unmodelled(&self) -> (Vec<&'a str>, usize, bool) {
        let doc = self.doc;
        let inv = &doc.inventory;
        if self.tally.bound.is_some() || self.tally.listed > 0 {
            let listed = |p: &str| (doc.definitions.iter()).any(|d| d.path == p && !d.stopped());
            let files = (inv.changed.items.iter())
                .chain(&inv.untracked.items)
                .chain(&inv.deleted.items)
                .map(String::as_str)
                .filter(|p| unmodelled_code(p) && !listed(p))
                .collect();
            let none_read =
                self.tally.bound.is_none() && doc.definitions.iter().any(Definition::stopped);
            return (files, 0, none_read);
        }
        let unanalysed = &doc.coverage.unanalysed;
        let lists = [&inv.changed, &inv.untracked, &inv.deleted, &inv.lockfiles];
        let mut seen = FxHashSet::default();
        let files = (unanalysed.items.iter().map(|f| f.path.as_str()))
            .chain(lists.into_iter().flat_map(|l| &l.items).map(String::as_str))
            .filter(|p| seen.insert(*p))
            .collect();
        let left_out: usize = lists.into_iter().map(|l| l.total - l.items.len()).sum();
        let left_out = left_out.max(unanalysed.total - unanalysed.items.len());
        (files, left_out, true)
    }
}

impl Answer<'_> {
    /// What the files it read say: nothing outside the diff depends on the change.
    /// Whether the files it did not read could say otherwise is
    /// [`Self::proves_empty`].
    fn reaches_nothing(&self) -> bool {
        let doc = self.doc;
        doc.spelled.is_none()
            && doc.omitted.is_none()
            && doc.definitions.iter().all(v2::Definition::only_in_the_diff)
            && doc.contracts.total == 0
            && doc.stale.total == 0
            && doc
                .deleted_modules
                .items
                .iter()
                .all(|m| !m.dynamic_import && m.importers.is_empty())
            && doc.named.by_path.total == 0
            && doc.named.by_key.total == 0
            && doc.named.key_searches.is_empty()
            && doc.named.collections.total == 0
            && self.tally.shed == 0
            && doc.inventory.lockfiles.total == 0
    }

    /// The files it read reach nothing outside the diff, and the only thing keeping
    /// that from being `empty` is files the run withheld: what a withheld file
    /// names is unknown, so the answer says what was not read instead of "reaches
    /// nothing" (#464, gh#713). A limit or an unanalysed file leaves the answer as
    /// it was.
    pub fn withheld_only(&self) -> bool {
        let doc = self.doc;
        doc.inventory.withheld > 0
            && doc.coverage.limits.is_empty()
            && doc.coverage.unanalysed.total == 0
            && self.reaches_nothing()
    }

    /// The one rule for `empty` (#505): nothing outside the diff depends on the
    /// change, no contract moved, and nothing was cut, left unread or capped. It is
    /// an absence claim, so it holds only with the witness: every changed
    /// definition's search was complete, and so was the run's scope and its read of
    /// the changed files.
    pub fn proves_empty(&self) -> bool {
        self.reaches_nothing()
            && self.doc.coverage.scope.complete()
            && self.doc.coverage.unanalysed.total == 0
            && !self.deletes_unmodelled_code()
    }

    /// A deleted file of code no tier reads: what called it was never searched, so
    /// its callers are unknown, never none (fj#408, fj#499).
    fn deletes_unmodelled_code(&self) -> bool {
        (self.doc.inventory.deleted.items.iter()).any(|p| unmodelled_code(p))
    }
}

fn unmodelled_code(path: &str) -> bool {
    absence_of(path) == Some(Absence::Never) && is_code_file(path)
}

/// What a row states, apart from the definition the document lists it under.
///
/// Two rows with one key are one fact said twice. The one place that says what
/// a fact is; `tests/support/fact_keys.rs` states it again over the printed JSON.
#[derive(PartialEq, Eq, Hash)]
pub enum FactKey<'a> {
    /// A line spells the name of a changed definition and no cell binds it: one
    /// fact whichever of the definitions of that name it was found for.
    Word {
        word: &'a str,
        path: &'a str,
        at: String,
    },
    /// Files in view spell the name and were not read whole.
    Unread {
        word: &'a str,
        path: &'a str,
        at: Option<u32>,
    },
    /// A use of one definition.
    Use {
        definition: (&'a str, Option<&'a str>, &'a str),
        path: &'a str,
        symbol: Option<&'a str>,
        lines: &'a str,
        sites: &'a [u32],
        class: Class,
        kind: Option<&'a str>,
        standing: Standing,
    },
}

impl<'a> FactKey<'a> {
    pub fn of_row(def: &'a Definition, row: &'a Row) -> Self {
        if row.standing == Standing::Name {
            // The line a word match cites: its first site, else where its function starts.
            let at = row.sites.first().map_or_else(
                || row.lines.split('-').next().unwrap_or("").to_string(),
                ToString::to_string,
            );
            return Self::Word {
                word: def.word(),
                path: &row.path,
                at,
            };
        }
        Self::Use {
            definition: (&def.path, def.symbol.as_deref(), &def.lines),
            path: &row.path,
            symbol: row.symbol.as_deref(),
            lines: &row.lines,
            sites: &row.sites,
            class: row.class,
            kind: row.kind.as_deref(),
            standing: row.standing,
        }
    }
}

/// Keeps the first row of each fact.
///
/// The definitions of one name are searched one after the other, and the line that spells the name is found for each of
/// them: the later rows are the same fact, with the same fragment and the same
/// site, so the first definition's row stays and the rest are dropped (never at
/// render: the totals count rows).
pub fn one_row_per_fact(definitions: &mut [Definition]) {
    let (mut seen, mut first) = (FxHashSet::default(), Vec::new());
    for def in definitions.iter() {
        for row in &def.rows {
            first.push(seen.insert(FactKey::of_row(def, row)));
        }
        for file in &def.missed_in {
            first.push(seen.insert(FactKey::Unread {
                word: def.word(),
                path: &file.path,
                at: file.lines.first().copied(),
            }));
        }
    }
    let mut first = first.into_iter();
    for def in definitions {
        def.rows.retain(|_| first.next() == Some(true));
        def.missed_in.retain(|_| first.next() == Some(true));
    }
}

/// The totals of an impact document.
#[derive(Clone, Copy, Debug)]
pub struct Tally {
    /// Every changed definition the answer stands for, listed or shed.
    pub definitions: usize,
    /// Callers found, listed, folded or shed, word matches and possible ones apart;
    /// exact only when the run's scope and every search of calls were complete.
    pub callers: Count,
    /// Possible callers, listed, folded or shed.
    pub possible: usize,
    /// Callers no static test link reaches, listed or shed.
    pub untested_callers: usize,
    /// Callers the folding table says the change cannot have affected.
    pub folded_callers: usize,
    /// Word matches, listed or shed: no callers, and no zero either.
    pub textual: usize,
    /// Of those, the ones the cap shed.
    pub shed_textual: usize,
    /// Definitions whose callers the run stopped before determining.
    pub undetermined: usize,
    /// Rows the cap shed from definitions still listed.
    pub shed_from_listed: usize,
    /// Rows the cap shed, from listed definitions and from shed ones.
    pub shed: usize,
    /// Definitions in the document, the omitted entry among them.
    pub listed: usize,
    /// Changed files, listed or not, deleted ones and lock files included.
    pub changed_files: usize,
    pub deleted_files: usize,
    /// Untracked files, listed or not.
    pub untracked: usize,
    /// Reads by collection name, listed or not.
    pub collection_reads: usize,
    /// Files the run did not read as code, by what became of them.
    pub not_analysed: usize,
    pub analysed_in_part: usize,
    pub not_followed: usize,
    pub outside_definitions: usize,
    /// What the answer's absence claims rest on; none when it makes none.
    pub(crate) bound: Option<Bound>,
    /// Files naming a changed file by path or key that the cap emptied of rows while a
    /// definition still lists one: counted in the trailer, under no heading of their
    /// own, so they never cost a caller its row (fj#342): those naming a changed path,
    /// and those naming a changed key or value.
    pub(crate) named_dropped: (usize, usize),
    /// The trailer counts those files in the short form: the cap cannot fit its words.
    pub(crate) named_short: bool,
}

impl Tally {
    pub(crate) fn model_note(&self) -> &'static str {
        if self.bound == Some(Bound::Model) {
            " (heuristic model)"
        } else {
            ""
        }
    }

    pub fn of(doc: &ImpactV2) -> Self {
        let defs = &doc.definitions;
        let rows = || defs.iter().flat_map(|d| d.rows.iter());
        let caller = |r: &&v2::Row| r.is_caller();
        let folded = |untyped: bool| -> usize {
            defs.iter()
                .flat_map(|d| d.folded.iter())
                .filter(|f| (f.rule == "untyped-receiver") == untyped)
                .map(|f| f.count.n)
                .sum()
        };
        let omitted: ShedRows = doc
            .omitted
            .as_ref()
            .map_or_else(ShedRows::default, |o| o.shed);
        let shed = |pick: fn(&ShedRows) -> usize| -> usize {
            defs.iter().map(|d| pick(&d.shed)).sum::<usize>() + pick(&omitted)
        };
        let folded_callers = folded(false);
        let callers = rows().filter(caller).count() + folded_callers + shed(|s| s.resolved);
        let reason = |reason: &str| {
            doc.coverage
                .unanalysed
                .items
                .iter()
                .filter(|f| f.reason == reason)
                .count()
        };
        let analysed_in_part = reason("parse_partial");
        let not_followed = reason("content_untraced") + doc.coverage.untraced_omitted;
        let outside_definitions = reason(crate::impact::unanalysed::OUTSIDE_DEFINITIONS);
        // A count is exact over what was traced: a lock file, a file only searched
        // for its path or keys, and one read in part or not at all hold callers
        // the count never saw.
        let untraced = doc.inventory.lockfiles.total
            + doc
                .coverage
                .unanalysed
                .total
                .saturating_sub(outside_definitions)
            + doc.named.key_searches.len();
        let whole = doc.coverage.scope.complete()
            && defs.iter().all(|d| d.coverage.calls.complete())
            && doc.omitted.as_ref().is_none_or(|o| o.incomplete == 0)
            && untraced == 0;
        let bound = bound_of(doc);
        let changed_files = doc.inventory.changed.total
            + doc.inventory.deleted.total
            + doc.inventory.lockfiles.total;
        // Whole, but over the model: a count is no more than the model found.
        let basis = match (whole, bound) {
            (false, _) => Basis::Unread,
            (true, Some(Bound::Precise)) => Basis::Searched,
            (true, None) if changed_files == 0 => Basis::Searched,
            (true, _) => Basis::Bounded,
        };
        let shed_from_listed: usize = defs.iter().map(|d| d.shed.total()).sum();
        Self {
            definitions: defs.len() + doc.omitted.as_ref().map_or(0, |o| o.definitions.total),
            callers: Count { n: callers, basis },
            possible: rows().filter(|r| r.standing == Standing::Candidate).count()
                + folded(true)
                + shed(|s| s.candidate),
            untested_callers: rows().filter(|r| r.without_link()).count() + shed(|s| s.untested),
            folded_callers,
            textual: rows().filter(|r| r.standing == Standing::Name).count()
                + (defs.iter().flat_map(|d| &d.missed_in))
                    .filter(|f| !f.lines.is_empty())
                    .count()
                + shed(|s| s.name),
            shed_textual: shed(|s| s.name),
            undetermined: defs.iter().filter(|d| d.stopped()).count() + doc.coverage.not_searched,
            shed_from_listed,
            shed: shed_from_listed + omitted.total(),
            listed: defs.len() + usize::from(doc.omitted.is_some()),
            changed_files,
            deleted_files: doc.inventory.deleted.total,
            untracked: doc.inventory.untracked.total,
            collection_reads: doc.named.collections.total,
            not_analysed: doc.coverage.unanalysed.total
                - analysed_in_part
                - not_followed
                - outside_definitions,
            analysed_in_part,
            not_followed,
            outside_definitions,
            bound,
            named_dropped: named_dropped(doc),
            named_short: false,
        }
    }

    /// The totals as the document states them.
    pub fn summary(&self, traced: usize) -> v2::Summary {
        v2::Summary {
            definitions: self.definitions,
            callers: self.callers,
            possible: self.possible,
            folded: self.folded_callers,
            shed: self.shed,
            untested_callers: self.untested_callers,
            files: self.changed_files,
            traced,
            bound: self.bound,
        }
    }
}

/// What a named-by section the cap emptied counts, while a definition still lists a
/// row. With no row listed the count keeps its heading: an answer never says nothing.
fn named_dropped(doc: &ImpactV2) -> (usize, usize) {
    if doc.definitions.iter().all(|d| d.rows.is_empty()) {
        return (0, 0);
    }
    let bare = |by: &v2::Listing<crate::impact::output::PathReference>| {
        if by.items.is_empty() { by.total } else { 0 }
    };
    (bare(&doc.named.by_path), bare(&doc.named.by_key))
}

/// The weakest backing of the files the answer's counts and absences are stated
/// about: the definitions whose search was whole, with callers or without, listed
/// or apart, and every changed or deleted file a tier names. A claim the answer makes of
/// several languages is only as strong as the weakest, and a language no tier names
/// is never stronger than the model: one resolved caller does not lift the bound.
fn bound_of(doc: &ImpactV2) -> Option<Bound> {
    let listed = (doc.definitions.iter())
        .filter(|d| d.complete())
        .map(|d| d.path.as_str());
    let shed = (doc.omitted.iter().flat_map(|o| &o.definitions.items))
        .filter(|d| !d.incomplete)
        .map(|d| d.def.path.as_str());
    let apart = (doc.unlisted.no_caller.items.iter()).map(|u| u.def.path.as_str());
    let changed = (doc.inventory.changed.items.iter())
        .chain(&doc.inventory.untracked.items)
        .chain(&doc.inventory.deleted.items)
        .map(String::as_str)
        .filter(|p| absence_of(p) > Some(Absence::Never));
    let weakest = listed
        .chain(shed)
        .chain(apart)
        .chain(changed)
        .filter_map(absence_of)
        .min()?;
    Some(if weakest == Absence::Stated {
        Bound::Precise
    } else {
        Bound::Model
    })
}

/// The weakest backing of an absence stated about one file, over every kind of use.
pub(crate) fn absence_of(path: &str) -> Option<Absence> {
    (Relation::ALL.into_iter())
        .map(|r| vocabulary::absence_strength(path, vocabulary::kind_of_use(r)))
        .min()
}

/// One list read a page at a time: the first `cap` of its items, and what is left
/// of it, the items the list lost elsewhere (`omitted`) counted in. The only place
/// a list's length is taken for a renderer.
pub struct Page<'a, T> {
    pub shown: &'a [T],
    /// Every item the list stands for, shown or not.
    pub total: usize,
}

impl<'a, T> Page<'a, T> {
    pub fn of(items: &'a [T], cap: usize, omitted: usize) -> Self {
        let shown = &items[..items.len().min(cap)];
        Self {
            shown,
            total: items.len() + omitted,
        }
    }

    /// Items not shown.
    pub fn rest(&self) -> usize {
        self.total - self.shown.len()
    }
}
