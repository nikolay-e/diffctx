//! The cells of a run: the spelled lines the token index reads for them, and how they merge.

use std::cell::{OnceCell, RefCell};

use std::ops::Range;

use std::rc::Rc;

use std::collections::{BTreeMap, BTreeSet};

use std::sync::Arc;

use anyhow::Result;

use rustc_hash::FxHashMap;

use crate::run_provenance::state::ScoredState;

use diffctx_facts::facts::{DefKey, FactsCache, HeldAs, Import};

use diffctx_occurrence::tokens::{GroupTokens, Names, TokenIndex};

use diffctx_resolve::resolve::Relation;

use diffctx_resolve::vocabulary::family::{Family, Group};

use diffctx_snapshot::resource::LimitReason;

use diffctx_snapshot::snapshot::{AnalysisContext, Loss, NotAnalysedReason, RepoPath};

use super::cell::{Cell, context};
use super::changed::{Changed, How};
use super::verdict::Reach;

/// The head a run with no cell at all reads the files of a group from.
struct Bare {
    ctx: AnalysisContext,
    cache: FactsCache,
}

/// A head file's text, the byte ranges of its string literals and the lines each
/// one spans: read once per file for the run, whatever the number of lines asked.
pub(crate) struct StringPieces {
    pub text: String,
    pub ranges: Vec<Range<usize>>,
    /// The first and last line of each range.
    pub lines: Vec<(u32, u32)>,
}

impl StringPieces {
    fn new(text: String, ranges: Vec<Range<u32>>) -> Self {
        let newlines: Vec<usize> = memchr::memchr_iter(b'\n', text.as_bytes()).collect();
        let line_of = |at: usize| 1 + newlines.partition_point(|&n| n < at) as u32;
        let ranges: Vec<Range<usize>> = ranges
            .into_iter()
            .map(|range| range.start as usize..range.end as usize)
            .collect();
        let lines = ranges
            .iter()
            .map(|range| (line_of(range.start), line_of(range.end.saturating_sub(1))))
            .collect();
        Self {
            text,
            ranges,
            lines,
        }
    }
}

/// What a search for spelled keys found, and the files it could not look in.
#[derive(Default)]
pub(crate) struct Spelled {
    /// (path, line, text) of each line that holds a needle.
    pub rows: Vec<(String, u32, String)>,
    /// (path, why) of each file past the size cap or unreadable: one of them may
    /// spell a needle.
    pub unread: Vec<(String, &'static str)>,
}

/// The most a file of no language the token index groups may hold to be read whole
/// for a spelled key.
const UNGROUPED_BYTES: u64 = 1 << 20;

/// The cells of one run: one per family of languages the answer is about.
pub(crate) struct Cells {
    cells: Vec<Cell>,
    /// Families whose files could not be resolved: their definitions are
    /// undetermined, never answered by the paths the cells replaced.
    lost: Vec<Family>,
    /// Token to files, built once per run for every cell and every group.
    tokens: Arc<TokenIndex>,
    range: Option<String>,
    symbol: bool,
    bare: OnceCell<std::result::Result<Bare, String>>,
    /// What each cell's own open lost: its verdicts and the run's stops say it already.
    lost_at_open: BTreeSet<Option<String>>,
    strings: RefCell<FxHashMap<String, Option<Rc<StringPieces>>>>,
}

impl Cells {
    pub(crate) fn open(state: &ScoredState, range: Option<&str>, symbol: bool) -> Self {
        let tokens = Arc::new(TokenIndex::default());
        let mut cells = Vec::new();
        let mut lost = Vec::new();
        let mut lost_at_open = BTreeSet::new();
        for family in Family::ALL
            .into_iter()
            .filter(|f| Cell::concerns(*f, state, symbol))
        {
            match Cell::open(family, state, range, symbol, Arc::clone(&tokens)) {
                Ok(cell) => {
                    // What a file of the family alone could not be read for is the
                    // gap of the searches it may hold a caller of, not a stop of
                    // the run, which would stop every definition.
                    for stop in cell.stops() {
                        state.run.note(stop);
                    }
                    lost_at_open.extend(failed_reads(cell.ctx.losses().into_iter()));
                    cells.push(cell);
                }
                Err(e) => {
                    tracing::warn!(
                        "impact: the {} cell was not resolved ({e}); its definitions are undetermined",
                        family.name()
                    );
                    state.run.note(LimitReason::ReadFailed);
                    lost.push(family);
                }
            }
        }
        Self {
            cells,
            lost,
            tokens,
            range: range.map(str::to_string),
            symbol,
            bare: OnceCell::new(),
            lost_at_open,
            strings: RefCell::default(),
        }
    }

    /// The head of a run that opened no cell, read for the files of a group;
    /// an error when it cannot be read.
    fn bare(&self, state: &ScoredState) -> Result<&Bare> {
        self.bare
            .get_or_init(|| {
                let ctx = context(state, self.range.as_deref(), self.symbol)
                    .map_err(|e| format!("{e:#}"))?;
                let cache = FactsCache::user();
                self.tokens
                    .bind(&ctx, &cache)
                    .map_err(|e| format!("{e:#}"))?;
                Ok(Bare { ctx, cache })
            })
            .as_ref()
            .map_err(|reason| anyhow::anyhow!("the head snapshot cannot be read: {reason}"))
    }

    /// The files of `group` and what they spell; an error when the head cannot be read.
    pub(crate) fn group_tokens(
        &self,
        state: &ScoredState,
        group: Group,
    ) -> Result<Arc<GroupTokens>> {
        if self.cells.is_empty() {
            self.bare(state)?;
        }
        Ok(self.tokens.group(group))
    }

    /// The lines of the head's files that hold one of `needles` (fixed strings),
    /// as (path, line, text): where a key or a value a config change touched is
    /// spelled back. The token index names the files that spell every identifier
    /// of a needle, whatever their language; the head's own bytes give the lines.
    /// A file of no language the index groups is read whole when it is small, and
    /// a file the index could not tokenise is not searched.
    pub(crate) fn spelled_lines(&self, state: &ScoredState, needles: &[String]) -> Result<Spelled> {
        let (ctx, cache) = match self.cells.first() {
            Some(cell) => (&cell.ctx, &cell.cache),
            None => {
                let bare = self.bare(state)?;
                (&bare.ctx, &bare.cache)
            }
        };
        let listing = cache.listing(&ctx.head)?;
        let wanted: Vec<Names> = needles
            .iter()
            .map(|needle| Names::new([needle.as_str()]))
            .collect();
        let mut groups: Vec<Group> = Vec::new();
        let mut candidates: BTreeMap<&str, &RepoPath> = BTreeMap::new();
        let mut unread: BTreeMap<String, &'static str> = listing
            .not_analysed
            .iter()
            .filter(|(_, reason)| *reason == NotAnalysedReason::Oversize)
            .map(|(path, _)| (path.as_str().to_string(), "too_large"))
            .collect();
        for entry in &listing.entries {
            match Group::of_path(&entry.path) {
                Some(group) => {
                    if !groups.contains(&group) {
                        groups.push(group);
                    }
                }
                None if entry.size <= UNGROUPED_BYTES => {
                    candidates.insert(entry.path.as_str(), &entry.path);
                }
                None => {
                    unread.insert(entry.path.as_str().to_string(), "too_large");
                }
            }
        }
        for group in groups {
            let tokens = self.tokens.group(group);
            for at in tokens.unread() {
                if let Some(path) = tokens.files().get(*at as usize) {
                    if listing
                        .entries
                        .binary_search_by(|entry| entry.path.cmp(path))
                        .is_ok()
                    {
                        unread.insert(path.as_str().to_string(), "unreadable");
                    }
                }
            }
            for names in &wanted {
                for at in tokens.spelling(names) {
                    if let Some(path) = tokens.files().get(at as usize) {
                        if let Ok(at) = listing
                            .entries
                            .binary_search_by(|entry| entry.path.cmp(path))
                        {
                            let held = &listing.entries[at].path;
                            candidates.insert(held.as_str(), held);
                        }
                    }
                }
            }
        }
        let mut rows: Vec<(String, u32, String)> = Vec::new();
        for (name, path) in candidates {
            if !state.run.check() {
                break;
            }
            let Some(bytes) = ctx.head.read(path)? else {
                continue;
            };
            if bytes.contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            for (at, line) in text.lines().enumerate() {
                if needles.iter().any(|needle| line.contains(needle.as_str())) {
                    rows.push((name.to_string(), at as u32 + 1, line.to_string()));
                }
            }
        }
        rows.sort_unstable();
        rows.dedup();
        // The index skips files past the deadline, which the run's limits already name.
        if !state.run.check() {
            unread.retain(|_, why| *why != "unreadable");
        }
        Ok(Spelled {
            rows,
            unread: unread.into_iter().collect(),
        })
    }

    /// Whether a read of a context the cells opened failed, whenever it was made: a
    /// limit of the run, whose own view of the snapshots never met it.
    pub(crate) fn lost_a_read(&self) -> Option<LimitReason> {
        failed_reads(self.losses())
            .next()
            .map(|_| LimitReason::ReadFailed)
    }

    /// The files of the reads that failed since their cell opened, which no verdict settled
    /// at the open says; `None` for a loss that names no file, and so opens every claim.
    pub(crate) fn lost_since_open(&self) -> BTreeSet<Option<String>> {
        failed_reads(self.losses())
            .filter(|lost| !self.lost_at_open.contains(lost))
            .collect()
    }

    fn losses(&self) -> impl Iterator<Item = Loss> + '_ {
        let bare = self.bare.get().into_iter().flatten();
        (self.cells.iter().map(|cell| &cell.ctx))
            .chain(bare.map(|bare| &bare.ctx))
            .flat_map(AnalysisContext::losses)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Cell> {
        self.cells.iter()
    }

    /// The cell whose family's group holds `rel`, whether or not it has a
    /// definition or a use in it: the one that read the file or lost it.
    pub(crate) fn reading(&self, rel: &str) -> Option<&Cell> {
        self.cells
            .iter()
            .find(|cell| cell.family.group().has_path(rel))
    }

    /// The cell that answers for `rel`.
    pub(crate) fn of(&self, rel: &str) -> Option<&Cell> {
        self.cells.iter().find(|cell| cell.owns(rel))
    }

    /// What the tree of `rel` holds as a string on `line`, read by the cell that
    /// answers for it, else by any: every cell reads the same head.
    pub(crate) fn held_strings_at(
        &self,
        rel: &str,
        line: u32,
    ) -> anyhow::Result<Vec<(HeldAs, String)>> {
        self.of(rel)
            .or_else(|| self.cells.first())
            .map_or_else(|| Ok(Vec::new()), |cell| cell.held_strings_at(rel, line))
    }

    /// Parses the files of `rels` together, each by the cell that
    /// [`Self::held_strings_at`] asks.
    pub(crate) fn prefetch_held_strings(&self, rels: &[&str]) {
        let mut asked: Vec<Vec<&str>> = vec![Vec::new(); self.cells.len()];
        for rel in rels.iter().copied().collect::<BTreeSet<_>>() {
            let at = self.cells.iter().position(|cell| cell.owns(rel));
            if let Some(files) = asked.get_mut(at.unwrap_or(0)) {
                files.push(rel);
            }
        }
        for (cell, files) in self.cells.iter().zip(asked) {
            cell.prefetch_held_strings(&files);
        }
    }

    /// The head text of `rel` and its string literals, read by the cell that
    /// answers for it, else by any: once per file for the run.
    pub(crate) fn string_pieces(&self, rel: &str) -> anyhow::Result<Option<Rc<StringPieces>>> {
        if let Some(known) = self.strings.borrow().get(rel) {
            return Ok(known.clone());
        }
        let read = self
            .of(rel)
            .or_else(|| self.cells.first())
            .map_or(Ok(None), |cell| cell.string_pieces(rel))?
            .map(|(text, ranges)| Rc::new(StringPieces::new(text, ranges)));
        self.strings
            .borrow_mut()
            .insert(rel.to_string(), read.clone());
        Ok(read)
    }

    /// The imports of `rel` at the head, read by the cell that answers for it,
    /// else by any: every cell reads the same head.
    pub(crate) fn imports_at(&self, rel: &str) -> anyhow::Result<Vec<Import>> {
        self.of(rel)
            .or_else(|| self.cells.first())
            .map_or_else(|| Ok(Vec::new()), |cell| cell.imports_at(rel))
    }

    /// The text of `rel` at the head, read from the snapshot the cells read; an
    /// error when that snapshot cannot be read, `None` for a file it does not hold.
    pub(crate) fn head_text(&self, state: &ScoredState, rel: &str) -> Result<Option<String>> {
        let ctx = match self.cells.first() {
            Some(cell) => &cell.ctx,
            None => &self.bare(state)?.ctx,
        };
        let Ok(path) = RepoPath::new(rel) else {
            return Ok(None);
        };
        match ctx.head.read(&path) {
            Ok(bytes) => Ok(bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())),
            Err(e) => {
                tracing::warn!("impact: {rel} was not read at the head ({e})");
                state
                    .run
                    .note_file(diffctx_snapshot::resource::reason_for(&e), rel.to_string());
                Ok(None)
            }
        }
    }

    /// Whether a head file of a cell language may import a module by a name it
    /// computes (`importlib.import_module(name)`, `import(path)`, `require(path)`),
    /// which no importer search can see: some file holds a `ComputedImport` fact, or
    /// a family could not be read at all, so none is known to hold none.
    pub(crate) fn computed_imports_possible(&self) -> bool {
        !self.lost.is_empty() || self.cells.iter().any(Cell::computes_an_import)
    }

    /// Whether `rel` is a file of a family that could not be resolved.
    pub(crate) fn lost(&self, rel: &str) -> bool {
        self.lost.iter().any(|family| family.has_path(rel))
    }
}

fn failed_reads(losses: impl Iterator<Item = Loss>) -> impl Iterator<Item = Option<String>> {
    losses
        .filter(|loss| matches!(loss, Loss::ReadFailed { .. } | Loss::SnapshotChanged { .. }))
        .map(|loss| loss.path().map(|path| path.as_str().to_string()))
}

/// Whether a line that names a definition the range removed is stranded by it: a
/// use that now finds nothing, or an export that still offers the missing name. In
/// the code families a name written where a type is expected, and an import of it,
/// are the only uses a removed interface, class or alias may have: a file that still
/// imports a removed type and annotates with it is broken, and without them the
/// search of a removed type finds nothing and the answer says nothing references it.
pub(super) fn strands(family: Family, relation: Relation) -> bool {
    relation.uses()
        || relation == Relation::Reexports
        || (matches!(relation, Relation::TypeUses | Relation::Imports)
            && !matches!(
                family,
                Family::Config | Family::Terraform | Family::Dockerfile | Family::Shell
            ))
}

/// Reports one definition once, with the subjects of every reason it is
/// reported for: a key in two files of a package is two definitions.
pub(super) fn merge(by_key: &mut BTreeMap<(DefKey, String), Changed>, changed: Changed) {
    let Some(first) = changed.subjects.first() else {
        return;
    };
    let id = (first.key.clone(), changed.file.clone());
    match by_key.get_mut(&id) {
        Some(known) => {
            for subject in changed.subjects {
                match known.subjects.iter_mut().find(|s| s.key == subject.key) {
                    Some(seen) if subject.reach == Reach::Every => seen.reach = Reach::Every,
                    Some(seen) => {
                        seen.passing =
                            seen.passing
                                .take()
                                .zip(subject.passing)
                                .map(|(mut names, more)| {
                                    names.extend(more);
                                    names
                                });
                    }
                    None => known.subjects.push(subject),
                }
            }
            known.stale.extend(changed.stale);
            known.unpaired |= changed.unpaired;
            // Two reasons for one entry fold by neither: the table has no row
            // for the two together.
            if known.basis != changed.basis {
                known.basis = None;
            }
            known.not_layout |= changed.not_layout;
            known.api |= changed.api;
            known.public |= changed.public;
            known.delta = known.delta.or(changed.delta);
            known.origin = known.origin.or(changed.origin);
            known.how = match (known.how, changed.how) {
                (How::Edited { layout_only: a }, How::Edited { layout_only: b }) => How::Edited {
                    layout_only: a && b,
                },
                (How::Added, _) | (_, How::Added) => How::Added,
                (other, _) => other,
            };
        }
        None => {
            by_key.insert(id, changed);
        }
    }
}
