//! What the resolvers of neighbouring families write alike, once each: the engines differ
//! in their indexes, not in how they read a candidate list or a reach, or in what a name lands on.

use super::index::{DefRec, Path};
use super::{CandidateReason, Evidence, EvidenceKind, MAX_CANDIDATES, UnresolvedReason};
use diffctx_facts::facts::{Def, DefKey, DefKind, Name, Ref, Span, UseKind};
use std::collections::HashMap;

/// A type a value has, for the engines that follow a value to its type's methods.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Typed {
    /// A definition that holds the methods.
    Def(usize),
    /// An interface, trait object or bound: any type that has its methods.
    Dyn(usize),
    /// A type the repository does not hold.
    External,
    Unknown,
}

/// Where each name of a reference's qualifier is written, read back from the reference's own
/// site: a member in the middle of a chain is used where it stands, not where the chain ends.
/// A name the text does not show there keeps the reference's site.
pub(super) fn qualifier_sites(text: Option<&[u8]>, r: &Ref) -> Vec<Span> {
    let mut sites = vec![r.site.clone(); r.qualifier.len()];
    let Some(text) = text else {
        return sites;
    };
    let (mut end, mut line) = (r.site.bytes.start as usize, r.site.lines.0);
    for (index, name) in r.qualifier.iter().enumerate().rev() {
        while end > 0 && (text[end - 1].is_ascii_whitespace() || b".?!:".contains(&text[end - 1])) {
            end -= 1;
            line -= u32::from(text[end] == b'\n');
        }
        let start = end.saturating_sub(name.as_str().len());
        if text.get(start..end) != Some(name.as_str().as_bytes()) {
            break;
        }
        sites[index] = Span::new(start as u32..end as u32, (line, line));
        end = start;
    }
    sites
}

/// A file's definitions by path.
#[derive(Default)]
pub(super) struct Placed {
    /// By the path of the scope that holds them.
    pub children: HashMap<Path, Vec<usize>>,
    /// By their own path: twins, overloads and merged declarations share one.
    pub by_path: HashMap<Path, Vec<usize>>,
}

impl Placed {
    /// Files the definition `id` under its path.
    pub(super) fn place(&mut self, def: &Def, id: usize) -> Path {
        let mut path = def.local.container.clone();
        self.children.entry(path.clone()).or_default().push(id);
        path.push(def.local.name.clone());
        self.by_path.entry(path.clone()).or_default().push(id);
        path
    }

    /// The definitions the scope at `path` holds.
    pub(super) fn under(&self, path: &[Name]) -> &[usize] {
        self.children.get(path).map_or(&[], Vec::as_slice)
    }

    pub(super) fn named(&self, defs: &[DefRec], container: &[Name], name: &Name) -> Vec<usize> {
        let ids = self.under(container).iter().copied();
        ids.filter(|id| defs[*id].def.local.name == *name).collect()
    }
}

/// A get/set pair is two properties sharing one path: a lookup reaches both, never one.
pub(super) fn accessor_pair(defs: &[DefRec], twins: Option<&Vec<usize>>, id: usize) -> Vec<usize> {
    let property = |t: &usize| defs[*t].def.kind == DefKind::Property;
    let twins = twins.filter(|_| property(&id));
    twins.map_or(vec![id], |t| t.iter().copied().filter(property).collect())
}

/// What a name lands on, before it is a binding.
pub(super) enum Outcome {
    Found(usize, EvidenceKind),
    Candidates(Vec<usize>, CandidateReason),
    Unresolved(UnresolvedReason),
}

/// A `Declared` candidate keeps its reason only while its declaration is among the `kept`
/// targets with a stand-in beside it: alone, or with the declaration out of reach, it is
/// a call through an untyped receiver.
pub(super) fn stand_in(
    reason: CandidateReason,
    kept: &[DefKey],
    declaration: &DefKey,
) -> CandidateReason {
    if reason == CandidateReason::Declared && (kept.len() < 2 || kept[0] != *declaration) {
        CandidateReason::UntypedReceiver
    } else {
        reason
    }
}

/// What a name lands on, before it is a binding, for the engines whose finds are entities:
/// `E` is the engine's entity.
pub(super) enum EntityOutcome<E> {
    Found {
        entity: E,
        evidence: Evidence,
    },
    Candidates {
        ids: Vec<usize>,
        reason: CandidateReason,
    },
    Unresolved(UnresolvedReason),
}

impl<E> EntityOutcome<E> {
    /// One of `ids`, while they are few enough to say something.
    pub(super) fn one_of(ids: Vec<usize>, reason: CandidateReason) -> Self {
        match ids.len() {
            0 => Self::Unresolved(UnresolvedReason::NoCandidates),
            n if n > MAX_CANDIDATES => Self::Unresolved(UnresolvedReason::TooManyCandidates),
            _ => Self::Candidates { ids, reason },
        }
    }
}

/// A name's entity, how it was found and the modules it passed through.
pub(super) struct Hit<E> {
    pub entity: E,
    pub kind: EvidenceKind,
    pub through: Vec<usize>,
}

/// What a use of `r` on a value nothing types lands on: the `methods` of that name the file
/// `fits`, while they are few enough to say something. Where no type of the repository has one,
/// a call is the standard library's or a dependency's: no function is called with method syntax.
pub(super) fn untyped(
    methods: Option<&Vec<usize>>,
    r: &Ref,
    fits: impl Fn(&usize) -> bool,
) -> Outcome {
    let Some(methods) = methods else {
        return Outcome::Unresolved(if r.use_kind == UseKind::Call {
            UnresolvedReason::External
        } else {
            UnresolvedReason::UntypedRead
        });
    };
    let mut targets: Vec<usize> = methods.iter().copied().filter(fits).collect();
    targets.sort_unstable();
    targets.dedup();
    match targets.len() {
        0 => Outcome::Unresolved(UnresolvedReason::NoCandidates),
        n if n > MAX_CANDIDATES => Outcome::Unresolved(UnresolvedReason::TooManyCandidates),
        _ => Outcome::Candidates(targets, CandidateReason::UntypedReceiver),
    }
}

/// Every definition of an index, as the answer names it.
macro_rules! definitions_of {
    ($ix:expr) => {
        (($ix.defs).iter())
            .map(|rec| Definition::of(&$ix.files[rec.file].facts.path, &rec.key, &rec.def))
            .collect()
    };
}

/// What a reference of the Go and Rust engines binds. An engine says where a chain starts and
/// how many of its names that takes (`chain_from`), the member a type holds (`link`) and the
/// type that has (`value_type`); `CONSTRUCTED` and `CALLABLE` are the kinds a call makes a
/// value of and an argument hands on, `WALKS_DYN` whether an interface's members are followed.
macro_rules! chained_engine_methods {
    () => {
        /// A name handed on is a function passed by name, or a plain read of a constant or a
        /// field in an argument position.
        fn relation_of(&self, kind: UseKind, target: Option<usize>) -> Relation {
            match (kind, target.map(|t| self.ix.defs[t].def.kind)) {
                (UseKind::Call, Some(k)) if CONSTRUCTED.contains(&k) => Relation::Instantiates,
                (UseKind::PassAsValue, Some(k)) if !CALLABLE.contains(&k) => Relation::Reads,
                _ => plain_relation(kind),
            }
        }

        fn landed(&self, f: usize, outcome: Outcome) -> (Resolution, Option<usize>) {
            let resolution = match outcome {
                Outcome::Found(d, kind) if self.reachable(f, d) => {
                    return (self.resolved(d, kind), Some(d));
                }
                Outcome::Found(..) => unresolved(UnresolvedReason::OutsideProject),
                Outcome::Candidates(mut ids, reason) => {
                    ids.retain(|d| self.reachable(f, *d));
                    if ids.is_empty() {
                        unresolved(UnresolvedReason::NoCandidates)
                    } else {
                        self.candidates(&ids, reason)
                    }
                }
                Outcome::Unresolved(reason) => unresolved(reason),
            };
            (resolution, None)
        }

        fn bind_chain(&self, f: usize, r: &Ref, out: &mut Vec<Binding>) {
            let reads = self.chain_reads(f, r);
            if reads.is_empty() {
                return;
            }
            let sites = twins::qualifier_sites(self.text(f).as_deref(), r);
            for (index, name, resolution) in reads {
                out.push(Binding {
                    site: sites[index].clone(),
                    name,
                    ..Binding::of(self.path_of(f), r, Relation::Reads, resolution)
                });
            }
        }

        /// The members a chain passes through on its way to its last name are read:
        /// `x.Request.URL` reads the field `Request`. Where nothing types the value each is an
        /// untyped read like the last name; a type the repository does not hold says nothing of
        /// ours. A member its type lacks is the line a removal strands: it is bound to nothing,
        /// as the last name is.
        fn chain_reads(&self, f: usize, r: &Ref) -> Vec<(usize, Name, Resolution)> {
            let mut reads = Vec::new();
            let Some((mut at, skip, said)) = self.chain_from(f, r) else {
                return reads;
            };
            for (index, field) in r.qualifier.iter().enumerate().skip(skip) {
                match at {
                    Typed::Dyn(_) if !WALKS_DYN => break,
                    Typed::External => break,
                    Typed::Def(t) | Typed::Dyn(t) => {
                        let Some((m, how)) = self.link(t, field, said) else {
                            let lacks = unresolved(UnresolvedReason::NoMember);
                            reads.push((index, field.clone(), lacks));
                            break;
                        };
                        if self.ix.defs[m].def.kind != DefKind::Field {
                            break;
                        }
                        if self.reachable(f, m) {
                            reads.push((index, field.clone(), self.resolved(m, how)));
                        }
                        at = self.value_type(m);
                    }
                    Typed::Unknown => {
                        let untyped = unresolved(UnresolvedReason::UntypedRead);
                        reads.push((index, field.clone(), untyped));
                    }
                }
            }
            reads
        }
    };
}

/// What a resolved or candidate resolution names, for the engines that keep an index of definitions.
macro_rules! ground_methods {
    () => {
        fn resolved(&self, id: usize, how: EvidenceKind) -> Resolution {
            Resolution::Resolved {
                target: self.ix.defs[id].key.clone(),
                evidence: Evidence::new(how),
            }
        }

        fn candidates(&self, ids: &[usize], reason: CandidateReason) -> Resolution {
            let mut targets: Vec<DefKey> = Vec::new();
            for id in ids {
                let key = self.ix.defs[*id].key.clone();
                if !targets.contains(&key) {
                    targets.push(key);
                }
            }
            Resolution::Candidate { targets, reason }
        }
    };
}

/// Of the definitions, those the file may use (what `reach` allows); the reason when none is.
macro_rules! reachable_by_reach {
    () => {
        fn reachable(
            &self,
            f: usize,
            ids: Vec<usize>,
        ) -> std::result::Result<Vec<usize>, UnresolvedReason> {
            let mut blocked = None;
            let kept: Vec<usize> = ids
                .into_iter()
                .filter(|id| match self.reach(f, *id) {
                    Ok(()) => true,
                    Err(reason) => {
                        blocked = Some(reason);
                        false
                    }
                })
                .collect();
            match (kept.is_empty(), blocked) {
                (true, Some(reason)) => Err(reason),
                _ => Ok(kept),
            }
        }
    };
}

/// The object a variable holds, computed once per definition; a cycle reads as unknown.
macro_rules! var_instance_memo {
    () => {
        fn var_instance(&self, id: usize) -> Entity {
            if let Some(known) = self.instances.borrow().get(&id) {
                return known.clone();
            }
            self.instances.borrow_mut().insert(id, Entity::Unknown);
            let found = self.compute_var_instance(id);
            self.instances.borrow_mut().insert(id, found.clone());
            found
        }
    };
}

/// Whether a name used in file `f` may refer to the definition: one project, a declared
/// dependency, or no project at all.
macro_rules! reachable_by_project {
    () => {
        fn reachable(&self, f: usize, def: usize) -> bool {
            let used = self.ix.defs[def].file;
            used == f
                || self
                    .workspace
                    .may_reference(self.path_of(f).as_str(), self.path_of(used).as_str())
        }
    };
}

/// The definitions of an index by the path that names them.
macro_rules! path_index {
    () => {
        /// The definition a path names: the primary of its twins.
        fn owner(&self, file: usize, path: &[Name]) -> Option<usize> {
            let ids = self.files[file].placed.by_path.get(path)?;
            ids.iter()
                .copied()
                .find(|id| self.defs[*id].def.local.disambig.is_none())
                .or_else(|| ids.first().copied())
        }

        fn file_path(&self, file: usize) -> &str {
            self.files[file].facts.path.as_str()
        }
    };
}

/// What several definitions of one name are to a use, and what a call through `class` to `member` lands on: the member it names, and the
/// overrides below `class` that may run in its place.
macro_rules! through_declaration {
    () => {
        /// One definition resolves; several of one name (overloads, twins in two files)
        /// are a candidate each.
        fn resolved_or_candidates(&self, ids: &[usize], how: EvidenceKind) -> Resolution {
            match ids {
                [one] => self.resolved(*one, how),
                [] => unresolved(UnresolvedReason::NoBinding),
                many => self.candidates(many, CandidateReason::Overloaded),
            }
        }

        /// Whether a type below `class`, other than the one that declares `member`, holds `id`.
        fn held_below(&self, class: usize, member: usize, id: usize) -> bool {
            self.holder_of(id).is_some_and(|owner| {
                owner != class
                    && self.holder_of(member) != Some(owner)
                    && self.is_subtype(owner, class, 0)
            })
        }

        fn through_declaration(
            &self,
            class: usize,
            member: usize,
            how: EvidenceKind,
        ) -> Resolution {
            let mut all = vec![member];
            all.extend(self.implementations(class, member));
            // An interface the repository never implements (a remote client's) only passes the
            // member on: what runs is an implementation of the type that declares it.
            let interface = |id: usize| self.ix.defs[id].def.kind == DefKind::Interface;
            if let [_] = all[..]
                && interface(class)
                && let Some(declares) = self.holder_of(member).filter(|h| *h != class)
                && !(0..self.ix.defs.len())
                    .any(|id| !interface(id) && self.is_subtype(id, class, 0))
            {
                all.extend(self.implementations(declares, member));
            }
            if all.len() == 1 {
                self.resolved(member, how)
            } else {
                self.candidates(&all, CandidateReason::Declared)
            }
        }
    };
}

/// The Java and Kotlin engines' common methods.
macro_rules! jvm_engine_methods {
    () => {
        through_declaration!();

        fn run(&self, ctx: &AnalysisContext) -> (Vec<Definition>, Vec<Binding>, bool) {
            let mut bindings = Vec::new();
            let mut stopped = false;
            'files: for (f, file) in self.ix.files.iter().enumerate() {
                if file.foreign {
                    continue;
                }
                for fact in &file.facts.blob.facts {
                    if expired(&ctx.run) {
                        stopped = true;
                        break 'files;
                    }
                    if let Fact::Reference(r) = fact {
                        self.reference(f, r, &mut bindings);
                    }
                }
                for import in &file.imports {
                    self.import(f, import, &mut bindings);
                }
            }
            // A member overrides by what its supertypes hold, said or not; one that says so overrides a base we lack.
            for (id, rec) in (self.ix.defs.iter().enumerate())
                .filter(|(_, rec)| !self.ix.files[rec.file].foreign)
            {
                let Some(said) = self.states_override(id) else {
                    continue;
                };
                let resolution = self.overrides(id);
                if said || !matches!(resolution, Resolution::Unresolved { .. }) {
                    let file = &self.ix.files[rec.file].facts.path;
                    let name = &rec.def.local.name;
                    bindings.push(Binding {
                        from: $crate::resolve::Scope::Def(rec.key.local.clone()),
                        ..Binding::declared(file, &rec.def, Relation::Overrides, name, resolution)
                    });
                }
            }
            let definitions = self
                .ix
                .defs
                .iter()
                .filter(|rec| !self.ix.files[rec.file].foreign && rec.def.local == rec.key.local)
                .map(|rec| Definition::of(&self.ix.files[rec.file].facts.path, &rec.key, &rec.def))
                .collect();
            (definitions, bindings, stopped)
        }

        reachable_by_reach!();

        fn pick(&self, f: usize, ids: Vec<usize>, how: EvidenceKind) -> Found {
            match self.reachable(f, ids) {
                Ok(kept) if !kept.is_empty() => Found::Defs(kept, how),
                Ok(_) => Found::Nothing,
                Err(reason) => Found::Blocked(reason),
            }
        }

        /// The definitions an explicit import names: a type of a package, or a
        /// static member or nested type of a type.
        fn import_targets(&self, import: &ImportRec) -> Vec<usize> {
            let Some((name, owners)) = import.path.split_last() else {
                return Vec::new();
            };
            self.named_in(owners, &Name::new(name.as_str()))
        }

        /// What an on-demand import brings under `name`: the types of a package, or
        /// the static members of a type.
        fn wildcard_targets(&self, import: &ImportRec, name: &Name) -> Vec<usize> {
            self.named_in(&import.path, name)
        }

        /// Whether `sub` is `sup` or inherits from it.
        fn is_subtype(&self, sub: usize, sup: usize, depth: usize) -> bool {
            sub == sup
                || (depth < MAX_DEPTH
                    && self.supers_of(sub).iter().any(|s| match s {
                        Super::Repo(id) => self.is_subtype(*id, sup, depth + 1),
                        Super::Foreign(_) => false,
                    }))
        }

        /// Whether some type the class inherits from lives outside the repository,
        /// where an unfound member most likely is.
        fn open_above(&self, class: usize, depth: usize) -> bool {
            depth < MAX_DEPTH
                && self.supers_of(class).iter().any(|s| match s {
                    Super::Foreign(_) => true,
                    Super::Repo(id) => self.open_above(*id, depth + 1),
                })
        }

        /// Whether the type inherits from a type of that name outside the
        /// repository.
        fn has_foreign_super(&self, class: usize, name: &Name, depth: usize) -> bool {
            depth < MAX_DEPTH
                && self.supers_of(class).iter().any(|s| match s {
                    Super::Foreign(n) => n == name,
                    Super::Repo(id) => self.has_foreign_super(*id, name, depth + 1),
                })
        }

        /// Whether a name used in file `f` may be the definition: the projects allow it, and so
        /// does its visibility.
        fn reach(&self, f: usize, id: usize) -> std::result::Result<(), UnresolvedReason> {
            let rec = &self.ix.defs[id];
            if rec.file == f {
                return Ok(());
            }
            let (used, own) = (self.ix.file_path(f), self.ix.file_path(rec.file));
            if !self.workspace.may_reference(used, own) {
                return Err(UnresolvedReason::OutsideProject);
            }
            self.hidden(f, rec).map_or(Ok(()), Err)
        }

        /// The top-level declarations of a package called `name`.
        fn tops_named(&self, package: &str, name: &Name) -> &[usize] {
            let tops = self.ix.tops.get(&(package.to_string(), name.clone()));
            tops.map_or(&[], Vec::as_slice)
        }

        /// Of the definitions, the types a name can stand for.
        fn types_in(&self, ids: &[usize]) -> Vec<usize> {
            let typed = |id: &usize| {
                let def = &self.ix.defs[*id].def;
                is_type(def.kind) && !is_extension(def)
            };
            ids.iter().copied().filter(typed).collect()
        }

        fn types_named(&self, ids: &[usize], name: &Name) -> Vec<usize> {
            let mut ids = self.types_in(ids);
            ids.retain(|id| self.ix.defs[*id].def.local.name == *name);
            ids
        }

        /// The type of the name in the innermost scope around that declares one.
        fn local_type(&self, f: usize, scope: &[Name], name: &Name) -> Option<Found> {
            let children = &self.ix.files[f].placed.children;
            (0..=scope.len()).rev().find_map(|depth| {
                let ids = self.types_named(children.get(&scope[..depth])?, name);
                (!ids.is_empty()).then_some(Found::Defs(ids, EvidenceKind::SameScope))
            })
        }

        /// The type of the name that an import, the package or a wildcard import brings into
        /// the file. An import that renames (`as M`) names a type of another spelling.
        fn type_in_view(&self, f: usize, name: &Name) -> Found {
            let file = &self.ix.files[f];
            if let Some(import) = file.imports.iter().find(|i| i.local.as_ref() == Some(name)) {
                let ids = self.types_in(&self.import_targets(import));
                return if ids.is_empty() {
                    Found::External
                } else {
                    self.pick(f, ids, EvidenceKind::ImportedName)
                };
            }
            let here = self.types_in(self.tops_named(&file.package, name));
            if !here.is_empty() {
                return self.pick(f, here, EvidenceKind::SameScope);
            }
            for import in file.imports.iter().filter(|i| i.wildcard) {
                let ids = self.types_named(&self.wildcard_targets(import, name), name);
                if !ids.is_empty() {
                    return self.pick(f, ids, EvidenceKind::StarImport);
                }
            }
            Found::Nothing
        }

        /// The declarations named `name` in a package or type, `owners` being the
        /// dotted path.
        fn named_in(&self, owners: &[String], name: &Name) -> Vec<usize> {
            let (package, types) = owners.split_at(self.package_len(owners));
            let package = package.join(".");
            let Some((first, nested)) = types.split_first() else {
                return self.tops_named(&package, name).to_vec();
            };
            let mut holders: Vec<usize> =
                $crate::resolve::index::ids_of(&self.ix.types, &Name::new(first.as_str()))
                    .filter(|id| {
                        let rec = &self.ix.defs[*id];
                        rec.def.local.container.is_empty()
                            && self.ix.files[rec.file].package == package
                    })
                    .collect();
            for segment in nested {
                holders = holders
                    .into_iter()
                    .flat_map(|h| self.children_of(h))
                    .filter(|c| {
                        let def = &self.ix.defs[*c].def;
                        is_type(def.kind) && def.local.name.as_str() == segment
                    })
                    .collect();
            }
            holders
                .into_iter()
                .flat_map(|h| self.members_named(h, name))
                .collect()
        }

        /// A declaration the file can name with no receiver, called `name`: one an import
        /// names, its own, its package's, one a wildcard import brings.
        fn top_level(&self, f: usize, name: &Name, wanted: fn(DefKind) -> bool) -> Found {
            let file = &self.ix.files[f];
            let fits = |ids: &[usize]| -> Vec<usize> {
                ids.iter()
                    .copied()
                    .filter(|id| wanted(self.ix.defs[*id].def.kind) && self.stands_alone(*id))
                    .collect()
            };
            if let Some(import) = file.imports.iter().find(|i| i.local.as_ref() == Some(name)) {
                let named = self.import_targets(import);
                let ids = fits(&named);
                return if named.is_empty() {
                    Found::External
                } else if ids.is_empty() {
                    Found::Nothing
                } else {
                    self.pick(f, ids, EvidenceKind::ImportedName)
                };
            }
            let own = file.placed.children.get(&Vec::new());
            let mut mine = own.map_or_else(Vec::new, |ids| fits(ids));
            mine.retain(|id| self.ix.defs[*id].def.local.name == *name);
            if !mine.is_empty() {
                return Found::Defs(mine, EvidenceKind::SameScope);
            }
            let here = fits(self.tops_named(&file.package, name));
            if !here.is_empty() {
                return self.pick(f, here, EvidenceKind::SameScope);
            }
            let mut wildcards: Vec<usize> = Vec::new();
            for import in file.imports.iter().filter(|i| i.wildcard) {
                wildcards.extend(fits(&self.wildcard_targets(import, name)));
            }
            if !wildcards.is_empty() {
                return self.pick(f, wildcards, EvidenceKind::StarImport);
            }
            Found::Nothing
        }

        /// The type or package the first name of a chain stands for.
        fn type_or_package(&self, f: usize, scope: &[Name], name: &Name) -> Option<Ent> {
            match self.resolve_type(f, scope, name) {
                Found::Defs(ids, _) => Some(Ent::Type(ids[0])),
                Found::Blocked(_) => Some(Ent::Outside),
                _ => {
                    let text = name.as_str();
                    let package = self.ix.packages.contains(text);
                    package.then(|| Ent::Package(text.to_string()))
                }
            }
        }

        /// What a chain of names stands for.
        fn chain(&self, f: usize, scope: &[Name], names: &[Name], depth: usize) -> Ent {
            let head = self.head_entity(f, scope, &names[0], depth);
            self.walk(f, head, &names[1..], depth)
        }

        fn walk(&self, f: usize, head: Ent, names: &[Name], depth: usize) -> Ent {
            let step = |entity: Ent, name: &Name| self.step(f, &entity, name, depth);
            names.iter().fold(head, step)
        }

        /// What stands before the last name of a reference.
        fn chain_head(&self, f: usize, scope: &[Name], r: &Ref) -> Head {
            // A typed or constructed head is the first name of the chain itself; the
            // self receiver stands before it.
            let Some((_, rest)) = r.qualifier.split_first() else {
                return Head::Bare;
            };
            let (heads, rest, how) = match &r.receiver {
                Receiver::Typed(written) => (
                    self.type_ents(f, scope, None, &Name::new(written.as_str()), 0),
                    rest,
                    EvidenceKind::TypedReceiver,
                ),
                Receiver::CallResult(chain) => (
                    vec![self.call_result(f, scope, chain, 0)],
                    rest,
                    EvidenceKind::Constructed,
                ),
                Receiver::Unknown => (vec![Ent::Unknown], rest, EvidenceKind::TypedReceiver),
                Receiver::SelfType => (
                    vec![self.this(f, scope).map_or(Ent::Unknown, Ent::Instance)],
                    r.qualifier.as_slice(),
                    EvidenceKind::SelfReceiver,
                ),
                Receiver::None | Receiver::Module(_) | Receiver::New(_) => (
                    vec![self.head_entity(f, scope, &r.qualifier[0], 0)],
                    rest,
                    EvidenceKind::ModuleAttribute,
                ),
            };
            let walked = heads.into_iter().map(|head| self.walk(f, head, rest, 0));
            Head::Resolved(self.settle(walked.collect(), &r.name), how)
        }

        /// What a found name is to a use; `None` when nothing was found.
        fn landed(&self, found: Found) -> Option<Resolution> {
            match found {
                Found::Defs(ids, how) => Some(self.resolved_or_candidates(&ids, how)),
                Found::Blocked(reason) => Some(unresolved(reason)),
                Found::External => Some(unresolved(UnresolvedReason::External)),
                Found::Nothing => None,
            }
        }

        fn found_use(
            &self,
            r: &Ref,
            plain: Relation,
            found: Found,
        ) -> Option<(Relation, Resolution)> {
            let relation = match &found {
                Found::Defs(ids, _) => relation_for(r.use_kind, self.ix.defs[ids[0]].def.kind),
                _ => plain,
            };
            Some((relation, self.landed(found)?))
        }

        fn type_use(&self, f: usize, scope: &[Name], r: &Ref) -> (Relation, Resolution) {
            let resolution = if r.qualifier.is_empty() {
                let found = self.resolve_type(f, scope, &r.name);
                self.landed(found).unwrap_or_else(|| {
                    let outside = r.name.as_str().starts_with(char::is_uppercase)
                        && !self.declared_type(&r.name);
                    unresolved(if outside {
                        UnresolvedReason::External
                    } else {
                        UnresolvedReason::NoBinding
                    })
                })
            } else {
                match self.chain(f, scope, &r.qualifier, 0) {
                    Ent::Type(class) | Ent::Instance(class) => self
                        .nested_type(class, &r.name)
                        .map_or(unresolved(UnresolvedReason::NoMember), |id| {
                            self.resolved(id, EvidenceKind::ModuleAttribute)
                        }),
                    Ent::Package(package) => {
                        let ids = self.types_in(self.tops_named(&package, &r.name));
                        self.landed(self.pick(f, ids, EvidenceKind::ModuleAttribute))
                            .unwrap_or_else(|| unresolved(UnresolvedReason::External))
                    }
                    Ent::Outside => unresolved(UnresolvedReason::OutsideProject),
                    _ => unresolved(UnresolvedReason::External),
                }
            };
            (Relation::TypeUses, resolution)
        }

        /// The member of the class, or of what it inherits, that a use names.
        fn member_of(
            &self,
            f: usize,
            r: &Ref,
            class: usize,
            statics: bool,
            how: EvidenceKind,
        ) -> Option<(Relation, Resolution)> {
            let (ids, inherited) = self.members_of(class, &r.name, statics, 0)?;
            // A static in scope is written without its type: what replaces it may run.
            let through_type = statics && how != EvidenceKind::SameScope;
            let how = if inherited {
                EvidenceKind::Inherited
            } else {
                how
            };
            Some(self.member_result(f, r, class, &ids, how, through_type))
        }

        /// What a use of a receiver's own member, nested type or declaration lands on; `None`
        /// when the receiver has none of the name.
        fn answered(
            &self,
            f: usize,
            r: &Ref,
            entity: &Ent,
            how: EvidenceKind,
        ) -> Option<(Relation, Resolution)> {
            match entity {
                Ent::Instance(class) => self.member_of(f, r, *class, false, how),
                Ent::Type(class) => self.member_of(f, r, *class, true, how).or_else(|| {
                    let id = self.nested_type(*class, &r.name)?;
                    let relation = relation_for(r.use_kind, self.ix.defs[id].def.kind);
                    Some((relation, self.resolved(id, EvidenceKind::ModuleAttribute)))
                }),
                Ent::Package(package) => {
                    let mut ids = self.tops_named(package, &r.name).to_vec();
                    ids.retain(|id| !is_extension(&self.ix.defs[*id].def));
                    let found = self.pick(f, ids, EvidenceKind::ModuleAttribute);
                    self.found_use(r, plain_relation(r.use_kind), found)
                }
                _ => None,
            }
        }

        /// A use whose receiver has no member of the name: why, or what it may still be.
        fn unanswered(
            &self,
            f: usize,
            scope: &[Name],
            r: &Ref,
            entity: &Ent,
        ) -> (Relation, Resolution) {
            let resolution = match entity {
                Ent::Instance(class) | Ent::Type(class) if self.open_above(*class, 0) => {
                    unresolved(UnresolvedReason::ExternalBase)
                }
                Ent::Instance(_) | Ent::Type(_) => unresolved(UnresolvedReason::NoMember),
                Ent::Foreign(held) => self
                    .foreign_holder(f, scope, held, r)
                    .unwrap_or_else(|| unresolved(UnresolvedReason::External)),
                Ent::External | Ent::Package(_) => unresolved(UnresolvedReason::External),
                Ent::Outside => unresolved(UnresolvedReason::OutsideProject),
                Ent::Unknown => self.untyped(f, r),
            };
            (plain_relation(r.use_kind), resolution)
        }

        /// A bare name with a receiver before it: `this.x`, or one only a call or nothing types.
        fn received(
            &self,
            f: usize,
            scope: &[Name],
            r: &Ref,
            plain: Relation,
        ) -> Option<(Relation, Resolution)> {
            match &r.receiver {
                Receiver::SelfType => Some(
                    self.this(f, scope)
                        .and_then(|class| {
                            self.member_of(f, r, class, false, EvidenceKind::SelfReceiver)
                        })
                        .unwrap_or((plain, unresolved(UnresolvedReason::NoMember))),
                ),
                Receiver::Unknown => Some((plain, self.untyped(f, r))),
                Receiver::CallResult(chain) => {
                    let entity = self.call_result(f, scope, chain, 0);
                    Some(self.apply(f, scope, r, entity, EvidenceKind::Constructed))
                }
                _ => None,
            }
        }

        /// The members of the name, of any type, that the file may use and `fits` accepts: a
        /// candidate each, `None` when there is none.
        fn any_member(
            &self,
            f: usize,
            r: &Ref,
            reason: CandidateReason,
            fits: impl Fn(usize) -> bool,
        ) -> Option<Resolution> {
            let named = $crate::resolve::index::ids_of(&self.ix.members, &r.name);
            let pool: Vec<usize> = named
                .filter(|id| self.reach(f, *id).is_ok() && fits(*id))
                .collect();
            match pool.len() {
                0 => None,
                n if n > MAX_CANDIDATES => Some(unresolved(UnresolvedReason::TooManyCandidates)),
                _ => Some(self.candidates(&pool, reason)),
            }
        }

        /// A call or read through a receiver nothing types: the methods of that name
        /// of the types the file can hold a value of.
        fn untyped(&self, f: usize, r: &Ref) -> Resolution {
            if !matches!(r.use_kind, UseKind::Call | UseKind::PassAsValue) {
                return unresolved(UnresolvedReason::UntypedRead);
            }
            self.any_member(f, r, CandidateReason::UntypedReceiver, |id| {
                is_callable(self.ix.defs[id].def.kind) && self.may_hold(f, id)
            })
            .unwrap_or_else(|| unresolved(UnresolvedReason::NoCandidates))
        }

        fn import(&self, f: usize, import: &ImportRec, out: &mut Vec<Binding>) {
            let Some((last, owners)) = import.path.split_last() else {
                return;
            };
            let (name, resolution) = if import.wildcard {
                if self.declares(&import.path) {
                    return;
                }
                let package = Name::new(import.path.join(".").as_str());
                (package, unresolved(UnresolvedReason::External))
            } else {
                let ids = self.import_targets(import);
                let found = self.landed(self.pick(f, ids, EvidenceKind::ImportedName));
                let resolution = found.unwrap_or_else(|| {
                    let package = owners[..package_len(owners)].join(".");
                    unresolved(if self.ix.packages.contains(&package) {
                        UnresolvedReason::NoBinding
                    } else {
                        UnresolvedReason::External
                    })
                });
                (Name::new(last.as_str()), resolution)
            };
            out.push(Binding {
                file: self.ix.files[f].facts.path.clone(),
                site: import.site.clone(),
                from: import.scope.clone(),
                relation: Relation::Imports,
                name,
                resolution,
                entry_guard: false,
            });
        }

        /// A call on a value of a type the repository does not declare, which may still
        /// hold a class of it: `Any`, `Object`, a type parameter, or a type a class
        /// extends or implements. The candidates are that class's methods of the name; a
        /// type no class inherits from stays outside the repository.
        fn foreign_holder(
            &self,
            f: usize,
            scope: &[Name],
            held: &Name,
            r: &Ref,
        ) -> Option<Resolution> {
            if !matches!(r.use_kind, UseKind::Call | UseKind::PassAsValue) {
                return None;
            }
            let open = matches!(held.as_str(), "Any" | "Object")
                || self.type_param_bounds(f, scope, None, held).is_some();
            self.any_member(f, r, CandidateReason::AnyReceiver, |id| {
                is_callable(self.ix.defs[id].def.kind)
                    && (open
                        || self
                            .holder_of(id)
                            .is_some_and(|class| self.has_foreign_super(class, held, 0)))
            })
        }

        /// The bounds of the type parameter `name` as the declaration `own` and the
        /// ones around `scope` state them, the innermost declaring it; none when no
        /// declaration does.
        fn type_param_bounds(
            &self,
            f: usize,
            scope: &[Name],
            own: Option<usize>,
            name: &Name,
        ) -> Option<Vec<Name>> {
            let bounds_in = |ids: &[usize]| -> Option<Vec<Name>> {
                let mut found: Option<Vec<Name>> = None;
                for id in ids {
                    let params = &self.ix.defs[*id].sig.type_params;
                    if let Some((_, bounds)) = params.iter().find(|(n, _)| n == name.as_str()) {
                        found
                            .get_or_insert_with(Vec::new)
                            .extend(bounds.iter().map(|b| Name::new(b.as_str())));
                    }
                }
                found
            };
            if let Some(found) = own.and_then(|id| bounds_in(&[id])) {
                return Some(found);
            }
            let file = &self.ix.files[f];
            (1..=scope.len()).rev().find_map(|depth| {
                let ids = file.placed.by_path.get(&scope[..depth])?;
                bounds_in(ids)
            })
        }

        /// What a written type stands for, one entity per bound when it is a type
        /// parameter: a value of such a type has the members of each of its bounds.
        fn type_ents(
            &self,
            f: usize,
            scope: &[Name],
            own: Option<usize>,
            name: &Name,
            depth: usize,
        ) -> Vec<Ent> {
            if let Some(bounds) = self.type_param_bounds(f, scope, own, name) {
                if depth >= MAX_DEPTH {
                    return vec![Ent::Unknown];
                }
                let ents: Vec<Ent> = bounds
                    .iter()
                    .flat_map(|bound| self.type_ents(f, scope, own, bound, depth + 1))
                    .collect();
                // An unbounded parameter is an `Object` the repository does not declare.
                return if ents.is_empty() {
                    vec![Ent::Foreign(name.clone())]
                } else {
                    ents
                };
            }
            vec![self.type_ent(f, scope, name)]
        }

        /// [`Self::type_ents`] as the one entity a stored value stands for: a type
        /// parameter with several bounds is not told apart before its member is
        /// known.
        fn bound_ent(&self, f: usize, scope: &[Name], own: Option<usize>, name: &Name) -> Ent {
            let mut ents = self.type_ents(f, scope, own, name, 0);
            if ents.len() > 1 {
                return Ent::Unknown;
            }
            ents.swap_remove(0)
        }

        /// The entity of a receiver typed by a type parameter with several bounds:
        /// the one that has the member, else one the repository does not declare,
        /// which may.
        fn settle(&self, mut heads: Vec<Ent>, member: &Name) -> Ent {
            let holds = |e: &Ent| match e {
                Ent::Instance(class) | Ent::Type(class) => self
                    .members_of(*class, member, matches!(e, Ent::Type(_)), 0)
                    .is_some(),
                _ => false,
            };
            let at = if heads.len() > 1 {
                heads
                    .iter()
                    .position(holds)
                    .or_else(|| heads.iter().position(|e| matches!(e, Ent::Unknown)))
                    .or_else(|| heads.iter().position(|e| !matches!(e, Ent::Instance(_))))
                    .unwrap_or(0)
            } else {
                0
            };
            heads.swap_remove(at)
        }

        fn local_visible(&self, f: usize, name: &Name, at: u32) -> bool {
            self.ix.files[f]
                .locals
                .get(name)
                .is_some_and(|ranges| ranges.iter().any(|r| r.contains(&at)))
        }

        fn reference(&self, f: usize, r: &Ref, out: &mut Vec<Binding>) {
            let file = &self.ix.files[f];
            let scope = scope_path(&r.enclosing);
            let (relation, resolution) = match r.use_kind {
                UseKind::Override => return,
                UseKind::TypeUse => self.type_use(f, &scope, r),
                _ => self.value_use(f, &scope, r),
            };
            out.push(Binding::of(&file.facts.path, r, relation, resolution));
        }

        /// What the member overrides in its supertypes; a supertype the file cannot reach may be any type of that name.
        fn overrides(&self, member: usize) -> Resolution {
            let supers = self.holder_of(member).map(|h| self.supers_of(h));
            let name = &self.ix.defs[member].def.local.name;
            let (mut found, mut hidden) = (Vec::new(), Vec::new());
            for s in supers.iter().flat_map(|s| s.iter()) {
                let (types, into) = match s {
                    Super::Repo(id) => (vec![*id], &mut found),
                    Super::Foreign(n) => (
                        self.ix.types.get(n).map_or_else(Vec::new, Vec::clone),
                        &mut hidden,
                    ),
                };
                for ty in types {
                    if let Some((ids, _)) = self.members_of(ty, name, false, 0) {
                        into.extend(ids.into_iter().filter(|i| self.answers(member, *i)));
                    }
                }
            }
            match (found.as_slice(), hidden.as_slice()) {
                ([], []) => unresolved(UnresolvedReason::External),
                ([], many) => self.candidates(many, CandidateReason::AnyNamespace),
                ([one], _) => self.resolved(*one, EvidenceKind::Overridden),
                (many, _) => self.candidates(many, CandidateReason::Overloaded),
            }
        }

        /// The type a member is declared in.
        fn holder_of(&self, member: usize) -> Option<usize> {
            let rec = &self.ix.defs[member];
            let container = &rec.def.local.container;
            if container.is_empty() {
                return None;
            }
            self.ix
                .owner(rec.file, container)
                .filter(|h| is_type(self.ix.defs[*h].def.kind))
        }

        /// Whether a file can hold a value of the member's type without spelling it:
        /// it is that file, shares the package, or names the type or one it inherits
        /// from.
        fn may_hold(&self, f: usize, member: usize) -> bool {
            let rec = &self.ix.defs[member];
            let file = &self.ix.files[f];
            if rec.file == f || self.ix.files[rec.file].package == file.package {
                return true;
            }
            let Some(owner) = self.holder_of(member) else {
                return true;
            };
            let mut related: Vec<Name> = vec![self.ix.defs[owner].def.local.name.clone()];
            related.extend(self.supers_of(owner).iter().map(|s| match s {
                Super::Repo(id) => self.ix.defs[*id].def.local.name.clone(),
                Super::Foreign(n) => n.clone(),
            }));
            related.iter().any(|n| file.names.contains(n))
                || file.imports.iter().any(|i| {
                    i.path
                        .last()
                        .is_some_and(|l| related.iter().any(|n| n.as_str() == l))
                })
        }
    };
}

/// The text of a file of the index, read once; a failed read is a loss, and no text.
macro_rules! file_text {
    () => {
        fn text(&self, f: usize) -> Option<Bytes> {
            if let Some(known) = self.texts.borrow().get(&f) {
                return known.clone();
            }
            let path = &self.ix.files[f].facts.path;
            let read = match self.reader.read(path) {
                Ok(read) => read,
                Err(_) => {
                    self.losses.borrow_mut().push(Loss::ReadFailed {
                        path: path.clone(),
                        side: self.side,
                    });
                    None
                }
            };
            self.texts.borrow_mut().insert(f, read.clone());
            read
        }
    };
}
