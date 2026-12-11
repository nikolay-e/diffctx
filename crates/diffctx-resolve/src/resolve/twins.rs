//! What the resolvers of neighbouring families write alike, once each: the engines differ
//! in their indexes, not in how they read a candidate list or a reach, or in what a name lands on.

use super::index::{DefRec, Path};
use super::{CandidateReason, Evidence, EvidenceKind, UnresolvedReason};
use diffctx_facts::facts::{DefKey, DefKind, Name, Ref, Span};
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

pub(super) fn named_in(
    defs: &[DefRec],
    children: &HashMap<Path, Vec<usize>>,
    container: &[Name],
    name: &Name,
) -> Vec<usize> {
    let ids = children.get(container).into_iter().flatten().copied();
    ids.filter(|id| defs[*id].def.local.name == *name).collect()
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

/// A name's entity, how it was found and the modules it passed through.
pub(super) struct Hit<E> {
    pub entity: E,
    pub kind: EvidenceKind,
    pub through: Vec<usize>,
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

/// What a call through `class` to `member` lands on: the member it names, and the
/// overrides below `class` that may run in its place.
macro_rules! through_declaration {
    () => {
        fn through_declaration(
            &self,
            class: usize,
            member: usize,
            how: EvidenceKind,
        ) -> Resolution {
            let mut all = vec![member];
            all.extend(self.implementations(class, member));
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
                    bindings.push(Binding {
                        file: self.ix.files[rec.file].facts.path.clone(),
                        site: rec.def.name_span.clone(),
                        from: Scope::Def(rec.def.local.clone()),
                        relation: Relation::Overrides,
                        name: rec.def.local.name.clone(),
                        resolution,
                        entry_guard: false,
                    });
                }
            }
            let definitions = self
                .ix
                .defs
                .iter()
                .filter(|rec| !self.ix.files[rec.file].foreign)
                .map(|rec| Definition {
                    file: self.ix.files[rec.file].facts.path.clone(),
                    key: rec.key.clone(),
                    kind: rec.def.kind,
                    span: rec.def.span.clone(),
                    name_span: rec.def.name_span.clone(),
                })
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
            let pool: Vec<usize> = self
                .ix
                .members
                .get(&r.name)
                .into_iter()
                .flatten()
                .copied()
                .filter(|id| is_callable(self.ix.defs[*id].def.kind))
                .filter(|id| self.reach(f, *id).is_ok())
                .filter(|id| {
                    open || self
                        .holder_of(*id)
                        .is_some_and(|class| self.has_foreign_super(class, held, 0))
                })
                .collect();
            match pool.len() {
                0 => None,
                n if n > MAX_CANDIDATES => Some(unresolved(UnresolvedReason::TooManyCandidates)),
                _ => Some(self.candidates(&pool, CandidateReason::AnyReceiver)),
            }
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
                let ids = file.by_path.get(&scope[..depth])?;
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
            out.push(Binding {
                file: file.facts.path.clone(),
                site: r.site.clone(),
                from: r.enclosing.clone(),
                relation,
                name: r.name.clone(),
                resolution,
                entry_guard: false,
            });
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
            related.iter().any(|n| !file.names.contains(n))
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
