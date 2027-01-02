//! What every resolver keeps of the files it bound: the definitions, the
//! bindings and what the answer is partial for.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use super::{Binding, CandidateReason, Definition, EvidenceKind, Relation, Resolution};
use std::sync::Arc;

use diffctx_facts::facts::{
    DefKey, Fact, FactsCache, FileFacts, Language, ModulePath, Name, Namespace, ProjectId, expired,
    facts_of_each,
};
use diffctx_snapshot::snapshot::{
    AnalysisContext, Entry, Listing, Loss, RepoPath, Result, SideTag, SnapshotReader, Stage,
};

pub struct Solved {
    definitions: Vec<Definition>,
    bindings: Vec<Binding>,
    by_target: HashMap<DefKey, Vec<usize>>,
    losses: Vec<Loss>,
    read: Vec<RepoPath>,
    open_routes: HashMap<DefKey, String>,
    computers: Vec<Computer>,
    serialized: HashSet<DefKey>,
    metaclass_called: HashSet<DefKey>,
}

/// A file that reaches a definition by a name it computes (`getattr(obj, name)`,
/// `Lib.class.getMethod(name)`), and what it may reach.
pub(super) struct Computer {
    file: RepoPath,
    /// Every such call reaches members only.
    members_only: bool,
    /// Every such call builds a class: only a class or its constructor is reached.
    builds_only: bool,
    /// The classes the calls are written on, when every one of them says.
    classes: Option<Vec<Name>>,
    /// The literals the names start with, when every call gives one.
    prefixes: Option<Vec<String>>,
}

/// The files of `files` that compute a name where the facts say so.
pub(super) fn computers_of(files: &[FileFacts]) -> Vec<Computer> {
    files
        .iter()
        .filter_map(|file| {
            let calls: Vec<(bool, bool, Option<&Name>, Option<&String>)> = file
                .blob
                .facts
                .iter()
                .filter_map(|fact| match fact {
                    Fact::ComputedName {
                        member,
                        class,
                        builds,
                        prefix,
                        ..
                    } => Some((*member, *builds, class.as_ref(), prefix.as_ref())),
                    _ => None,
                })
                .collect();
            calls.first()?;
            Some(Computer {
                file: file.path.clone(),
                members_only: calls.iter().all(|(member, ..)| *member),
                builds_only: calls.iter().all(|(_, builds, ..)| *builds),
                classes: calls
                    .iter()
                    .map(|(_, _, class, _)| class.cloned())
                    .collect(),
                prefixes: calls.iter().map(|(.., prefix)| prefix.cloned()).collect(),
            })
        })
        .collect()
}

impl Solved {
    pub(super) fn new(
        definitions: Vec<Definition>,
        mut bindings: Vec<Binding>,
        losses: Vec<Loss>,
        read: Vec<RepoPath>,
    ) -> Self {
        rebind(&definitions, &mut bindings);
        hedge_units(&definitions, &mut bindings);
        Self {
            by_target: index_targets(&bindings),
            definitions,
            bindings,
            losses,
            read,
            open_routes: HashMap::new(),
            computers: Vec::new(),
            serialized: HashSet::new(),
            metaclass_called: HashSet::new(),
        }
    }

    /// Sets the interface each public Java method may be reached through by a class
    /// outside the repository.
    pub(super) fn with_open_routes(mut self, routes: HashMap<DefKey, String>) -> Self {
        self.open_routes = routes;
        self
    }

    /// The interface a class outside the repository could implement to reach a public
    /// Java method nothing in the repository calls through it.
    pub fn open_route(&self, key: &DefKey) -> Option<&str> {
        self.open_routes.get(key).map(String::as_str)
    }

    pub(super) fn with_computers(mut self, computers: Vec<Computer>) -> Self {
        self.computers = computers;
        self
    }

    pub(super) fn with_serialized(mut self, serialized: HashSet<DefKey>) -> Self {
        self.serialized = serialized;
        self
    }

    /// Whether Jackson calls the getter: it is a member of a class it serializes.
    pub fn serialized(&self, key: &DefKey) -> bool {
        self.serialized.contains(key)
    }

    pub(super) fn with_metaclass_called(mut self, called: HashSet<DefKey>) -> Self {
        self.metaclass_called = called;
        self
    }

    /// Whether a metaclass `__call__` of the repository runs before the Python
    /// constructor: `Class()` need not reach it.
    pub fn metaclass_called(&self, key: &DefKey) -> bool {
        self.metaclass_called.contains(key)
    }

    /// How many files that `may_reach` compute a name that could be one of `subjects`': any of
    /// them for a function, the ones that reach members for a member of a class (a call written
    /// on another class leaves it out), and the ones that build a class only when `builds` (a
    /// subject is a class or its constructor). A call whose name starts with a literal reaches
    /// only the subjects whose name does.
    pub fn name_computers(
        &self,
        builds: bool,
        subjects: &[&DefKey],
        may_reach: impl Fn(&str) -> bool,
    ) -> usize {
        let member = subjects.iter().any(|k| !k.local.container.is_empty());
        let on = |class: &Name| {
            subjects
                .iter()
                .any(|k| k.local.container.last() == Some(class))
        };
        (self.computers.iter())
            .filter(|c| {
                (member || !c.members_only)
                    && (builds || !c.builds_only)
                    && may_reach(c.file.as_str())
                    && (c.classes.as_ref()).is_none_or(|classes| classes.iter().any(on))
                    && (c.prefixes.as_ref()).is_none_or(|starts| {
                        starts.iter().any(|start| {
                            subjects
                                .iter()
                                .any(|k| k.local.name.as_str().starts_with(start))
                        })
                    })
            })
            .count()
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn definitions(&self) -> &[Definition] {
        &self.definitions
    }

    /// The bindings that resolve to `key` or have it among their candidates.
    pub fn references_to(&self, key: &DefKey) -> Vec<&Binding> {
        match self.by_target.get(key) {
            Some(at) => at.iter().map(|i| &self.bindings[*i]).collect(),
            None => Vec::new(),
        }
    }

    /// What the answer is partial for: files the extractor could not fully read,
    /// reads that failed, a run cut short.
    pub fn losses(&self) -> &[Loss] {
        &self.losses
    }

    /// The files the resolver read: what an absence may rest on.
    pub fn read_paths(&self) -> &[RepoPath] {
        &self.read
    }
}

/// Of every definition, the bindings that resolve to it or have it among their candidates.
fn index_targets(bindings: &[Binding]) -> HashMap<DefKey, Vec<usize>> {
    let mut by_target: HashMap<DefKey, Vec<usize>> = HashMap::new();
    for (at, binding) in bindings.iter().enumerate() {
        for key in binding.targets() {
            by_target.entry(key.clone()).or_default().push(at);
        }
    }
    by_target
}

/// The snapshot a side of the range names.
pub(super) fn reader_of(ctx: &AnalysisContext, side: SideTag) -> &SnapshotReader {
    match side {
        SideTag::Base => &ctx.base,
        SideTag::Head => &ctx.head,
    }
}

/// What a resolver read of one side: the files it wants as facts, the losses of reading
/// them and their paths.
pub(super) struct Gathered {
    pub listing: Arc<Listing>,
    pub files: Vec<FileFacts>,
    pub losses: Vec<Loss>,
    pub read: Vec<RepoPath>,
}

/// The facts of every listed file `wants` names whose language `keeps` accepts, until the
/// run's deadline. `wants` may read or lose other entries (a manifest) on its way.
pub(super) fn gather(
    ctx: &AnalysisContext,
    side: SideTag,
    cache: &FactsCache,
    mut wants: impl FnMut(&Entry, &mut Vec<Loss>) -> bool,
    keeps: impl Fn(&FileFacts) -> bool,
) -> Result<Gathered> {
    let listing = cache.listing(reader_of(ctx, side))?;
    let (mut files, mut losses, mut read) = (Vec::new(), Vec::new(), Vec::new());
    let wanted: Vec<&RepoPath> = (listing.entries.iter())
        .filter(|entry| wants(entry, &mut losses))
        .map(|entry| &entry.path)
        .collect();
    let found = facts_of_each(ctx, side, cache, &wanted);
    let mut stopped = false;
    for (path, file) in wanted.into_iter().zip(found) {
        match file {
            Ok(file) => {
                if let Some(file) = file.filter(&keeps) {
                    losses.extend(file.losses());
                    read.push(path.clone());
                    files.push(file);
                }
            }
            // A file that cannot be read is the snapshot's recorded loss, left to the
            // searches whose candidates include it; it does not lose the family.
            Err(e) => stopped |= e.is_interruption(),
        }
    }
    if stopped || expired(&ctx.run) {
        losses.push(Loss::Deadline {
            stage: Stage::Search,
        });
    }
    Ok(Gathered {
        listing,
        files,
        losses,
        read,
    })
}

/// Whether the file is listed for a resolver of the languages `reads` takes: by its
/// extension, or with none until its shebang is read.
pub(super) fn may_hold(path: &RepoPath, reads: impl FnOnce(Language) -> bool) -> bool {
    Language::from_path(path).map_or_else(|| Language::needs_shebang(path), reads)
}

/// [`gather`] for the files of one language.
pub(super) fn gather_of(
    ctx: &AnalysisContext,
    side: SideTag,
    cache: &FactsCache,
    language: Language,
) -> Result<Gathered> {
    gather(
        ctx,
        side,
        cache,
        |entry, _| may_hold(&entry.path, |l| l == language),
        |file| file.language() == language,
    )
}

/// The facts of a file up to the run's deadline, which the engine's `losses` then
/// name. An engine binds every reference of every file it read, minutes of work
/// on a large range, so each fact is taken after one poll.
pub(super) fn before_deadline<'a>(
    ctx: &'a AnalysisContext,
    losses: &'a RefCell<Vec<Loss>>,
    facts: &'a [Fact],
) -> impl Iterator<Item = &'a Fact> + 'a {
    facts.iter().take_while(move |_| {
        let over = expired(&ctx.run);
        let search = Loss::Deadline {
            stage: Stage::Search,
        };
        if over && !losses.borrow().contains(&search) {
            losses.borrow_mut().push(search);
        }
        !over
    })
}

/// A resolver's `solved` field answers the methods above as its own.
macro_rules! solved_by {
    ($resolver:ident) => {
        impl std::ops::Deref for $resolver {
            type Target = super::Solved;

            fn deref(&self) -> &Self::Target {
                &self.solved
            }
        }
    };
}

/// The languages whose same-named definitions on different paths through the code
/// (`cfg` twins, the branches of an `if`, a declaration file beside its source)
/// stand for each other.
const ALTERNATIVES: [Language; 4] = [
    Language::Python,
    Language::Rust,
    Language::TypeScript,
    Language::JavaScript,
];

/// The languages where an import and a definition may bind one name in one scope, the
/// later binding winning at run time: the others refuse the program.
const REBINDS: [Language; 1] = [Language::Python];

/// The languages whose unnamed module may be several build units, one per top-level directory.
const UNIT_DIRECTORIES: [Language; 1] = [Language::Swift];

type Entity = (ProjectId, ModulePath, Vec<Name>, Name, Namespace);

/// What a name stands for when the code binds it more than once. A use that a
/// resolver settled on one definition is a candidate among all the definitions
/// that may be what runs: its twins, and the names the file imports under the
/// same spelling (`try: from a import f` / `except: f = None`).
fn rebind(definitions: &[Definition], bindings: &mut [Binding]) {
    let twins = twins(definitions);
    let mut imported: HashMap<(RepoPath, Name), Vec<DefKey>> = HashMap::new();
    for binding in bindings.iter().filter(|b| b.relation == Relation::Imports) {
        let keys = binding.targets();
        if !keys.is_empty() {
            imported
                .entry((binding.file.clone(), binding.name.clone()))
                .or_default()
                .extend(keys.into_iter().cloned());
        }
    }
    for binding in bindings.iter_mut() {
        let used = binding.relation.uses() && binding.relation != Relation::Overrides;
        let Resolution::Resolved { target, evidence } = &binding.resolution else {
            continue;
        };
        if !used || !ALTERNATIVES.contains(&target.language) {
            continue;
        }
        let twin = twins.get(target);
        let mut targets: Vec<DefKey> = twin.map_or_else(Vec::new, Clone::clone);
        // What a variable holds is not what the imports of its spelling rival.
        let held = evidence.kind == EvidenceKind::Aliased;
        if !held && target.local.container.is_empty() && REBINDS.contains(&target.language) {
            let rival = imported.get(&(binding.file.clone(), binding.name.clone()));
            targets.extend(rival.into_iter().flatten().cloned());
        }
        targets.push(target.clone());
        // What a declaration file types runs in the one source beside it.
        targets.sort_by_cached_key(|key| (key.typed_module().is_some(), key.clone()));
        targets.dedup();
        if twin.is_some() || targets.len() > 1 {
            let reason = match targets
                .iter()
                .filter(|key| key.typed_module().is_none())
                .count()
            {
                1 if targets.len() > 1 => CandidateReason::Declared,
                _ => CandidateReason::Overloaded,
            };
            binding.resolution = Resolution::Candidate { targets, reason };
        }
    }
}

/// Of every definition, the ones that may be what its name means instead: the same
/// entity under another condition (a twin with an alternative disambiguator) or
/// in another file of one module (`m.js` and the `m.d.ts` that declares it), or a key two
/// files share (two source roots both holding `api/core.py`): which file a use
/// binds is the run's path order, not the code's.
fn twins(definitions: &[Definition]) -> HashMap<DefKey, Vec<DefKey>> {
    let mut groups: HashMap<Entity, Vec<(&DefKey, &str)>> = HashMap::new();
    for definition in definitions {
        let key = &definition.key;
        if !ALTERNATIVES.contains(&key.language) {
            continue;
        }
        let module = (key.typed_module()).map_or_else(|| key.module.clone(), ModulePath::new);
        let entity = (
            key.project.clone(),
            module,
            key.local.container.clone(),
            key.local.name.clone(),
            key.local.ns,
        );
        let stem = definition.file.as_str();
        let stem = stem.rsplit_once('.').map_or(stem, |(stem, _)| stem);
        groups.entry(entity).or_default().push((key, stem));
    }
    let mut twins: HashMap<DefKey, Vec<DefKey>> = HashMap::new();
    for (_, mut keys) in groups {
        keys.sort();
        keys.dedup();
        let shared = keys.windows(2).any(|w| w[0].0 == w[1].0);
        let mut keys: Vec<&DefKey> = keys.into_iter().map(|(key, _)| key).collect();
        keys.dedup();
        let across = keys
            .iter()
            .any(|k| (&k.module, k.language) != (&keys[0].module, keys[0].language));
        let alternative = keys.iter().any(|k| {
            k.local
                .disambig
                .as_ref()
                .is_some_and(|d| d.is_alternative())
        });
        if shared || (keys.len() > 1 && (across || alternative)) {
            for key in &keys {
                twins.insert((*key).clone(), keys.iter().map(|k| (*k).clone()).collect());
            }
        }
    }
    twins
}

/// A bare name (same scope, module attribute) that lands in the unnamed module's other top-level
/// directory is a candidate, never a binding: the directories may be separate units.
fn hedge_units(definitions: &[Definition], bindings: &mut [Binding]) {
    let top = |path: &str| path.split_once('/').map_or("", |(dir, _)| dir).to_string();
    let home: HashMap<&DefKey, &str> = (definitions.iter())
        .map(|d| (&d.key, d.file.as_str()))
        .collect();
    for b in bindings {
        let Resolution::Resolved { target, evidence } = &b.resolution else {
            continue;
        };
        let bare = matches!(
            evidence.kind,
            EvidenceKind::SameScope | EvidenceKind::ModuleAttribute
        );
        let apart = |file: &&str| top(file) != top(b.file.as_str());
        let split =
            UNIT_DIRECTORIES.contains(&target.language) && target.module.as_str().is_empty();
        if bare && split && home.get(target).is_some_and(apart) {
            b.resolution = Resolution::Candidate {
                targets: vec![target.clone()],
                reason: CandidateReason::OtherUnit,
            };
        }
    }
}
