//! The corpus runner of the per-language resolver suites: every case of the
//! impact and symbol corpus of one language read by the callers it expects. The
//! expectations come from the case files and from reading each fixture; nothing
//! here runs diffctx to learn an answer. A suite holds its language's [`Profile`],
//! its list of cases the resolver cannot answer yet, and its shapes.
//!
//! The corpus judge pairs the resolver's relations to a case's target with the
//! case's own, by relation kind and resolution, and compares only what the
//! resolver answers: `tests_reach`, `references_path` and the like belong to
//! the layers above it. Readings fixed for every suite:
//! - an `unresolved` relation is a name spelled in a literal or a value: the
//!   named-in channel above the resolver answers it, and no binding states it;
//! - an `imports` or `reexports` binding is no caller, and a caller that is
//!   itself a changed definition (or a use the range wrote) may be listed or
//!   left out.
//!
//! A `typed` profile reads more:
//! - an `imports` binding, a re-export or a type use is its own relation: it is
//!   matched when a case asks for it and is never an extra;
//! - in impact mode a target that no change touched is not judged: the cases
//!   assert what the answer reports about the changed definitions, and every
//!   definition of a name is the target, not only the changed ones.

#![allow(dead_code, reason = "each suite uses its own part of the fixture")]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};

use diffctx_facts::facts::{DefKey, Disambig, FactsCache, LocalKey, Name, Scope, semantic_changes};
use diffctx_resolve::resolve::{
    Binding, CandidateReason, EvidenceKind, Relation, Resolution, Solved,
};
use diffctx_snapshot::snapshot::{
    AnalysisContext, RangeSpec, RunBudget, Side, SideTag, working_tree,
};
use serde::Deserialize;
use walkdir::WalkDir;

use crate::snapshot_fixture::Repo;

// ---- the profile

/// How a `--symbol` query of a case names the definitions it asks for.
#[derive(Clone, Copy)]
pub(crate) enum Lookup {
    /// `PATH:NAME`, the name whole; an expected definition is read by its last
    /// segment, split at `.` or `:`.
    Path,
    /// `PATH:NAME`, the name whole; an expected definition is read by its last
    /// segment, split at `.` alone.
    Dotted,
    /// `PATH:NAME` or `PATH:Owner.NAME`, the owner being the innermost container
    /// and a name or an owner written in backticks; the JVM allows none of `:`
    /// and `.` in a name, so the separators split it whole.
    Owner,
}

#[derive(Clone, Copy)]
pub(crate) struct Reading {
    pub(crate) typed: bool,
    /// A `Declared` candidate whose one target is a changed declaration of the
    /// head is resolved, as the answer reads it.
    pub(crate) declared: bool,
    /// Overloads share a name: of them, the ones the range changed are the target.
    pub(crate) overloads: bool,
    /// A node written `Class.member` names the member of that class alone, and
    /// every definition of a name is a subject, not only the changed ones.
    pub(crate) qualified: bool,
    pub(crate) lookup: Lookup,
}

/// What one language's suite says; the rest of the runner is the same for all.
pub(crate) struct Profile<R> {
    /// The corpus directory of the language under `impact/` and `symbol/`.
    pub(crate) lang: &'static str,
    /// The least cases the walk finds: a smaller count is a walk that lost the corpus.
    pub(crate) min_cases: usize,
    /// The least cases judged green, none listed: a smaller count is a run whose
    /// cases stopped reaching the resolver. Set to the measured count, raised with it.
    pub(crate) min_green: usize,
    /// The least targets the green cases judged: an impact target no change touched
    /// is skipped in a typed suite, so a change set read as empty would skip them
    /// all. Set to the measured count, raised with it.
    pub(crate) min_judged: usize,
    /// The cases the resolver cannot answer yet, each with the reason. The list
    /// is held both ways: a listed case that turns green fails the run, as does
    /// a red case that is not listed.
    pub(crate) red: &'static [(&'static str, &'static str)],
    pub(crate) open:
        fn(&AnalysisContext, SideTag, &FactsCache) -> diffctx_snapshot::snapshot::Result<R>,
    pub(crate) reading: Reading,
}

// ---- the fixture

pub(crate) struct Fixture<R> {
    _repo: Repo,
    /// The lines the range wrote: a use on one is in the diff, whatever defines it.
    pub(crate) written: HashSet<(String, u32)>,
    pub(crate) ctx: AnalysisContext,
    pub(crate) head: R,
    pub(crate) base: R,
    /// Read as it stands, not across a range: the definitions asked about are the subjects.
    queried: bool,
    reading: Reading,
}

/// `files` committed, and the repository read as it stands.
pub(crate) fn snapshot<R: Deref<Target = Solved>>(
    profile: &Profile<R>,
    files: &[(&str, &str)],
) -> Fixture<R> {
    let repo = Repo::init();
    for (path, text) in files {
        repo.write(path, text);
    }
    let head = repo.commit("snapshot");
    Fixture::open(profile, repo, RangeSpec::At(Side::Tree(head)))
}

fn dotted(local: &LocalKey) -> String {
    let mut parts: Vec<&str> = local.container.iter().map(Name::as_str).collect();
    parts.push(local.name.as_str());
    parts.join(".")
}

impl<R: Deref<Target = Solved>> Fixture<R> {
    pub(crate) fn open(profile: &Profile<R>, repo: Repo, range: RangeSpec) -> Self {
        let written = repo.written(&range);
        let queried = matches!(range, RangeSpec::At(_));
        let ctx = AnalysisContext::new(repo.root.clone(), range, RunBudget::default())
            .expect("an analysis context");
        let cache = FactsCache::disabled();
        let head = (profile.open)(&ctx, SideTag::Head, &cache).expect("the head resolves");
        let base = (profile.open)(&ctx, SideTag::Base, &cache).expect("the base resolves");
        Self {
            _repo: repo,
            written,
            ctx,
            head,
            base,
            queried,
            reading: profile.reading,
        }
    }

    fn where_is(&self, key: &DefKey) -> String {
        let found = self
            .head
            .definitions()
            .iter()
            .chain(self.base.definitions())
            .find(|d| d.key == *key)
            .expect("a resolved target is a definition of the snapshot");
        format!("{}::{}", found.file, dotted(&key.local))
    }

    /// The one binding of `name` on `line` of `file`, imports apart (and, in a
    /// typed suite, overrides).
    pub(crate) fn at(&self, file: &str, name: &str, line: u32) -> &Binding {
        let hidden: &[Relation] = if self.reading.typed {
            &[Relation::Imports, Relation::Reexports, Relation::Overrides]
        } else {
            &[Relation::Imports, Relation::Reexports]
        };
        let found: Vec<&Binding> = self
            .head
            .bindings()
            .iter()
            .filter(|b| {
                b.file.as_str() == file
                    && b.name.as_str() == name
                    && b.site.lines.0 == line
                    && !hidden.contains(&b.relation)
            })
            .collect();
        assert_eq!(found.len(), 1, "{file}:{line} {name}: {found:#?}");
        found[0]
    }

    /// What the binding lands on, as one line.
    pub(crate) fn lands(&self, binding: &Binding) -> String {
        match &binding.resolution {
            Resolution::Resolved { target, .. } => self.where_is(target),
            Resolution::Module { file, .. } => format!("module {file}"),
            Resolution::Candidate { targets, reason } => {
                let mut names: Vec<String> = targets.iter().map(|t| self.where_is(t)).collect();
                names.sort();
                format!("candidate({reason:?}) {}", names.join(", "))
            }
            Resolution::Unresolved { reason } => format!("unresolved({reason:?})"),
        }
    }

    pub(crate) fn lands_at(&self, file: &str, name: &str, line: u32) -> String {
        self.lands(self.at(file, name, line))
    }
}

pub(crate) fn evidence(binding: &Binding) -> (EvidenceKind, Vec<String>) {
    match &binding.resolution {
        Resolution::Resolved { evidence, .. } | Resolution::Module { evidence, .. } => (
            evidence.kind,
            evidence.through.iter().map(|p| p.to_string()).collect(),
        ),
        other => panic!("no evidence on {other:?}"),
    }
}

// ---- the corpus

#[derive(Deserialize, Default)]
struct Files {
    #[serde(default)]
    initial_files: BTreeMap<String, String>,
    #[serde(default)]
    changed_files: BTreeMap<String, String>,
    #[serde(default)]
    deleted_files: Vec<String>,
    #[serde(default)]
    renamed_files: BTreeMap<String, String>,
    #[serde(default)]
    untracked_files: BTreeMap<String, String>,
    #[serde(default)]
    worktree: bool,
}

#[derive(Deserialize, Default)]
struct Query {
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Deserialize)]
struct Spec {
    from: String,
    to: String,
    kind: String,
    #[serde(default = "resolved")]
    resolution: String,
    #[serde(default)]
    site: Option<u32>,
}

fn resolved() -> String {
    "resolved".into()
}

fn exact() -> bool {
    true
}

#[derive(Deserialize, Default)]
struct Expect {
    #[serde(default)]
    relations: Vec<Spec>,
    #[serde(default)]
    callers: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    decoys: BTreeMap<String, Vec<String>>,
    #[serde(default = "exact")]
    exact: bool,
    #[serde(default)]
    definitions: Option<Vec<String>>,
    #[serde(default)]
    unknowns: Option<BTreeMap<String, String>>,
}

#[derive(Deserialize)]
struct Case {
    mode: String,
    #[serde(default)]
    tags: Vec<String>,
    repo: Files,
    #[serde(default)]
    query: Query,
    expect: Expect,
}

/// A definition (`path::symbol`) or a file (`path`); an empty path names a
/// symbol wherever it is defined.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Node {
    path: String,
    symbol: Option<String>,
}

impl Node {
    fn parse(text: &str) -> Self {
        match text.split_once("::") {
            Some((path, symbol)) => Self {
                path: path.into(),
                symbol: Some(symbol.into()),
            },
            None => Self {
                path: text.into(),
                symbol: None,
            },
        }
    }

    /// A bare identifier is a symbol anywhere; the rest reads as `parse`.
    fn target(text: &str) -> Self {
        let bare = !text.contains("::")
            && !text.is_empty()
            && text.chars().all(|c| c.is_alphanumeric() || c == '_');
        if bare {
            Self {
                path: String::new(),
                symbol: Some(text.into()),
            }
        } else {
            Self::parse(text)
        }
    }

    /// Whether `self`, read as an expectation, names `found`: an empty path or
    /// a missing symbol stands for any, and a member may be written `Class.name`.
    /// A caller is found by its dotted name, which a bare name also names.
    fn covers(&self, found: &Self) -> bool {
        (self.path.is_empty() || self.path == found.path)
            && self.symbol.as_ref().is_none_or(|wanted| {
                found.symbol.as_ref().is_some_and(|have| {
                    have == wanted
                        || have.ends_with(&format!(".{wanted}"))
                        || wanted
                            .rsplit(['.', ':'])
                            .next()
                            .is_some_and(|last| last == have)
                })
            })
    }

    fn show(&self) -> String {
        match &self.symbol {
            Some(symbol) if self.path.is_empty() => symbol.clone(),
            Some(symbol) => format!("{}::{symbol}", self.path),
            None => self.path.clone(),
        }
    }
}

/// Whether a node written `Class.member` names the member of that class: the
/// bare name `Node::covers` compares is no tell between `Base.x` and `Sub.x`, and
/// a use that lands on the one is not a use of the other. A node with no
/// container, or a definition at module level under one, is judged by the bare
/// name alone.
fn in_the_class_the_node_names(node: &Node, local: &LocalKey) -> bool {
    let Some(symbol) = node
        .symbol
        .as_deref()
        .filter(|_| !local.container.is_empty())
    else {
        return true;
    };
    let segments: Vec<&str> = symbol.split(['.', ':']).filter(|s| !s.is_empty()).collect();
    match segments.len().checked_sub(2).map(|at| segments[at]) {
        Some(container) => local
            .container
            .last()
            .is_some_and(|c| c.as_str() == container),
        None => true,
    }
}

struct Want {
    from: Node,
    kind: Option<Relation>,
    resolution: String,
    sites: Vec<u32>,
}

fn relation_of(kind: &str, typed: bool) -> Option<Relation> {
    Some(match kind {
        "calls" => Relation::Calls,
        "reads" => Relation::Reads,
        "writes" => Relation::Writes,
        "instantiates" => Relation::Instantiates,
        "passes_as_value" => Relation::PassesAsValue,
        "overrides" => Relation::Overrides,
        "type_use" if typed => Relation::TypeUses,
        "imports" if typed => Relation::Imports,
        "reexports" if typed => Relation::Reexports,
        _ => return None,
    })
}

/// The expectation as wants per target. A target listed with no want asserts
/// that nothing reaches it. One caller reaching the target on several lines is
/// one want with all the lines.
fn compile(expect: &Expect, typed: bool) -> BTreeMap<Node, Vec<Want>> {
    let mut wants: BTreeMap<Node, Vec<Want>> = BTreeMap::new();
    for spec in &expect.relations {
        // An unresolved relation is a name spelled in a literal or a value: the
        // named-in channel above the resolver answers it, and no binding states it.
        if spec.resolution == "unresolved" {
            continue;
        }
        let Some(kind) = relation_of(&spec.kind, typed) else {
            continue;
        };
        let to = Node::parse(&spec.to);
        let from = Node::parse(&spec.from);
        let list = wants.entry(to).or_default();
        let twin = list.iter_mut().find(|w| {
            from.symbol.is_some()
                && w.from == from
                && w.kind == Some(kind)
                && w.resolution == spec.resolution
        });
        match twin {
            Some(twin) => twin.sites.extend(spec.site),
            None => list.push(Want {
                from,
                kind: Some(kind),
                resolution: spec.resolution.clone(),
                sites: spec.site.into_iter().collect(),
            }),
        }
    }
    for (target, froms) in &expect.callers {
        let list = wants.entry(Node::target(target)).or_default();
        for from in froms {
            list.push(Want {
                from: Node::parse(from),
                kind: None,
                resolution: "resolved".into(),
                sites: Vec::new(),
            });
        }
    }
    wants
}

/// One caller of a target: a definition (or a file's own top level) reaching it
/// in one relation and resolution, on these lines.
struct Group {
    from: Node,
    kind: Relation,
    resolution: &'static str,
    lines: BTreeSet<u32>,
    /// The caller is itself a changed definition, or the range wrote the use.
    in_diff: bool,
    /// Reached through a glob's pattern: the case asks for the import, and the
    /// calls through the loaded module are the same fact.
    by_glob: bool,
}

impl Group {
    /// The relations a caller list holds: an import or a re-export moves the name
    /// and is listed only when a case asks for it.
    fn is_use(&self) -> bool {
        self.kind.uses() || self.kind == Relation::TypeUses
    }
}

/// The definitions the range changed by file and dotted name, and by file and key
/// (an overload carries its `#n`).
struct Changed(HashSet<(String, String)>, HashSet<(String, String)>);

fn twin_key(local: &LocalKey) -> String {
    match &local.disambig {
        Some(Disambig::Overload(n)) => format!("{}#{n}", dotted(local)),
        _ => dotted(local),
    }
}

fn changed_in<R>(fixture: &Fixture<R>) -> Changed {
    let cache = FactsCache::disabled();
    let set = semantic_changes(&fixture.ctx, &cache).expect("semantic changes");
    let mut changed = HashSet::new();
    let mut keyed = HashSet::new();
    for def in set.defs {
        for path in [def.base.as_ref(), def.head.as_ref()].into_iter().flatten() {
            changed.insert((path.as_str().to_string(), dotted(&def.key.local)));
            keyed.insert((path.as_str().to_string(), twin_key(&def.key.local)));
        }
    }
    Changed(changed, keyed)
}

fn owner(scope: &Scope) -> Option<&LocalKey> {
    match scope {
        Scope::Def(key) => Some(key),
        Scope::Callback { parent, .. } => owner(parent),
        Scope::Module => None,
    }
}

/// A definition a node names, in the head or only in the base, and the resolver
/// that holds it.
struct Named<'f, R> {
    resolver: &'f R,
    /// The resolver is the head's.
    from_head: bool,
    key: DefKey,
    file: String,
}

/// The definitions a node names in the head, and those only the base has. In a
/// plain suite, in a range that changed something, a node means the definitions
/// of that name the range changed: another module's definition of the same name,
/// or a field called like the function, is not the case's subject.
fn definitions_of<'f, R: Deref<Target = Solved>>(
    fixture: &'f Fixture<R>,
    node: &Node,
    changed: &Changed,
) -> Vec<Named<'f, R>> {
    let named = |resolver: &'f R, from_head: bool| -> Vec<Named<'f, R>> {
        resolver
            .definitions()
            .iter()
            .filter(|d| {
                node.covers(&Node {
                    path: d.file.to_string(),
                    symbol: Some(d.key.local.name.to_string()),
                })
            })
            .filter(|d| {
                !fixture.reading.qualified || in_the_class_the_node_names(node, &d.key.local)
            })
            .filter(|d| {
                fixture.reading.typed
                    || fixture.reading.qualified
                    || changed.0.is_empty()
                    || changed
                        .0
                        .contains(&(d.file.to_string(), dotted(&d.key.local)))
            })
            .map(|d| Named {
                resolver,
                from_head,
                key: d.key.clone(),
                file: d.file.to_string(),
            })
            .collect()
    };
    let in_head = named(&fixture.head, true);
    let head_keys: Vec<DefKey> = in_head.iter().map(|n| n.key.clone()).collect();
    let mut found = in_head;
    for only_base in named(&fixture.base, false) {
        if !head_keys.contains(&only_base.key) {
            found.push(only_base);
        }
    }
    found
}

/// No change touched any definition the node names.
fn untouched<R: Deref<Target = Solved>>(
    fixture: &Fixture<R>,
    node: &Node,
    changed: &Changed,
) -> bool {
    let named = definitions_of(fixture, node, changed);
    !named.is_empty()
        && named
            .iter()
            .all(|n| !changed.0.contains(&(n.file.clone(), dotted(&n.key.local))))
}

fn groups<R: Deref<Target = Solved>>(
    fixture: &Fixture<R>,
    node: &Node,
    changed: &Changed,
) -> Vec<Group> {
    let reading = fixture.reading;
    let mut groups: Vec<Group> = Vec::new();
    let defined = definitions_of(fixture, node, changed);
    let changed_twin = |n: &Named<'_, R>| {
        changed
            .1
            .contains(&(n.file.clone(), twin_key(&n.key.local)))
    };
    let touched = defined.iter().filter(|&n| changed_twin(n)).count();
    for named in defined {
        if reading.overloads && touched > 0 && !changed_twin(&named) {
            continue;
        }
        // Like the answer: a `Declared` call is resolved on its declaration if that is
        // changed or asked about.
        let declared = reading.declared
            && named.from_head
            && (fixture.queried
                || changed
                    .0
                    .contains(&(named.file.clone(), dotted(&named.key.local))));
        for binding in named.resolver.references_to(&named.key) {
            // An import or a re-export moves the name; a type use names it; the
            // guard of a script is the run of the script. Only a typed suite lists
            // the first three, as relations a case may ask for; none is a caller.
            let relation = binding.relation;
            let listed = relation.uses()
                || (reading.typed
                    && matches!(
                        relation,
                        Relation::Imports | Relation::Reexports | Relation::TypeUses
                    ));
            if !listed || binding.entry_guard {
                continue;
            }
            let resolution = match &binding.resolution {
                Resolution::Resolved { .. } => "resolved",
                Resolution::Candidate {
                    targets,
                    reason: CandidateReason::Declared,
                } if declared && targets.first() == Some(&named.key) => "resolved",
                Resolution::Candidate { .. } => "candidate",
                _ => continue,
            };
            let local = owner(&binding.from);
            let from = Node {
                path: binding.file.to_string(),
                symbol: local.map(dotted),
            };
            let line = binding.site.lines.0;
            let in_diff = local
                .is_some_and(|l| changed.0.contains(&(binding.file.to_string(), dotted(l))))
                || fixture.written.contains(&(binding.file.to_string(), line));
            let by_glob = reading.typed
                && matches!(
                    binding.resolution,
                    Resolution::Candidate {
                        reason: CandidateReason::ImportGlob,
                        ..
                    }
                );
            let twin = groups
                .iter_mut()
                .find(|g| g.from == from && g.kind == relation && g.resolution == resolution);
            match twin {
                Some(twin) => {
                    twin.lines.insert(line);
                }
                None => groups.push(Group {
                    from,
                    kind: relation,
                    resolution,
                    lines: BTreeSet::from([line]),
                    in_diff,
                    by_glob,
                }),
            }
        }
    }
    groups
}

fn judge_target<R: Deref<Target = Solved>>(
    fixture: &Fixture<R>,
    target: &Node,
    wants: &[Want],
    changed: &Changed,
    exact: bool,
    failures: &mut Vec<String>,
) {
    let groups = groups(fixture, target, changed);
    let mut taken = vec![false; groups.len()];
    let mut lines: Vec<String> = Vec::new();
    for want in wants {
        let mut hits = 0;
        for (i, group) in groups.iter().enumerate() {
            let agrees = want.from.covers(&group.from)
                && want.resolution == group.resolution
                && want.kind.is_none_or(|k| k == group.kind)
                && want.sites.iter().all(|s| group.lines.contains(s));
            if !agrees || (taken[i] && want.sites.is_empty()) {
                continue;
            }
            taken[i] = true;
            hits += 1;
            if want.from.symbol.is_some() {
                break;
            }
        }
        if hits == 0 {
            let kind = want.kind.map_or("*", Relation::name);
            lines.push(format!(
                "  - missing {} -{kind}-> {} [{}{}]",
                want.from.show(),
                target.show(),
                want.resolution,
                if want.sites.is_empty() {
                    String::new()
                } else {
                    format!(", line {:?}", want.sites)
                }
            ));
        }
    }
    for (i, group) in groups.iter().enumerate() {
        // A caller that is itself changed, or a use the range wrote, may be listed or
        // left out; an import is listed only when a case asks for it.
        if !taken[i] && exact && !group.in_diff && !group.by_glob && group.is_use() {
            lines.push(format!(
                "  + extra   {} -{}-> {} [{}, line {:?}]",
                group.from.show(),
                group.kind.name(),
                target.show(),
                group.resolution,
                group.lines
            ));
        }
    }
    if !lines.is_empty() {
        failures.push(format!(
            "relations to `{}`:\n{}",
            target.show(),
            lines.join("\n")
        ));
    }
}

fn judge_decoys<'a, R: Deref<Target = Solved>>(
    fixture: &Fixture<R>,
    decoys: impl Iterator<Item = (&'a String, &'a Vec<String>)>,
    changed: &Changed,
    failures: &mut Vec<String>,
) {
    for (key, decoys) in decoys {
        let target = Node::target(key);
        let groups = groups(fixture, &target, changed);
        for decoy in decoys {
            let decoy = Node::parse(decoy);
            // A use the range wrote is the answer's to fold as also changed,
            // as `exact` leaves it: a decoy denies a caller outside the diff,
            // and an import is no caller.
            let outside = groups.iter().filter(|g| !g.in_diff && g.is_use());
            for group in outside.filter(|g| decoy.covers(&g.from)) {
                failures.push(format!(
                    "decoy `{}` is related to `{key}`: {} -{}-> [{}, line {:?}]",
                    decoy.show(),
                    group.from.show(),
                    group.kind.name(),
                    group.resolution,
                    group.lines
                ));
            }
        }
    }
}

/// The definitions of the symbol the case asks for, by file and name. The query
/// reads as `--symbol` does: `PATH:NAME` names the definitions of that file
/// alone, a bare name every definition of it; `Lookup` says what else a query
/// may spell.
fn judge_definitions<R: Deref<Target = Solved>>(
    fixture: &Fixture<R>,
    case: &Case,
    failures: &mut Vec<String>,
) {
    let (Some(expected), Some(symbol)) = (&case.expect.definitions, &case.query.symbol) else {
        return;
    };
    let lookup = fixture.reading.lookup;
    let (only_in, rest) = match symbol.rsplit_once(':') {
        Some((path, rest)) => (Some(path), rest),
        None => (None, symbol.as_str()),
    };
    let (owner, asked) = match lookup {
        Lookup::Path | Lookup::Dotted => (None, rest),
        Lookup::Owner => {
            let (owner, name) = match rest.rsplit_once('.') {
                Some((owner, name)) => (Some(owner.trim_matches('`')), name),
                None => (None, rest),
            };
            (owner, name.trim_matches('`'))
        }
    };
    let found: BTreeSet<String> = fixture
        .head
        .definitions()
        .iter()
        .filter(|d| d.key.local.name.as_str() == asked)
        .filter(|d| only_in.is_none_or(|path| d.file.as_str() == path))
        .filter(|d| {
            owner.is_none_or(|owner| {
                d.key
                    .local
                    .container
                    .last()
                    .is_some_and(|c| c.as_str() == owner)
            })
        })
        .map(|d| format!("{}::{}", d.file, d.key.local.name))
        .collect();
    let last = |text: &str| {
        match lookup {
            Lookup::Path => text.rsplit(['.', ':']).next(),
            Lookup::Dotted | Lookup::Owner => text.rsplit('.').next(),
        }
        .unwrap_or(text)
        .to_string()
    };
    let wanted: BTreeSet<String> = expected
        .iter()
        .map(|d| {
            let node = Node::parse(d);
            format!("{}::{}", node.path, last(&node.symbol.unwrap_or_default()))
        })
        .collect();
    if found != wanted {
        failures.push(format!("definitions: expected {wanted:?}, found {found:?}"));
    }
}

/// `unknowns: {}`: nothing the resolver left as an unknown is named like a
/// definition the range changed.
fn judge_unknowns<R: Deref<Target = Solved>>(
    fixture: &Fixture<R>,
    case: &Case,
    changed: &Changed,
    failures: &mut Vec<String>,
) {
    if !case
        .expect
        .unknowns
        .as_ref()
        .is_some_and(BTreeMap::is_empty)
    {
        return;
    }
    let names: HashSet<&str> = changed
        .0
        .iter()
        .filter_map(|(_, dotted)| dotted.rsplit('.').next())
        .collect();
    for binding in fixture.head.bindings() {
        let unknown = match &binding.resolution {
            Resolution::Unresolved { reason } => reason.is_unknown(),
            _ => false,
        };
        if unknown && names.contains(binding.name.as_str()) {
            failures.push(format!(
                "unknown `{}` at {}:{}: {}",
                binding.name,
                binding.file,
                binding.site.lines.0,
                fixture.lands(binding)
            ));
        }
    }
}

fn build<R: Deref<Target = Solved>>(profile: &Profile<R>, case: &Case) -> Fixture<R> {
    let repo = Repo::init();
    let files = &case.repo;
    for (path, text) in &files.initial_files {
        repo.write(path, text);
    }
    let base = repo.commit("base");
    if case.mode == "symbol" {
        return Fixture::open(profile, repo, RangeSpec::At(Side::Tree(base)));
    }
    for (old, new) in &files.renamed_files {
        let text = files.initial_files.get(old).expect("a renamed file exists");
        repo.remove(old);
        repo.write(new, text);
    }
    for path in &files.deleted_files {
        repo.remove(path);
    }
    for (path, text) in &files.changed_files {
        repo.write(path, text);
    }
    if files.worktree {
        for (path, text) in &files.untracked_files {
            repo.write(path, text);
        }
        let range = working_tree(&repo.root).expect("a working-tree range");
        return Fixture::open(profile, repo, range);
    }
    let head = repo.commit("head");
    for (path, text) in &files.untracked_files {
        repo.write(path, text);
    }
    Fixture::open(profile, repo, RangeSpec::Review { base, head })
}

/// A case tagged `local-of-definition` names a local of a definition (a nested
/// function that never leaves it). The resolver holds no definition of the name,
/// and each use the case lists answers `unresolved(Local)`: the engine's
/// `--symbol` lists those uses from the facts, and the judge asserts what the
/// resolver itself says of a local.
fn judge_local_of<R: Deref<Target = Solved>>(
    fixture: &Fixture<R>,
    case: &Case,
    failures: &mut Vec<String>,
) {
    for spec in &case.expect.relations {
        let (file, name, Some(line)) = (
            Node::parse(&spec.from).path,
            Node::parse(&spec.to).symbol.unwrap_or_default(),
            spec.site,
        ) else {
            continue;
        };
        let uses: Vec<String> = fixture
            .head
            .bindings()
            .iter()
            .filter(|b| {
                b.file.as_str() == file
                    && b.name.as_str() == name
                    && b.site.lines.0 == line
                    && !matches!(b.relation, Relation::Imports | Relation::Reexports)
            })
            .map(|b| fixture.lands(b))
            .collect();
        if uses != ["unresolved(Local)"] {
            failures.push(format!(
                "{file}:{line} `{name}`: expected a use of a local, found {uses:?}"
            ));
        }
    }
    if let Some(symbol) = &case.query.symbol {
        let defined = fixture
            .head
            .definitions()
            .iter()
            .filter(|d| d.key.local.name.as_str() == symbol)
            .count();
        if defined != 0 {
            failures.push(format!(
                "`{symbol}` is a local, but the resolver holds {defined} definition(s) of it"
            ));
        }
    }
}

enum Verdict {
    /// The case asserts nothing the resolver answers.
    NotApplicable,
    /// Green, with the number of targets it judged.
    Green(usize),
    Red(Vec<String>),
}

fn run_case<R: Deref<Target = Solved>>(profile: &Profile<R>, case: &Case) -> Verdict {
    if case.tags.iter().any(|t| t == "local-of-definition") {
        let mut failures = Vec::new();
        judge_local_of(&build(profile, case), case, &mut failures);
        return if failures.is_empty() {
            Verdict::Green(0)
        } else {
            Verdict::Red(failures)
        };
    }
    let wants = compile(&case.expect, profile.reading.typed);
    let mut targets: BTreeSet<Node> = wants.keys().cloned().collect();
    targets.extend(case.expect.decoys.keys().map(|k| Node::target(k)));
    let asks_unknowns = case
        .expect
        .unknowns
        .as_ref()
        .is_some_and(BTreeMap::is_empty);
    if targets.is_empty() && case.expect.definitions.is_none() && !asks_unknowns {
        return Verdict::NotApplicable;
    }
    let fixture = build(profile, case);
    let changed = changed_in(&fixture);
    let mut failures = Vec::new();
    let mut judged_targets = 0;
    // A `--budget` cap shapes the rendered answer (rows listed, the rest shed), not the
    // resolver, which has no budget: exactness there is not the resolver's claim.
    let exact = case.expect.exact && !case.query.args.iter().any(|a| a.starts_with("--budget"));
    let judged = |target: &Node| {
        !profile.reading.typed || case.mode != "impact" || !untouched(&fixture, target, &changed)
    };
    for (target, list) in &wants {
        if judged(target) {
            judged_targets += 1;
            judge_target(&fixture, target, list, &changed, exact, &mut failures);
        }
    }
    // A decoy key that is not also a listed target asserts only that its decoys are
    // unrelated (`judge_decoys`): other callers of it are no one's concern here.
    let decoys = case
        .expect
        .decoys
        .iter()
        .filter(|(key, _)| judged(&Node::target(key)));
    judge_decoys(&fixture, decoys, &changed, &mut failures);
    judge_definitions(&fixture, case, &mut failures);
    judge_unknowns(&fixture, case, &changed, &mut failures);
    if failures.is_empty() {
        Verdict::Green(judged_targets)
    } else {
        Verdict::Red(failures)
    }
}

fn cases_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the repository root")
        .join("tests")
        .join("cases")
}

/// Every case of the language's corpus, judged and held against its red list.
pub(crate) fn run<R: Deref<Target = Solved>>(profile: &Profile<R>) {
    let lang = profile.lang;
    let root = cases_root();
    let mut cases: Vec<(String, PathBuf)> = Vec::new();
    for mode in ["impact", "symbol"] {
        let dir = root.join(mode).join(lang);
        if !dir.exists() {
            continue;
        }
        for entry in WalkDir::new(&dir).sort_by_file_name() {
            let entry = entry.expect("a directory entry");
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "yaml") {
                let stem = path.file_stem().expect("a stem").to_string_lossy();
                cases.push((format!("{mode}/{lang}/{stem}"), path.to_path_buf()));
            }
        }
    }
    assert!(
        cases.len() >= profile.min_cases,
        "the walk found {} cases",
        cases.len()
    );
    let (mut green, mut idle, mut judged) = (0, 0, 0);
    let mut unexpected: Vec<String> = Vec::new();
    let mut stale: Vec<String> = Vec::new();
    for (name, path) in &cases {
        let raw = fs::read_to_string(path).expect("a case file");
        let case: Case = diffctx_base::yaml::from_str(&raw)
            .unwrap_or_else(|e| panic!("{name} does not parse: {e}"));
        let listed = profile.red.iter().find(|(n, _)| n == name);
        match (run_case(profile, &case), listed) {
            (Verdict::NotApplicable, _) => idle += 1,
            (Verdict::Green(targets), None) => {
                green += 1;
                judged += targets;
            }
            (Verdict::Green(_), Some((_, reason))) => {
                stale.push(format!("{name} is green now; drop it from RED ({reason})"));
            }
            (Verdict::Red(_), Some(_)) => {}
            (Verdict::Red(failures), None) => {
                unexpected.push(format!("{name}:\n{}", failures.join("\n")));
            }
        }
    }
    eprintln!(
        "{lang} corpus: {} cases, {green} green, {} red as listed, {idle} assert nothing the \
         resolver answers, {judged} targets judged",
        cases.len(),
        profile.red.len()
    );
    assert!(
        green >= profile.min_green,
        "only {green} cases were judged green: the rest assert nothing the resolver answers"
    );
    assert!(
        judged >= profile.min_judged,
        "only {judged} targets were judged: the cases are passing by being skipped"
    );
    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "red but not listed:\n{}\nlisted but not red:\n{}",
        unexpected.join("\n\n"),
        stale.join("\n")
    );
}
