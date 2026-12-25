//! The header, the tail and the sentences of an impact answer's Markdown, over the v2
//! document alone: a writer takes an [`Answer`], which holds no internal answer, so
//! a number printed is a [`Tally`] field, a ledger of the document or a [`Page`]
//! of one list (gh#721).
#![deny(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::envelope::DisplayPath;
use super::v2::unlisted::Unreached;
use super::v2::{Basis, Bound, DefRef, Gap, GuardState, How, ImpactV2, Listing, Range, Standing};
use super::{Answer, Page};
use crate::decide::gap::{Site, Via, first_of};
use crate::impact::callers::is_document;
use crate::impact::output::{REDACTED, reason_names, stops_of};
use crate::impact::symbol::{MAX_TEXTUAL_SHOWN, MAX_UNTESTED_NAMED, TEXTUAL_MATCH};
use crate::impact::unanalysed::OUTSIDE_DEFINITIONS;
use crate::impact::{MAX_REMOVED_NAME_HITS, MAX_TEST_HOPS, UNANALYSED_EXAMPLES};
use diffctx_snapshot::resource::LimitReason;

/// A definition as the text names it: `path::symbol (lines)`, or `path:lines`,
/// the path escaped for a line.
pub fn place(path: &str, symbol: Option<&str>, lines: &str) -> String {
    placed(DisplayPath(path), symbol, lines)
}

/// The same with the raw path: the labels the model carries, parsed back into
/// definitions, never the escaped ones.
pub(crate) fn raw_place(path: &str, symbol: Option<&str>, lines: &str) -> String {
    placed(path, symbol, lines)
}

fn placed(path: impl std::fmt::Display, symbol: Option<&str>, lines: &str) -> String {
    match symbol {
        Some(symbol) => format!("{path}::{symbol} ({lines})"),
        None => format!("{path}:{lines}"),
    }
}

/// A definition by its name alone, or the file.
pub(crate) fn named(path: &str, symbol: Option<&str>) -> String {
    let path = DisplayPath(path);
    symbol.map_or_else(|| path.to_string(), |s| format!("{path}::{s}"))
}

fn named_or_path(symbol: Option<&str>, path: &str) -> String {
    symbol.map_or_else(|| DisplayPath(path).to_string(), str::to_string)
}

pub fn label(def: &DefRef) -> String {
    place(&def.path, def.symbol.as_deref(), &def.lines)
}

/// A definition listed apart, with its role when it has one.
fn unreached(item: &Unreached) -> String {
    match &item.role {
        Some(role) => format!("{} \u{2014} {role}", label(&item.def)),
        None => label(&item.def),
    }
}

/// The candidate uses a gap names, each kind in its own words, then the count of
/// the rest.
fn candidates(name: &str, uses: usize, sites: &[Site]) -> String {
    let at = |via| -> Vec<String> {
        (sites.iter().filter(|s| s.via == via))
            .map(|s| format!("{}:{}", DisplayPath(&s.path), s.line))
            .collect()
    };
    let (calls, embedded) = (at(Via::Call), at(Via::Embedded));
    let mut parts: Vec<String> = Vec::new();
    if !calls.is_empty() {
        parts.push(format!("possibly called from {}", calls.join(", ")));
    }
    for (reads, dot) in [(at(Via::Read), "."), (at(Via::Unbound), "")] {
        if !reads.is_empty() {
            parts.push(format!(
                "{} read(s) of `{dot}{name}` that may be of another `{name}` ({})",
                reads.len(),
                reads.join(", ")
            ));
        }
    }
    if !embedded.is_empty() {
        let at = embedded.join(", ");
        parts.push(format!("{at} runs code naming it that is not analysed"));
    }
    if sites.is_empty() {
        return format!("{uses} use(s) of `{name}` that may be of another `{name}`");
    }
    if uses > sites.len() {
        let more = uses - sites.len();
        parts.push(format!("and {more} more"));
    }
    parts.join("; ")
}

/// What a gap says of a definition whose callers are not resolved. The wording of
/// the answer's own reasons (a name on too many lines, reads through a receiver
/// nothing types, a member of a trait) is theirs; any other gap is a limit of the
/// search, said as one.
pub fn gap_sentence(gap: &Gap) -> String {
    let limit = |gap: &Gap| format!("{gap}, so finding none does not mean there are none");
    match gap {
        Gap::Unlanded { name, uses, .. } if *uses > MAX_REMOVED_NAME_HITS => {
            format!(
                "`{name}` is a whole word on {uses} or more lines of code; too common to trace by name"
            )
        }
        Gap::Unlanded { name, uses, sites } => candidates(name, *uses, sites),
        Gap::Unpaired { name } => format!(
            "`{name}` has more than one counterpart on the other side of the range, so what changed in it is not determined and finding no callers does not mean there are none"
        ),
        Gap::Stopped { reasons } => format!(
            "the run stopped ({}) before the search for this definition finished, so the callers listed are a lower bound and finding none does not mean there are none",
            reason_names(reasons)
        ),
        Gap::Dispatched { via } => format!(
            "implements `{via}`; calls through `dyn {via}` or a generic bound are not resolved"
        ),
        Gap::Ambiguous {
            name,
            definitions,
            language,
        } => format!(
            "`{name}` is ambiguous: {definitions} {language} definitions and nothing tells them apart, so callers outside its own file are not resolved"
        ),
        Gap::NotModelled { language } => format!(
            "names in {language} are not resolved: calls in its own file and through its types are not traced, so finding none does not mean there are none"
        ),
        Gap::Overridable { via } => {
            format!("calls through {via} are not traced, and no direct caller was found")
        }
        Gap::Untracked {
            name: Some(name), ..
        } => format!(
            "`{name}` is not a tracked definition here (a block-scoped binding); its uses are not resolved"
        ),
        other => limit(other),
    }
}

/// The range as the header says it.
fn range_label(range: &Range) -> String {
    let tree = |tree: &str| tree.chars().take(10).collect::<String>();
    match (range.spec.as_deref(), range.index_tree.as_deref()) {
        // `A..T` names a tree its caller built — the hook's set of edited files —
        // which is no more the index than any other tree (#463).
        (Some(spec), Some(t)) if !diffctx_snapshot::snapshot::is_staged_keyword(spec) => {
            format!("the snapshot tree {}", tree(t))
        }
        (_, Some(t)) => format!("staged changes (index tree {})", tree(t)),
        (None | Some("HEAD"), None) => "uncommitted changes".to_string(),
        (Some(spec), None) => spec.to_string(),
    }
}

/// A heading and its first `shown` lines; the rest, `omitted` included, is a
/// count. The heading prints whenever something is counted, so an omitted count
/// never sits under another list's heading (#451).
fn list(out: &mut String, heading: &str, lines: &[String], shown: usize, omitted: usize) {
    let page = Page::of(lines, shown, omitted);
    if page.total == 0 {
        return;
    }
    // A heading over nothing but a count is one line: the count is the item.
    if page.shown.is_empty() {
        let _ = writeln!(out, "{heading} {} not listed", page.rest());
        return;
    }
    let _ = writeln!(out, "{heading}");
    for line in page.shown {
        let _ = writeln!(out, "  - {line}");
    }
    if page.rest() > 0 {
        let _ = writeln!(out, "  - and {} more", page.rest());
    }
}

/// A named-by section: one the cap emptied of rows keeps no heading while a caller
/// is listed, its count is in the trailer (fj#342).
fn named_listed<T>(
    out: &mut String,
    a: &Answer,
    heading: &str,
    listing: &Listing<T>,
    shown: usize,
    line: impl Fn(&T) -> String,
) {
    if a.tally.named_dropped == (0, 0) || !listing.items.is_empty() {
        listed(out, heading, listing, shown, line);
    }
}

/// The lines of a listing, formatted, with what it omits.
fn listed<T>(
    out: &mut String,
    heading: &str,
    listing: &Listing<T>,
    shown: usize,
    line: impl Fn(&T) -> String,
) {
    let lines: Vec<String> = listing.items.iter().map(line).collect();
    list(out, heading, &lines, shown, listing.omitted());
}

/// The caller count as far as it is known: symbols whose callers could not be
/// resolved, or a run that stopped early, make a zero no finding (#387).
fn callers_phrase(a: &Answer, scope: &str) -> String {
    let doc = a.doc;
    let tally = &a.tally;
    let callers = tally.callers.n;
    // A folded call is still a caller: the count names the share the change cannot
    // have affected.
    let folded_note = if tally.folded_callers > 0 {
        format!(" ({} folded as not affected)", tally.folded_callers)
    } else {
        String::new()
    };
    let beside = (doc.definitions.iter())
        .flat_map(|d| d.rows.iter().filter(|r| r.is_caller() && r.path == d.path))
        .count();
    let folded_note = match beside {
        0 => folded_note,
        n => format!(" ({n} in the file of the definition){folded_note}"),
    };
    // Nothing was traced: a count of zero would count what no one looked for.
    if doc.summary.traced == 0
        && !doc.unlisted.layout_only.items.is_empty()
        && tally.listed == 0
        && doc.coverage.limits.is_empty()
    {
        return "callers not traced: only comments, formatting or position changed".to_string();
    }
    // A document has no callers to leave unresolved: whoever reads it names its
    // path, and such lines are rows of their own (fj#558).
    let of_no_tier = a.unmodelled();
    if let (files, 0, true) = &of_no_tier {
        if !files.is_empty() && files.iter().all(|p| is_document(p)) && tally.listed == 0 {
            return "callers not traced: only documents changed".to_string();
        }
    }
    let stops: Vec<LimitReason> = stops_of(&doc.coverage.limits);
    let mut unresolved: Vec<String> = doc
        .definitions
        .iter()
        .filter(|d| {
            !d.stopped()
                && d.gaps.iter().any(|g| match g {
                    Gap::Unaccounted { reason, .. } => callers == 0 && reason.lists_the_file(),
                    _ => true,
                })
        })
        .map(|d| named_or_path(d.symbol.as_deref(), &d.path))
        .chain(
            doc.omitted
                .iter()
                .flat_map(|o| &o.definitions.items)
                .filter(|d| d.incomplete)
                .map(|d| named_or_path(d.def.symbol.as_deref(), &d.def.path)),
        )
        .collect();
    // The cap names only the first shed definitions; the others whose search was
    // open are counted.
    let unnamed_open = doc.omitted.as_ref().map_or(0, |o| {
        o.incomplete
            .saturating_sub(o.definitions.items.iter().filter(|d| d.incomplete).count())
    });
    let open = unresolved.len() + unnamed_open;
    // Two definitions of one name count twice and are named once.
    let mut seen = std::collections::HashSet::new();
    unresolved.retain(|n| seen.insert(n.clone()));
    let unresolved_names = {
        let names: Vec<String> = unresolved.iter().map(|n| format!("`{n}`")).collect();
        match names.as_slice() {
            [] => format!("{unnamed_open} definition(s)"),
            names => first_of(names, 3, unnamed_open),
        }
    };
    let only_open = stops.is_empty()
        && callers == 0
        && open > 0
        && (tally.possible > 0 || open + tally.undetermined >= tally.definitions);
    // No zero is said of a file no tier reads (fj#499).
    let (unmodelled, beside) = {
        let (files, left_out, alone) = of_no_tier;
        let files: Vec<_> = (files.iter())
            .filter(|p| !is_document(p))
            .map(|p| format!("`{}`", DisplayPath(p)))
            .collect();
        let files = (!files.is_empty()).then(|| first_of(&files, 3, left_out));
        if alone { (files, None) } else { (None, files) }
    };
    let mut phrase = if !stops.is_empty() {
        // A run that stopped has counted what it reached, not what there is: the
        // count is a lower bound and the definitions it never finished are named as
        // such, never counted as callers-free.
        match (callers, &unmodelled) {
            (0, Some(files)) => format!(
                "callers unresolved for {files} before the run stopped ({})",
                reason_names(&stops)
            ),
            (0, None) => format!(
                "no caller found before the run stopped ({}){}",
                reason_names(&stops),
                tally.model_note()
            ),
            (n, _) => format!(
                "{n} caller(s){scope}{folded_note} found before the run stopped ({})",
                reason_names(&stops)
            ),
        }
    } else if only_open {
        format!("callers unresolved for {unresolved_names}")
    } else if let (0, Some(files)) = (callers, &unmodelled) {
        format!("callers unresolved for {files}")
    } else {
        // A count of nothing is an absence: said as one only with the scope whole.
        let model = tally.model_note();
        match (tally.callers.basis, callers) {
            (Basis::Unread, 0) if !doc.coverage.limits.is_empty() => {
                format!("no caller found{scope} in a partial run{model}")
            }
            (Basis::Unread, 0) if scope.ends_with("analysed files") => {
                format!("no caller found{scope}{model}")
            }
            (Basis::Unread, 0) => format!("no caller found{scope} in the analysed scope{model}"),
            // A count without its witness is the least there are: said as that.
            (Basis::Unread, n) => format!("at least {n} caller(s){scope}{folded_note}"),
            (Basis::Bounded | Basis::Searched, n) => {
                format!("{n} caller(s){scope}{folded_note}{model}")
            }
        }
    };
    if tally.undetermined > 0 && (only_open || !stops.is_empty()) {
        let _ = write!(
            phrase,
            ", callers not determined for {} changed definition(s)",
            tally.undetermined
        );
    }
    if open > 0 && !only_open {
        let _ = write!(phrase, ", callers unresolved for {unresolved_names}");
    }
    if let Some(files) = beside {
        let _ = write!(phrase, ", callers unresolved for {files}");
    }
    // Word matches are no callers, and no zero either: they are counted where the
    // reader looks first.
    if tally.textual > 0 {
        phrase.push_str(&format!(
            ", {} named only textually (not resolved)",
            tally.textual
        ));
    }
    if stops.is_empty() && !doc.coverage.limits.is_empty() && callers > 0 {
        phrase.push_str(" found in a partial run");
    }
    phrase
}

/// Which changed files were read as text and why: their callers, the definitions in
/// them and the contracts they move are all missing from the counts above, and the
/// reader has to know that to read a zero (#454).
pub fn unanalysed(out: &mut String, doc: &ImpactV2) {
    let files = &doc.coverage.unanalysed;
    let partial = |f: &&crate::impact::output::UnanalysedFile| f.reason == "parse_partial";
    let untraced = |f: &&crate::impact::output::UnanalysedFile| f.reason == "content_untraced";
    let outside = |f: &&crate::impact::output::UnanalysedFile| f.reason == OUTSIDE_DEFINITIONS;
    let line = |group: Vec<&crate::impact::output::UnanalysedFile>, lead: &str, more: usize| {
        if group.is_empty() {
            return None;
        }
        let mut groups: Vec<(Option<&str>, &str, Vec<String>)> = Vec::new();
        for f in group {
            let shown = match f.lines.first() {
                Some(l) if f.reason == "parse_partial" => {
                    format!("{}:{l}", DisplayPath(&f.path))
                }
                _ => DisplayPath(&f.path).to_string(),
            };
            match groups
                .iter_mut()
                .find(|(l, r, _)| *l == f.language && *r == f.reason)
            {
                Some((_, _, paths)) => paths.push(shown),
                None => groups.push((f.language, f.reason, vec![shown])),
            }
        }
        let groups: Vec<String> = groups
            .into_iter()
            .map(|(language, reason, paths)| {
                let why = diffctx_facts::parsers::unanalysed_text(reason);
                let page = Page::of(&paths, UNANALYSED_EXAMPLES, 0);
                let examples = page.shown.join(", ");
                let rest = if page.rest() > 0 { ", …" } else { "" };
                let why = if reason == "content_untraced" {
                    String::new()
                } else {
                    format!(" ({why})")
                };
                // A file outside code with no language is no code (#626).
                let kind = if reason == "content_untraced" {
                    "other"
                } else {
                    "code"
                };
                format!(
                    "{} {}{why}: {examples}{rest}",
                    page.total,
                    language.unwrap_or(kind),
                )
            })
            .collect();
        let more = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        Some(format!("({lead}: {}{more})", groups.join("; ")))
    };
    let whole: Vec<_> = files
        .items
        .iter()
        .filter(|f| !partial(f) && !untraced(f) && !outside(f))
        .collect();
    let spans: Vec<String> = files
        .items
        .iter()
        .filter(outside)
        .map(|f| {
            let runs: Vec<String> = f
                .lines
                .chunks(2)
                .map(|run| format!("{}–{}", run[0], run.last().copied().unwrap_or(run[0])))
                .collect();
            format!("{}:{}", DisplayPath(&f.path), runs.join(", "))
        })
        .collect();
    if !spans.is_empty() {
        let _ = writeln!(
            out,
            "(changed code outside any tracked definition, whose effect is not traced: {})",
            spans.join("; ")
        );
    }
    let parts: Vec<_> = files.items.iter().filter(partial).collect();
    let content: Vec<_> = files.items.iter().filter(untraced).collect();
    for text in [
        line(
            whole,
            "not analysed — definitions, callers and tests in them are not counted",
            files.omitted() - doc.coverage.untraced_omitted,
        ),
        line(
            parts,
            "analysed only in part — what sits on the lines the parse broke on is not counted",
            0,
        ),
        line(
            content,
            "not followed — only lines naming these files by path were searched; search for the keys and values the change touched",
            doc.coverage.untraced_omitted,
        ),
    ]
    .into_iter()
    .flatten()
    {
        let _ = writeln!(out, "{text}");
    }
    let unsearched = &doc.coverage.keys_unsearched_in;
    if !unsearched.is_empty() {
        let paths: Vec<String> = (unsearched.iter())
            .map(|p| DisplayPath(p).to_string())
            .collect();
        let _ = writeln!(
            out,
            "(key search capped: not every key and value changed in {} file(s) was searched: {})",
            paths.len(),
            first_of(&paths, UNANALYSED_EXAMPLES, 0)
        );
    }
}

/// The first line, and what the run left unread or partial.
pub fn header(out: &mut String, a: &Answer) {
    let doc = a.doc;
    let tally = &a.tally;
    let range = a
        .ctx
        .label
        .clone()
        .unwrap_or_else(|| range_label(&doc.range));
    let callers = tally.callers.n;
    let possible = tally.possible;
    // Labelled, and only beside a caller: "0 without a static test link" next to
    // the definitions' count read as both 0 and N untested (#493).
    let mut guard_summary = String::new();
    if doc.tests.known && callers > 0 {
        let open = (doc.definitions.iter().flat_map(|d| &d.rows))
            .filter(|r| r.is_caller() && r.guard.state == GuardState::NotEstablished)
            .count();
        // "0 without a link" over a search that stayed open reads as covered (gh#720).
        if tally.untested_callers > 0 || open == 0 {
            let _ = write!(
                guard_summary,
                ", {} caller(s) without a static test link",
                tally.untested_callers
            );
        }
        if open > 0 {
            let _ = write!(
                guard_summary,
                ", {open} caller(s) with tests not established"
            );
        }
    }
    if possible > 0 {
        guard_summary.push_str(&format!(", {possible} possible"));
    }
    if doc.tests.known && doc.tests.definitions_without_link.n > 0 {
        guard_summary.push_str(&format!(
            ", {} changed definition(s) without a static test link",
            doc.tests.definitions_without_link.n
        ));
    }
    // Withheld files matter where they could hide the answer: a changed file, or a
    // symbol with no caller yet. A symbol that has callers is answered, and the
    // count on every lookup taught skipping (#656).
    let withheld_count = if doc.symbol.is_some() && callers + possible > 0 {
        0
    } else {
        doc.inventory.withheld
    };
    let withheld = |what: &str| -> String {
        let left_out = format!("{what} withheld by ignore rules");
        [
            (withheld_count, left_out.as_str()),
            (tally.not_analysed, "not analysed"),
            (
                tally.outside_definitions,
                "with changed code outside any tracked definition",
            ),
            (tally.analysed_in_part, "analysed only in part"),
            (tally.not_followed, "not followed"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, why)| format!(", {n} {why}"))
        .collect()
    };
    match &doc.symbol {
        Some(symbol) => {
            let _ = writeln!(
                out,
                "diffctx impact for symbol {symbol}: {} definition(s){}, {}{guard_summary}",
                tally.definitions,
                withheld("file(s) naming it"),
                callers_phrase(a, ""),
            );
        }
        None => {
            let _ = writeln!(
                out,
                "diffctx impact for {range}: {} changed file(s){}{}{}, {}{}{guard_summary}",
                tally.changed_files,
                if tally.deleted_files == 0 {
                    String::new()
                } else {
                    format!(" ({} deleted)", tally.deleted_files)
                },
                match tally.untracked {
                    0 => String::new(),
                    n => format!(", {n} untracked (analysed)"),
                },
                withheld("file(s)"),
                callers_phrase(
                    a,
                    if doc.coverage.unanalysed.items.is_empty() {
                        " outside the diff"
                    } else {
                        " outside the diff in the analysed files"
                    }
                ),
                match tally.collection_reads {
                    0 => String::new(),
                    n => format!(", {n} read(s) by collection name"),
                },
            );
        }
    }
    unanalysed(out, doc);
    if withheld_count > 0 {
        let _ = writeln!(
            out,
            "(the withheld files were not read: calls and tests in them are not counted)"
        );
    }
    if !doc.coverage.limits.is_empty() {
        let _ = writeln!(
            out,
            "(partial: {}; callers may be missing)",
            reason_names(&doc.coverage.limits)
        );
    }
    for gap in &doc.coverage.scope.gaps {
        if matches!(gap, Gap::UnreadDirectories { .. }) {
            let _ = writeln!(out, "({gap}: callers in them are not counted)");
        }
    }
}

/// Definitions only comments, formatting or position changed.
pub fn layout_only(out: &mut String, a: &Answer) {
    listed(
        out,
        "Changed only in comments, formatting or position, which no caller sees (callers not traced):",
        &a.doc.unlisted.layout_only,
        MAX_UNTESTED_NAMED,
        label,
    );
}

fn untested(out: &mut String, a: &Answer) {
    let doc = a.doc;
    // With no test in view there is no link to be missing: the lists still name
    // the definitions, and say only what the search found.
    let link = if doc.tests.known {
        ", no static test link"
    } else {
        ""
    };
    // Without a complete scope, no caller found is all the run can say.
    let uncalled = if doc.coverage.scope.complete() {
        match a.tally.bound {
            Some(Bound::Model) => format!(
                "Changed, no static caller found among the candidates (heuristic model){link}:"
            ),
            _ => format!("Changed, nothing calls them{link}:"),
        }
    } else {
        let why: Vec<String> = doc
            .coverage
            .scope
            .gaps
            .iter()
            .map(ToString::to_string)
            .collect();
        format!(
            "Changed, no caller found in the analysed scope{} ({}){link}:",
            a.tally.model_note(),
            why.join("; ")
        )
    };
    listed(
        out,
        &uncalled,
        &doc.unlisted.no_caller,
        MAX_UNTESTED_NAMED,
        unreached,
    );
    listed(
        out,
        &format!("Changed, called only from inside the diff{link}:"),
        &doc.unlisted.called_in_diff,
        MAX_UNTESTED_NAMED,
        unreached,
    );
}

/// The definitions nothing calls and the ones a runner or a framework enters.
pub fn untested_unlisted(out: &mut String, a: &Answer) {
    untested(out, a);
    listed(
        out,
        "Changed, no traced caller: entered by a runner or the framework, or in a test file:",
        &a.doc.unlisted.entered_by,
        MAX_UNTESTED_NAMED,
        |e| format!("{} \u{2014} {}", label(&e.def), e.role),
    );
}

/// Word matches, listed as text and never counted as callers, and the files of a
/// group listed with no line: never searched, so whether they spell the name is
/// not known (gh#1017): one row for the files of one reason (gh#1120).
fn textual_rows(doc: &ImpactV2) -> (Vec<String>, Vec<String>) {
    let mut rows = Vec::new();
    let mut unread: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for d in &doc.definitions {
        let named = DisplayPath(d.word()).to_string();
        // A reader of a renamed definition may spell the name it left: the hit does
        // not say which word it holds.
        let spelling = if d
            .change
            .as_ref()
            .is_some_and(|c| c.origin.as_deref() == Some("renamed"))
        {
            format!("{named} or the name it left")
        } else {
            named.clone()
        };
        for r in d.rows.iter().filter(|r| r.standing == Standing::Name) {
            let at = r.sites.first().map_or(String::new(), |l| format!(":{l}"));
            rows.push(format!("{}{at} names {named}", DisplayPath(&r.path)));
        }
        for f in &d.missed_in {
            let why = diffctx_facts::parsers::unanalysed_text(f.reason);
            match f.lines.first() {
                Some(l) => rows.push(format!(
                    "{}:{l} names {spelling} ({why})",
                    DisplayPath(&f.path)
                )),
                None => {
                    let files = unread.entry(why).or_default();
                    files.insert(DisplayPath(&f.path).to_string());
                }
            }
        }
    }
    let unread = unread.into_iter().map(|(why, files)| {
        let files: Vec<String> = files.into_iter().collect();
        let page = Page::of(&files, MAX_TEXTUAL_SHOWN, 0);
        let rest = match page.rest() {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        format!("{}{rest} ({why})", page.shown.join(", "))
    });
    (rows, unread.collect())
}

/// The words of a search as its line names them: a placeholder once, and after a
/// repeated one how many were searched.
fn searched_words(keys: &[String]) -> String {
    let mut shown: Vec<&str> = Vec::new();
    for key in keys.iter().map(String::as_str) {
        if !(key.starts_with(REDACTED) && shown.contains(&key)) {
            shown.push(key);
        }
    }
    let words = shown.join(", ");
    if shown.len() == keys.len() {
        words
    } else {
        format!("{words}; {} searched", keys.len())
    }
}

/// What is left to say after the entries: the files, the lists and the notes.
pub fn tail(out: &mut String, a: &Answer) {
    let doc = a.doc;
    listed(
        out,
        "Lock files changed (what that reaches is not traced):",
        &doc.inventory.lockfiles,
        usize::MAX,
        |p| DisplayPath(p).to_string(),
    );
    layout_only(out, a);
    untested_unlisted(out, a);
    listed(
        out,
        "Still naming a deleted or renamed path, or spelling a word the change took out:",
        &doc.stale,
        usize::MAX,
        |r| {
            let named = match (r.how, &r.to) {
                (How::Renamed, Some(to)) => format!(
                    "names {} (renamed to {})",
                    DisplayPath(&r.target),
                    DisplayPath(to)
                ),
                (How::Removed, Some(word)) => {
                    format!("spells {word} (removed from {})", DisplayPath(&r.target))
                }
                _ => format!("names {} (deleted)", DisplayPath(&r.target)),
            };
            format!(
                "{}:{} {named} [{}]",
                DisplayPath(&r.path),
                r.line,
                r.class.name()
            )
        },
    );
    let (textual, unread) = textual_rows(doc);
    // A queried name has no diff to be outside of.
    let outside = if doc.symbol.is_some() {
        ""
    } else {
        " outside the diff"
    };
    list(
        out,
        &format!("Named in code{outside} ({TEXTUAL_MATCH}):"),
        &textual,
        MAX_TEXTUAL_SHOWN,
        a.tally.shed_textual,
    );
    let heading = "Not read, so a use of a changed definition there is not seen:";
    list(out, heading, &unread, MAX_TEXTUAL_SHOWN, 0);
    named_listed(
        out,
        a,
        "Named by path outside the diff (a command line, a config, another runtime):",
        &doc.named.by_path,
        usize::MAX,
        |r| {
            format!(
                "{}:{} names {} [{}]",
                DisplayPath(&r.path),
                r.line,
                r.target,
                r.class.name()
            )
        },
    );
    named_listed(
        out,
        a,
        &format!(
            "Named by a changed key, value or bare file name outside the diff ({TEXTUAL_MATCH}):"
        ),
        &doc.named.by_key,
        usize::MAX,
        |r| {
            format!(
                "{}:{} names {} ({})",
                DisplayPath(&r.path),
                r.line,
                r.key.as_deref().unwrap_or(""),
                r.target
            )
        },
    );
    // Files searched for the same words are one entry: a rename over a hundred files
    // took the room of the callers it reached.
    let mut searched: Vec<(String, Vec<&str>)> = Vec::new();
    for k in &doc.named.key_searches {
        if k.named > 0 || !k.kept_apart.is_empty() {
            continue;
        }
        let words = searched_words(&k.keys);
        match searched.iter_mut().find(|(known, _)| *known == words) {
            Some((_, paths)) => paths.push(&k.path),
            None => searched.push((words, vec![&k.path])),
        }
    }
    let unnamed: Vec<String> = (searched.iter())
        .map(|(words, paths)| match paths.len() - 1 {
            0 => format!("{} ({words})", DisplayPath(paths[0])),
            more => format!(
                "{} and {more} more file(s) ({words})",
                DisplayPath(paths[0])
            ),
        })
        .collect();
    if !unnamed.is_empty() {
        let _ = writeln!(
            out,
            "(changed keys and values searched as text; no line outside the diff spells: {})",
            unnamed.join("; ")
        );
    }
    // A file some line reads makes no absence claim for a document to back.
    for search in doc.named.key_searches.iter().filter(|k| k.named == 0) {
        // A line the stale section lists is not listed twice.
        let lines: Vec<String> = search
            .kept_apart
            .iter()
            .filter(|r| {
                !doc.stale.items.iter().any(|s| {
                    s.how == How::Removed
                        && (s.path.as_str(), s.line, s.to.as_deref())
                            == (r.path.as_str(), r.line, r.key.as_deref())
                })
            })
            .map(|r| {
                format!(
                    "{}:{} spells {} [{}]",
                    DisplayPath(&r.path),
                    r.line,
                    r.key.as_deref().unwrap_or(""),
                    r.class.name()
                )
            })
            .collect();
        let heading = format!(
            "Documents and comments outside the diff that spell a key changed in {} (they read nothing):",
            DisplayPath(&search.path)
        );
        list(
            out,
            &heading,
            &lines,
            usize::MAX,
            search.kept_apart_omitted.unwrap_or(0),
        );
    }
    listed(
        out,
        "Read by collection name outside the diff (Astro content collections):",
        &doc.named.collections,
        usize::MAX,
        |r| match &r.collection {
            Some(c) => format!("{}:{} reads collection {c}", DisplayPath(&r.path), r.line),
            None => format!(
                "{}:{} reads a collection named at run time",
                DisplayPath(&r.path),
                r.line
            ),
        },
    );
    listed(out, "Contracts changed:", &doc.contracts, usize::MAX, |c| {
        let parameters = c.overload.as_deref().unwrap_or("");
        let name = named(&c.path, c.symbol.as_deref());
        if c.kind == "generated_source" {
            return format!("{name} is generated: the source it comes from is the contract");
        }
        format!("{} {name}{parameters}", c.kind)
    });
    // The omitted entry says how many callers it carries and its own budget.
    let (by_path, by_key) = a.tally.named_dropped;
    // A count is never zeroed: a cap that cannot fit its words gets it in fewer, and
    // one that cannot fit those either is a few tokens over, which is honest.
    let mut trailer = vec![(a.tally.shed_from_listed, "weaker caller(s) omitted")];
    let mut apart = Vec::new();
    for (n, words, short) in [
        (
            by_path,
            "that name a changed path not listed",
            "named by path",
        ),
        (by_key, "named only textually not listed", "named by key"),
    ] {
        if !a.tally.named_short {
            trailer.push((n, words));
        } else if n > 0 {
            apart.push(format!("({n} {short} not listed)"));
        }
    }
    let omitted: Vec<String> = trailer
        .into_iter()
        .filter(|&(n, _)| n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
    if !omitted.is_empty() {
        let omitted = omitted.join(", ");
        let _ = writeln!(
            out,
            "({omitted} to stay under {} tokens; a larger budget lists them)",
            doc.fit.cap
        );
    }
    for line in apart {
        let _ = writeln!(out, "{line}");
    }
    if doc
        .definitions
        .iter()
        .flat_map(|d| &d.rows)
        .any(|r| r.guard.state == GuardState::Linked && r.standing != Standing::Name)
    {
        let _ = writeln!(
            out,
            "Test links are static references within {MAX_TEST_HOPS} call hops, not execution coverage."
        );
    }
}
