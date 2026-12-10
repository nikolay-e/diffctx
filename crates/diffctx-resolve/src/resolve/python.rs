//! Python: every reference and import of the facts layer bound to the
//! definitions it lands on.
//!
//! The facts state names, never meanings: `a.b.f()` is the name `f` with the
//! chain `[a, b]` written before it, and `a` may be a module, a class, a local
//! or a parameter. The resolver walks that chain through the file's own scopes,
//! its imports (import roots of the project, the directories the file puts on
//! `sys.path`, relative imports, what an `__init__` re-exports), the classes
//! and their bases, and the types the code states: an annotation, an instance
//! it builds (`x = Cls()`), a function annotated `-> Cls`.
//!
//! The facts carry no initializer of an assignment, so the one place that reads
//! the file's text is the check that `name = [await] callee(...)` is the whole
//! statement: a binding adjacent to a call, with nothing but `=` between them.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use super::index::{ImportRec, Index, Path, Spec, join, scope_path};
use super::modules::ModuleRes;
use super::solved::{Gathered, before_deadline, computers_of, gather, reader_of};
use super::twins;
use super::{
    Binding, CandidateReason, Definition, Evidence, EvidenceKind, Relation, Resolution, Solved,
    UnresolvedReason, plain_relation,
};
use diffctx_facts::facts::lang::python::is_dotted_name;
use diffctx_facts::facts::{
    DefKey, DefKind, Fact, FactsCache, Import, ImportKind, Language, Name, Receiver, Ref, Scope,
    UseKind,
};
use diffctx_snapshot::snapshot::{
    AnalysisContext, Bytes, Loss, NotAnalysedReason, RepoPath, Result, SideTag, SnapshotReader,
    WorkspaceModel,
};

mod assigned;
mod builtin_base;
mod metaclass;

/// Annotations that name no class a member could be looked up on: whatever
/// holds them may be any object, so a member of one is a gap, never external.
const OPEN_TYPES: &[&str] = &[
    "Any",
    "typing.Any",
    "t.Any",
    "typing_extensions.Any",
    "object",
    "ModuleType",
    "types.ModuleType",
];

/// A call through an untyped receiver is a candidate for at most this many
/// methods; past it the list says nothing a reader could use.
const MAX_CANDIDATES: usize = 24;
/// How far a chain of inferred types may feed one another.
const MAX_DEPTH: usize = 6;
/// How many re-exporting modules a name may pass through.
const MAX_HOPS: usize = 8;

/// The bindings of one snapshot's Python files.
pub struct PythonResolver {
    solved: Solved,
}

impl PythonResolver {
    /// Resolves every Python file of `side`, found by extension or shebang.
    pub fn open(ctx: &AnalysisContext, side: SideTag, cache: &FactsCache) -> Result<Self> {
        let reader = reader_of(ctx, side);
        let Gathered {
            listing,
            mut losses,
            files,
            read,
        } = gather(
            ctx,
            side,
            cache,
            |entry, _| {
                let language = Language::from_path(&entry.path);
                language == Some(Language::Python)
                    || (language.is_none() && Language::needs_shebang(&entry.path))
            },
            |file| file.language() == Language::Python,
        )?;
        let computers = computers_of(&files);
        let mut index = Index::build(files, &ctx.workspace);
        for (path, reason) in &listing.not_analysed {
            if *reason == NotAnalysedReason::Symlink {
                let target = match reader.resolve_link(path)? {
                    Some(file) => Some(file),
                    None => reader.link_dir(path)?,
                };
                if let Some(target) = target {
                    index.follow(path.as_str(), target.as_str());
                }
            }
        }
        let engine = Engine::new(index, &ctx.workspace, reader, side);
        let (definitions, bindings) = engine.run(ctx);
        losses.extend(engine.losses.take());
        Ok(Self {
            solved: Solved::new(definitions, bindings, losses, read)
                .with_computers(computers)
                .with_metaclass_called(engine.metaclass_called()),
        })
    }

    /// The modules of the snapshot a dotted name, whole or by its tail, names:
    /// `pkg.tools` and `tools` are `pkg/tools.py`, `pkg` is `pkg/__init__.py`.
    pub fn modules_named(&self, dotted: &str) -> Vec<RepoPath> {
        let name: Vec<&str> = dotted.split('.').collect();
        self.read_paths()
            .iter()
            .filter(|path| {
                let (dir, file) = path
                    .as_str()
                    .rsplit_once('/')
                    .unwrap_or(("", path.as_str()));
                let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
                let mut module: Vec<&str> = dir.split('/').filter(|d| !d.is_empty()).collect();
                if stem != "__init__" {
                    module.push(stem);
                }
                module.ends_with(name.as_slice())
            })
            .cloned()
            .collect()
    }
}

solved_by!(PythonResolver);

#[derive(Clone, PartialEq, Eq, Debug)]
enum Entity {
    Module(usize),
    /// A directory of the repository without an `__init__.py`, by dotted name.
    Package(String),
    Class(usize),
    /// A value of the class: `self`, an annotated name, a built object.
    Instance(usize),
    /// `super()` inside the class: its bases, not itself.
    Super(usize),
    /// A function, method, variable or other definition.
    Def(usize),
    /// A module found only under a requirement that names no source, or only
    /// elsewhere than the roots searched: any of these files.
    DoubtfulModule(Vec<usize>),
    /// A definition reached through a `DoubtfulModule`: a possibility.
    Maybe(Vec<usize>),
    /// Annotated with an `OPEN_TYPES` row: any class.
    Dynamic,
    External,
    Builtin,
    Outside,
    Unknown,
}

type Hit = twins::Hit<Entity>;

enum Lookup {
    Found {
        entity: Entity,
        through: Vec<usize>,
        inherited: bool,
    },
    Absent(UnresolvedReason),
    /// The receiver says nothing about what it is.
    Untyped,
    Any,
    /// Not found on the classes the lookup read, but held by the repository's
    /// classes named like a base nothing in its file binds: it may be one of them.
    Maybe(Vec<usize>),
}

/// What a lookup up a class and its bases met.
#[derive(Default)]
struct Members {
    /// The members of the first class, in breadth-first order, that has any.
    found: Vec<usize>,
    /// Whether a base the repository does not hold, or that nothing binds,
    /// stood in the way.
    opaque: bool,
    /// Whether a builtin base owns the name: the walk stopped there.
    owned: bool,
    /// The last names of the bases on the way that nothing in their file binds.
    unbound: Vec<Name>,
}

type Outcome = twins::EntityOutcome<Entity>;

type Seen = HashSet<(usize, Name)>;

/// What stands between a statement's keyword and the call it hands over.
#[derive(Clone, Copy)]
enum Lead {
    /// `= ` after a name that was just bound.
    Assign,
    /// After `return`.
    Return,
}

struct Engine<'a> {
    ix: Index,
    workspace: &'a WorkspaceModel,
    reader: &'a SnapshotReader,
    side: SideTag,
    texts: RefCell<HashMap<usize, Option<Bytes>>>,
    modules: RefCell<HashMap<(usize, u32, String), ModuleRes>>,
    instances: RefCell<HashMap<usize, Entity>>,
    returns: RefCell<HashMap<usize, Entity>>,
    /// The type a local is read under while its next assignment is.
    assumed: RefCell<HashMap<(usize, Path, Name), Entity>>,
    bases: RefCell<HashMap<usize, Rc<Vec<Entity>>>>,
    imported: RefCell<HashMap<usize, Rc<HashSet<usize>>>>,
    /// The classes of the repository that have a class among their ancestors,
    /// by that ancestor.
    subclasses: OnceCell<HashMap<usize, Vec<usize>>>,
    losses: RefCell<Vec<Loss>>,
}

impl<'a> Engine<'a> {
    fn new(
        ix: Index,
        workspace: &'a WorkspaceModel,
        reader: &'a SnapshotReader,
        side: SideTag,
    ) -> Self {
        Self {
            ix,
            workspace,
            reader,
            side,
            texts: RefCell::default(),
            modules: RefCell::default(),
            instances: RefCell::default(),
            returns: RefCell::default(),
            assumed: RefCell::default(),
            bases: RefCell::default(),
            imported: RefCell::default(),
            subclasses: OnceCell::new(),
            losses: RefCell::default(),
        }
    }

    fn run(&self, ctx: &AnalysisContext) -> (Vec<Definition>, Vec<Binding>) {
        let mut bindings = Vec::new();
        for (f, file) in self.ix.files.iter().enumerate() {
            for fact in before_deadline(ctx, &self.losses, &file.facts.blob.facts) {
                match fact {
                    Fact::Reference(r) => self.reference(f, r, &mut bindings),
                    Fact::Import(import) => self.import(f, import, &mut bindings),
                    _ => {}
                }
            }
        }
        self.overrides(&mut bindings);
        let definitions = self
            .ix
            .defs
            .iter()
            .map(|rec| Definition {
                file: self.ix.files[rec.file].facts.path.clone(),
                key: rec.key.clone(),
                kind: rec.def.kind,
                span: rec.def.span.clone(),
                name_span: rec.def.name_span.clone(),
            })
            .collect();
        (definitions, bindings)
    }

    fn path_of(&self, f: usize) -> &RepoPath {
        &self.ix.files[f].facts.path
    }

    fn paths(&self, files: &[usize]) -> Vec<RepoPath> {
        files.iter().map(|f| self.path_of(*f).clone()).collect()
    }

    reachable_by_project!();

    fn module(&self, f: usize, relative: u32, dotted: &str) -> ModuleRes {
        let key = (f, relative, dotted.to_string());
        if let Some(known) = self.modules.borrow().get(&key) {
            return known.clone();
        }
        let found = self.ix.resolve_module(self.workspace, f, relative, dotted);
        self.modules.borrow_mut().insert(key, found.clone());
        found
    }

    file_text!();

    // ---- references

    fn reference(&self, f: usize, r: &Ref, out: &mut Vec<Binding>) {
        let file = &self.ix.files[f];
        let outcome = self.outcome(f, r, 0);
        let built = match &outcome {
            Outcome::Found {
                entity: Entity::Class(class),
                ..
            } => Some(*class),
            _ => None,
        };
        // A variable that holds a definition (`quote = compute`) runs it when called.
        let held = match &outcome {
            Outcome::Found {
                entity: Entity::Def(id),
                evidence,
            } if r.use_kind == UseKind::Call
                && matches!(
                    self.ix.defs[*id].def.kind,
                    DefKind::Variable | DefKind::Constant
                ) =>
            {
                match self.var_instance(*id) {
                    entity @ (Entity::Def(_) | Entity::Class(_)) => Some(Outcome::Found {
                        entity,
                        evidence: Evidence::through(
                            EvidenceKind::Aliased,
                            evidence.through.clone(),
                        ),
                    }),
                    _ => None,
                }
            }
            _ => None,
        };
        let (relation, resolution) = self.finish(f, r.use_kind, outcome);
        let guarded = file
            .guards
            .iter()
            .any(|g| g.start <= r.site.bytes.start && r.site.bytes.end <= g.end);
        let binding = |name: &Name, relation: Relation, resolution: Resolution| Binding {
            file: file.facts.path.clone(),
            site: r.site.clone(),
            from: r.enclosing.clone(),
            relation,
            name: name.clone(),
            resolution,
            entry_guard: guarded,
        };
        // The variable is read to get at what it holds: beside the held binding it
        // is no second call, which the answer would read as a conflict.
        let shown = if held.is_some() {
            Relation::Reads
        } else {
            relation
        };
        out.push(binding(&r.name, shown, resolution));
        if let Some(held) = held {
            let (relation, resolution) = self.finish(f, r.use_kind, held);
            out.push(binding(&r.name, relation, resolution));
        }
        // A class built or handed on that has no `__init__` of its own runs the
        // one of the base that has it, or of a class a base nothing binds may be.
        if matches!(relation, Relation::Instantiates | Relation::PassesAsValue)
            && let Some(class) = built
        {
            let (owners, possible) = self.constructor_owners(class);
            let mut targets: Vec<DefKey> = owners
                .into_iter()
                .filter(|owner| self.reachable(f, *owner))
                .map(|owner| self.ix.defs[owner].key.clone())
                .collect();
            let inherited = if possible {
                (!targets.is_empty()).then_some(Resolution::Candidate {
                    targets,
                    reason: CandidateReason::ImportUnresolved,
                })
            } else {
                targets.pop().map(|target| Resolution::Resolved {
                    target,
                    evidence: Evidence::new(EvidenceKind::Inherited),
                })
            };
            if let Some(resolution) = inherited {
                out.push(binding(&r.name, relation, resolution));
            }
        }
        // `cls(..)` of a classmethod and `self.__class__(..)` build the class
        // or any subclass of it.
        if let Some(class) = self.runtime_class(f, r) {
            let subclasses: Vec<DefKey> = self
                .subclasses_of(class)
                .into_iter()
                .filter(|sub| self.reachable(f, *sub))
                .map(|sub| self.ix.defs[sub].key.clone())
                .collect();
            if !subclasses.is_empty() {
                out.push(binding(
                    &r.name,
                    Relation::Instantiates,
                    Resolution::Candidate {
                        targets: subclasses,
                        reason: CandidateReason::Dispatch,
                    },
                ));
            }
        }
        // A read or a call through `self` inside a class body is found on the
        // class or its bases, and may as well run in any subclass that replaces
        // the member: the subclass definition has a possible reader.
        let overriding = self.overriding(f, r);
        if !overriding.is_empty() {
            out.push(binding(
                &r.name,
                relation,
                Resolution::Candidate {
                    targets: overriding
                        .iter()
                        .map(|id| self.ix.defs[*id].key.clone())
                        .collect(),
                    reason: CandidateReason::Dispatch,
                },
            ));
        }
        // The facts keep the head of a chain out of the references: `limits.max`
        // is the name `max` with `limits` written before it, and reading `limits`
        // is part of it. The head's own binding is made here, at the chain's line.
        // Each is read where it is written, not where the chain ends.
        let sites = twins::qualifier_sites(self.text(f).as_deref(), r);
        let at = |index: usize, binding: Binding| Binding {
            site: sites[index].clone(),
            ..binding
        };
        if let Some((head, resolution)) = self.head_read(f, r) {
            out.push(at(0, binding(&head, Relation::Reads, resolution)));
        }
        // A method of the metaclass runs on the class and may build it.
        if let Some(class) = self.metaclass_call(f, r).filter(|c| self.reachable(f, *c)) {
            out.push(at(
                0,
                binding(
                    &r.qualifier[0],
                    Relation::Instantiates,
                    Resolution::Candidate {
                        targets: vec![self.ix.defs[class].key.clone()],
                        reason: CandidateReason::Dispatch,
                    },
                ),
            ));
        }
        // The same for the members in the middle of the chain: `self.decoder`
        // in `self.decoder.decode()` is read.
        for (index, member, resolution) in self.chain_reads(f, r) {
            out.push(at(index, binding(&member, Relation::Reads, resolution)));
        }
    }

    /// The members of subclasses that replace the member a method of a class
    /// reads or calls through its own instance (`self.x`, `cls.x`): one per
    /// subclass of the class, in any depth, that defines `x` itself. A write
    /// makes an attribute of the instance and reaches none.
    fn overriding(&self, f: usize, r: &Ref) -> Vec<usize> {
        if r.use_kind == UseKind::Write || r.qualifier.len() != 1 {
            return Vec::new();
        }
        let scope = scope_path(&r.enclosing);
        let Some((receiver, class)) = self.receiver_name(f, &scope) else {
            return Vec::new();
        };
        if r.qualifier[0] != receiver {
            return Vec::new();
        }
        let mut found: Vec<usize> = self
            .subclasses_of(class)
            .into_iter()
            .flat_map(|sub| self.own_members(sub, &r.name))
            .filter(|id| self.reachable(f, *id))
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The classes whose constructor runs when `class` is built without one of
    /// its own: the first base, in the order a member is looked up, that has an
    /// `__init__`; where the lookup found none past a base nothing binds, each
    /// class so named that has one, and then only possibly.
    fn constructor_owners(&self, class: usize) -> (Vec<usize>, bool) {
        let init = Name::new("__init__");
        let members = self.class_members(class, &init, false);
        let possible = members.found.is_empty();
        let found = if possible {
            self.possible_members(class, &members.unbound, &init)
        } else {
            self.ix.primary(&members.found).into_iter().collect()
        };
        let owners = found
            .iter()
            .filter_map(|id| {
                let init = &self.ix.defs[*id];
                self.ix.owner(init.file, &init.path[..init.path.len() - 1])
            })
            .filter(|holder| *holder != class)
            .collect();
        (owners, possible)
    }

    /// The class a call of `cls` in a classmethod, or of `self.__class__`, builds
    /// at run time: the enclosing class or a subclass of it.
    fn runtime_class(&self, f: usize, r: &Ref) -> Option<usize> {
        if r.use_kind != UseKind::Call {
            return None;
        }
        let scope = scope_path(&r.enclosing);
        let (receiver, class, classmethod) = self.receiver(f, &scope)?;
        let by_cls = classmethod
            && r.qualifier.is_empty()
            && matches!(r.receiver, Receiver::None)
            && r.name == receiver;
        let by_self = !classmethod
            && r.name.as_str() == "__class__"
            && r.qualifier.len() == 1
            && r.qualifier[0] == receiver;
        (by_cls || by_self).then_some(class)
    }

    /// Every class of the repository that has `class` among its ancestors.
    fn subclasses_of(&self, class: usize) -> Vec<usize> {
        let all = self.subclasses.get_or_init(|| {
            let mut map: HashMap<usize, Vec<usize>> = HashMap::new();
            for (id, rec) in self.ix.defs.iter().enumerate() {
                if rec.def.kind != DefKind::Class {
                    continue;
                }
                let mut queue: VecDeque<usize> = VecDeque::new();
                let mut seen: HashSet<usize> = HashSet::new();
                let first = self.bases(id);
                queue.extend(first.iter().filter_map(|b| match b {
                    Entity::Class(c) => Some(*c),
                    _ => None,
                }));
                while let Some(ancestor) = queue.pop_front() {
                    if !seen.insert(ancestor) {
                        continue;
                    }
                    map.entry(ancestor).or_default().push(id);
                    let next = self.bases(ancestor);
                    queue.extend(next.iter().filter_map(|b| match b {
                        Entity::Class(c) => Some(*c),
                        _ => None,
                    }));
                }
            }
            map
        });
        match all.get(&class) {
            Some(subs) => subs.clone(),
            None => Vec::new(),
        }
    }

    /// The fields, properties and variables a chain passes through between its
    /// head and its last name, as far as the receiver's type is known. Where
    /// nothing types the receiver, each member from there on is an untyped read
    /// like the chain's last name: `error.request.url` reads some object's
    /// `request`, which may be the property a change removed. A member the
    /// receiver's class lacks is bound to nothing, as the last name is: the line
    /// a removal strands.
    fn chain_reads(&self, f: usize, r: &Ref) -> Vec<(usize, Name, Resolution)> {
        let mut reads = Vec::new();
        if r.qualifier.len() < 2 {
            return reads;
        }
        let scope = scope_path(&r.enclosing);
        let (mut entity, kind) = self.head_entity(f, &scope, &r.qualifier[0], 0);
        let mut members = r.qualifier.iter().enumerate().skip(1);
        while let Some((index, member)) = members.next() {
            let (next, through, inherited) = match self.member(f, &entity, member) {
                Lookup::Found {
                    entity,
                    through,
                    inherited,
                } => (entity, through, inherited),
                Lookup::Untyped | Lookup::Any | Lookup::Maybe(_) => {
                    reads.extend(std::iter::once((index, member)).chain(members).map(
                        |(index, name)| {
                            (
                                index,
                                name.clone(),
                                Resolution::Unresolved {
                                    reason: UnresolvedReason::UntypedRead,
                                },
                            )
                        },
                    ));
                    break;
                }
                Lookup::Absent(reason) => {
                    if reason.is_ours() {
                        reads.push((index, member.clone(), Resolution::Unresolved { reason }));
                    }
                    break;
                }
            };
            if let Entity::Def(id) = next {
                let held = matches!(
                    self.ix.defs[id].def.kind,
                    DefKind::Field | DefKind::Variable | DefKind::Constant | DefKind::Property
                );
                if held && self.reachable(f, id) {
                    let how = if inherited {
                        EvidenceKind::Inherited
                    } else {
                        kind
                    };
                    reads.push((
                        index,
                        member.clone(),
                        Resolution::Resolved {
                            target: self.ix.defs[id].key.clone(),
                            evidence: Evidence::through(how, self.paths(&through)),
                        },
                    ));
                }
            }
            entity = next;
        }
        reads
    }

    /// The variable, constant, field or class a chain starts from, when it is one
    /// the repository defines and not the receiver, a local or a module.
    fn head_read(&self, f: usize, r: &Ref) -> Option<(Name, Resolution)> {
        let head = r.qualifier.first()?;
        if matches!(r.receiver, Receiver::SelfType | Receiver::Typed(_)) {
            return None;
        }
        let scope = scope_path(&r.enclosing);
        if self.is_local(f, &scope, head)
            || self
                .receiver_name(f, &scope)
                .is_some_and(|(name, _)| name == *head)
        {
            return None;
        }
        let hit = self.lookup_name(f, &scope, head)?;
        let (Entity::Class(id) | Entity::Def(id)) = hit.entity else {
            return None;
        };
        let kind = self.ix.defs[id].def.kind;
        let reads = matches!(
            kind,
            DefKind::Class
                | DefKind::Variable
                | DefKind::Constant
                | DefKind::Field
                | DefKind::Function
        );
        if !reads || !self.reachable(f, id) {
            return None;
        }
        Some((
            head.clone(),
            Resolution::Resolved {
                target: self.ix.defs[id].key.clone(),
                evidence: Evidence::through(hit.kind, self.paths(&hit.through)),
            },
        ))
    }

    fn outcome(&self, f: usize, r: &Ref, depth: usize) -> Outcome {
        if let Some(class) = self.runtime_class(f, r) {
            return Outcome::Found {
                entity: Entity::Class(class),
                evidence: Evidence::new(EvidenceKind::SelfReceiver),
            };
        }
        let scope = scope_path(&r.enclosing);
        if r.qualifier.is_empty() && matches!(r.receiver, Receiver::None) {
            if self.is_local(f, &scope, &r.name) {
                return Outcome::Unresolved(UnresolvedReason::Local);
            }
            return match self.lookup_name(f, &scope, &r.name) {
                Some(hit) => Outcome::Found {
                    entity: hit.entity,
                    evidence: Evidence::through(hit.kind, self.paths(&hit.through)),
                },
                None if is_builtin(r.name.as_str()) => {
                    Outcome::Unresolved(UnresolvedReason::Builtin)
                }
                None => Outcome::Unresolved(UnresolvedReason::NoBinding),
            };
        }
        if r.qualifier.is_empty() && matches!(r.receiver, Receiver::Unknown) {
            return Outcome::Unresolved(UnresolvedReason::Opaque);
        }
        let (base, kind) = self.base_entity(f, &scope, r, depth);
        let via_module = matches!(base, Entity::Module(_) | Entity::Package(_));
        match self.member(f, &base, &r.name) {
            Lookup::Found {
                entity,
                through,
                inherited,
            } => {
                let kind = if inherited {
                    EvidenceKind::Inherited
                } else if via_module {
                    EvidenceKind::ModuleAttribute
                } else {
                    kind
                };
                Outcome::Found {
                    entity,
                    evidence: Evidence::through(kind, self.paths(&through)),
                }
            }
            Lookup::Absent(reason) => Outcome::Unresolved(reason),
            Lookup::Untyped => self.untyped(f, r, false),
            Lookup::Any => self.untyped(f, r, true),
            Lookup::Maybe(ids) => Outcome::Candidates {
                ids,
                reason: CandidateReason::ImportUnresolved,
            },
        }
    }

    /// A member of a receiver the code does not type. A call may be any method
    /// of that name a file of the caller's reach holds; a read, a write or a pass
    /// may be any object's attribute, so it names nothing.
    fn untyped(&self, f: usize, r: &Ref, any: bool) -> Outcome {
        if r.use_kind != UseKind::Call {
            return Outcome::Unresolved(UnresolvedReason::UntypedRead);
        }
        let Some(pool) = self.ix.members.get(&r.name) else {
            return Outcome::Unresolved(UnresolvedReason::NoCandidates);
        };
        let linked = self.imported_files(f);
        let ids: Vec<usize> = pool
            .iter()
            .copied()
            .filter(|id| {
                let g = self.ix.defs[*id].file;
                (any || g == f || self.same_package(f, g) || linked.contains(&g))
                    && self.reachable(f, *id)
            })
            .collect();
        if ids.is_empty() {
            Outcome::Unresolved(UnresolvedReason::NoCandidates)
        } else if ids.len() > MAX_CANDIDATES {
            Outcome::Unresolved(UnresolvedReason::TooManyCandidates)
        } else {
            Outcome::Candidates {
                ids,
                reason: if any {
                    CandidateReason::AnyReceiver
                } else {
                    CandidateReason::UntypedReceiver
                },
            }
        }
    }

    fn same_package(&self, a: usize, b: usize) -> bool {
        let dir = &self.ix.files[a].dir;
        *dir == self.ix.files[b].dir && self.ix.has_init(dir)
    }

    fn finish(&self, f: usize, use_kind: UseKind, outcome: Outcome) -> (Relation, Resolution) {
        let plain = plain_relation(use_kind);
        match outcome {
            Outcome::Found { entity, evidence } => match entity {
                Entity::Class(id) | Entity::Def(id) => {
                    if !self.reachable(f, id) {
                        return unresolved(plain, UnresolvedReason::OutsideProject);
                    }
                    let relation = relation_for(use_kind, self.ix.defs[id].def.kind);
                    (
                        relation,
                        Resolution::Resolved {
                            target: self.ix.defs[id].key.clone(),
                            evidence,
                        },
                    )
                }
                Entity::Module(g) => (
                    plain,
                    Resolution::Module {
                        file: self.path_of(g).clone(),
                        evidence,
                    },
                ),
                Entity::DoubtfulModule(gs) => (
                    plain,
                    Resolution::Module {
                        file: self.path_of(gs[0]).clone(),
                        evidence: Evidence::through(
                            EvidenceKind::AmbiguousModule,
                            evidence.through,
                        ),
                    },
                ),
                Entity::Maybe(ids) => (
                    relation_for(use_kind, self.ix.defs[ids[0]].def.kind),
                    Resolution::Candidate {
                        targets: self.keys_of(&ids),
                        reason: CandidateReason::AmbiguousModule,
                    },
                ),
                Entity::External => unresolved(plain, UnresolvedReason::External),
                Entity::Builtin => unresolved(plain, UnresolvedReason::Builtin),
                Entity::Outside => unresolved(plain, UnresolvedReason::OutsideProject),
                Entity::Unknown => unresolved(plain, UnresolvedReason::NoBinding),
                _ => unresolved(plain, UnresolvedReason::Opaque),
            },
            Outcome::Candidates { ids, reason } => {
                let keys: Vec<DefKey> = ids
                    .iter()
                    .filter(|id| self.reachable(f, **id))
                    .map(|id| self.ix.defs[*id].key.clone())
                    .collect();
                if keys.is_empty() {
                    unresolved(plain, UnresolvedReason::NoCandidates)
                } else {
                    (
                        plain,
                        Resolution::Candidate {
                            targets: keys,
                            reason,
                        },
                    )
                }
            }
            Outcome::Unresolved(reason) => unresolved(plain, reason),
        }
    }

    // ---- names

    /// Whether `name` is bound as a parameter or a variable of a function around
    /// the scope, or of the module's own top-level code.
    fn is_local(&self, f: usize, scope: &[Name], name: &Name) -> bool {
        let file = &self.ix.files[f];
        for depth in (0..=scope.len()).rev() {
            let prefix = &scope[..depth];
            if depth > 0 && !self.is_function(f, prefix) {
                continue;
            }
            if file
                .locals
                .get(prefix)
                .is_some_and(|set| set.contains(name))
            {
                return true;
            }
        }
        false
    }

    fn is_function(&self, f: usize, path: &[Name]) -> bool {
        self.ix.owner(f, path).is_some_and(|id| {
            matches!(
                self.ix.defs[id].def.kind,
                DefKind::Function | DefKind::Method | DefKind::Constructor | DefKind::Property
            )
        })
    }

    fn entity_of_def(&self, id: usize) -> Entity {
        if self.ix.defs[id].def.kind == DefKind::Class {
            Entity::Class(id)
        } else {
            Entity::Def(id)
        }
    }

    /// What a bare name means in a scope: the definitions of the scopes around it
    /// (a class's names are seen by its body, not by its methods), then the
    /// imports of those scopes, then the module's star imports.
    fn lookup_name(&self, f: usize, scope: &[Name], name: &Name) -> Option<Hit> {
        let file = &self.ix.files[f];
        for depth in (0..=scope.len()).rev() {
            let prefix = &scope[..depth];
            if depth > 0 && depth < scope.len() && !self.is_function(f, prefix) {
                continue;
            }
            if let Some(ids) = file.children.get(prefix) {
                let named: Vec<usize> = ids
                    .iter()
                    .copied()
                    .filter(|id| self.ix.defs[*id].def.local.name == *name)
                    .collect();
                if let Some(id) = self.ix.primary(&named) {
                    return Some(Hit {
                        entity: self.entity_of_def(id),
                        kind: EvidenceKind::SameScope,
                        through: Vec::new(),
                    });
                }
            }
            if let Some(hit) = self.lookup_import(f, prefix, name) {
                return Some(hit);
            }
        }
        self.lookup_star(f, name)
    }

    /// Imports of one name in one scope (`try`/`except` twins) are alternatives,
    /// not rebindings: every one that names a definition is a possible target.
    fn lookup_import(&self, f: usize, scope: &[Name], name: &Name) -> Option<Hit> {
        let mut through = Vec::new();
        let mut entities: Vec<Entity> = self.ix.files[f]
            .imports
            .iter()
            .filter(|r| r.scope.as_slice() == scope && r.local.as_ref() == Some(name))
            .map(|rec| self.import_entity(f, rec, 0, &mut through, &mut Seen::new()))
            .collect();
        if entities.windows(2).all(|w| w[0] == w[1]) {
            return Some(Hit {
                entity: entities.pop()?,
                kind: EvidenceKind::ImportedName,
                through,
            });
        }
        let doubted: Vec<Entity> = entities.iter().cloned().map(Self::doubt).collect();
        let mut ids: Vec<usize> = doubted
            .iter()
            .filter_map(|e| match e {
                Entity::Maybe(ids) => Some(ids.iter().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let entity = if !ids.is_empty() {
            Entity::Maybe(ids)
        } else if let Some(module) = doubted
            .iter()
            .find(|e| matches!(e, Entity::DoubtfulModule(_)))
        {
            module.clone()
        } else {
            entities.pop()?
        };
        Some(Hit {
            entity,
            kind: EvidenceKind::ImportedName,
            through,
        })
    }

    fn lookup_star(&self, f: usize, name: &Name) -> Option<Hit> {
        if name.as_str().starts_with('_') {
            return None;
        }
        for rec in &self.ix.files[f].imports {
            let Spec::Star { relative, module } = &rec.spec else {
                continue;
            };
            if !rec.scope.is_empty() {
                continue;
            }
            if let ModuleRes::File(g) = self.module(f, *relative, module) {
                let mut through = Vec::new();
                let mut seen = Seen::new();
                if let Some(entity) = self.member_of_module(g, name, 0, &mut through, &mut seen) {
                    return Some(Hit {
                        entity,
                        kind: EvidenceKind::StarImport,
                        through,
                    });
                }
            }
        }
        None
    }

    fn module_entity(&self, f: usize, relative: u32, dotted: &str) -> Entity {
        match self.module(f, relative, dotted) {
            ModuleRes::File(g) => Entity::Module(g),
            ModuleRes::Package(p) => Entity::Package(p),
            ModuleRes::External => Entity::External,
            ModuleRes::Outside => Entity::Outside,
            ModuleRes::Ambiguous(gs) => Entity::DoubtfulModule(gs),
            ModuleRes::Missing => Entity::Unknown,
        }
    }

    fn keys_of(&self, ids: &[usize]) -> Vec<DefKey> {
        ids.iter().map(|id| self.ix.defs[*id].key.clone()).collect()
    }

    /// The same entity as reached through a module that may not be the one meant.
    fn doubt(entity: Entity) -> Entity {
        match entity {
            Entity::Class(id) | Entity::Def(id) => Entity::Maybe(vec![id]),
            Entity::Module(g) => Entity::DoubtfulModule(vec![g]),
            other => other,
        }
    }

    /// What the modules `gs` offer under `name`, each a possibility: the
    /// definitions of all of them together.
    fn doubtful_member(
        &self,
        gs: &[usize],
        name: &Name,
        depth: usize,
        through: &mut Vec<usize>,
        seen: &mut Seen,
    ) -> Option<Entity> {
        let found: Vec<Entity> = gs
            .iter()
            .filter_map(|g| self.member_of_module(*g, name, depth, through, seen))
            .map(Self::doubt)
            .collect();
        let mut ids: Vec<usize> = found
            .iter()
            .filter_map(|entity| match entity {
                Entity::Maybe(ids) => Some(ids.iter().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            found.into_iter().next()
        } else {
            Some(Entity::Maybe(ids))
        }
    }

    fn import_entity(
        &self,
        f: usize,
        rec: &ImportRec,
        depth: usize,
        through: &mut Vec<usize>,
        seen: &mut Seen,
    ) -> Entity {
        match &rec.spec {
            Spec::Module { relative, dotted } => self.module_entity(f, *relative, dotted),
            Spec::Member {
                relative,
                module,
                name,
            } => match self.module(f, *relative, module) {
                ModuleRes::File(g) => self
                    .member_of_module(g, name, depth + 1, through, seen)
                    .unwrap_or(Entity::Unknown),
                ModuleRes::Package(p) => match self.module(f, 0, &format!("{p}.{name}")) {
                    ModuleRes::File(g) => Entity::Module(g),
                    ModuleRes::Package(q) => Entity::Package(q),
                    _ => Entity::Unknown,
                },
                ModuleRes::Ambiguous(gs) => self
                    .doubtful_member(&gs, name, depth + 1, through, seen)
                    .unwrap_or(Entity::Unknown),
                ModuleRes::External => Entity::External,
                ModuleRes::Outside => Entity::Outside,
                ModuleRes::Missing => Entity::Unknown,
            },
            Spec::Star { .. } => Entity::Unknown,
        }
    }

    /// What module `g` offers under `name`: its own definition, a name it takes
    /// from another module (re-exported), a star import's, or a submodule of the
    /// package. `through` collects the modules the name passed through.
    fn member_of_module(
        &self,
        g: usize,
        name: &Name,
        depth: usize,
        through: &mut Vec<usize>,
        seen: &mut Seen,
    ) -> Option<Entity> {
        if depth > MAX_HOPS || !seen.insert((g, name.clone())) {
            return None;
        }
        let file = &self.ix.files[g];
        let top: Path = Vec::new();
        let mut fallback = None;
        if let Some(ids) = file.children.get(&top) {
            let named: Vec<usize> = ids
                .iter()
                .copied()
                .filter(|id| self.ix.defs[*id].def.local.name == *name)
                .collect();
            if let Some(id) = self.ix.primary(&named) {
                if !self.ix.is_fallback(id) {
                    return Some(self.entity_of_def(id));
                }
                fallback = Some(id);
            }
        }
        for rec in file
            .imports
            .iter()
            .rev()
            .filter(|r| r.scope.is_empty() && r.local.as_ref() == Some(name))
        {
            let mut hops = Vec::new();
            let entity = self.import_entity(g, rec, depth + 1, &mut hops, seen);
            let outside = matches!(entity, Entity::External | Entity::Outside | Entity::Builtin);
            if entity != Entity::Unknown && !(fallback.is_some() && outside) {
                through.push(g);
                through.extend(hops);
                return Some(entity);
            }
        }
        if !name.as_str().starts_with('_') {
            for rec in file.imports.iter().filter(|r| r.scope.is_empty()) {
                let Spec::Star { relative, module } = &rec.spec else {
                    continue;
                };
                if let ModuleRes::File(h) = self.module(g, *relative, module) {
                    let mut hops = Vec::new();
                    if let Some(entity) = self.member_of_module(h, name, depth + 1, &mut hops, seen)
                    {
                        through.push(g);
                        through.extend(hops);
                        return Some(entity);
                    }
                }
            }
        }
        if let Some(id) = fallback {
            return Some(self.entity_of_def(id));
        }
        if file.is_init {
            if let Some(h) = self.ix.find_module("", &join(&file.dir, name.as_str())) {
                return Some(Entity::Module(h));
            }
        }
        None
    }

    // ---- receivers and chains

    /// The name a method calls its instance by, and the class it belongs to.
    fn receiver_name(&self, f: usize, scope: &[Name]) -> Option<(Name, usize)> {
        let (name, class, _) = self.receiver(f, scope)?;
        Some((name, class))
    }

    /// `receiver_name` and whether the method is a classmethod.
    fn receiver(&self, f: usize, scope: &[Name]) -> Option<(Name, usize, bool)> {
        for depth in (1..=scope.len()).rev() {
            let Some(owner) = self.ix.owner(f, &scope[..depth]) else {
                continue;
            };
            let rec = &self.ix.defs[owner];
            if matches!(
                rec.def.kind,
                DefKind::Method | DefKind::Constructor | DefKind::Property
            ) {
                let decorated =
                    |wanted: &str| rec.def.decorators.iter().any(|d| d.as_str() == wanted);
                if decorated("staticmethod") {
                    return None;
                }
                let class = self.ix.owner(f, &scope[..depth - 1])?;
                if self.ix.defs[class].def.kind != DefKind::Class {
                    return None;
                }
                let name = self.ix.files[f].first_param.get(&scope[..depth])?.clone();
                return Some((name, class, decorated("classmethod")));
            }
        }
        None
    }

    fn self_entity(&self, f: usize, scope: &[Name]) -> Entity {
        self.receiver_name(f, scope)
            .map_or(Entity::Unknown, |(_, class)| Entity::Instance(class))
    }

    /// What the first name of a chain stands for.
    fn head_entity(
        &self,
        f: usize,
        scope: &[Name],
        head: &Name,
        depth: usize,
    ) -> (Entity, EvidenceKind) {
        if self
            .receiver_name(f, scope)
            .is_some_and(|(name, _)| name == *head)
        {
            return (self.self_entity(f, scope), EvidenceKind::SelfReceiver);
        }
        if self.is_local(f, scope, head) {
            return self.local_entity(f, scope, head, depth);
        }
        match self.lookup_name(f, scope, head) {
            Some(hit) => (hit.entity, hit.kind),
            None if is_builtin(head.as_str()) => (Entity::Builtin, EvidenceKind::SameScope),
            None => (Entity::Unknown, EvidenceKind::SameScope),
        }
    }

    /// The entity before the last name of a reference.
    fn base_entity(
        &self,
        f: usize,
        scope: &[Name],
        r: &Ref,
        depth: usize,
    ) -> (Entity, EvidenceKind) {
        if r.qualifier.is_empty() {
            return match &r.receiver {
                Receiver::CallResult(chain) => self.call_result(f, scope, chain, depth),
                _ => (Entity::Unknown, EvidenceKind::Constructed),
            };
        }
        match &r.receiver {
            Receiver::SelfType => return (self.self_entity(f, scope), EvidenceKind::SelfReceiver),
            Receiver::Typed(t) if r.qualifier.len() == 1 => {
                // An annotation that names no class (an alias, `URLTypes`) says
                // nothing of the object the name holds after `x = Cls(x)`.
                let typed = self.type_entity(f, scope, t.as_str());
                if typed != Entity::Unknown {
                    return (typed, EvidenceKind::TypedReceiver);
                }
            }
            _ => {}
        }
        let (mut entity, kind) = self.head_entity(f, scope, &r.qualifier[0], depth);
        for name in &r.qualifier[1..] {
            entity = self.step(f, &entity, name);
        }
        (entity, kind)
    }

    /// The entity a member is, for the next name of a chain to start from.
    fn step(&self, f: usize, entity: &Entity, name: &Name) -> Entity {
        match self.member(f, entity, name) {
            Lookup::Found { entity, .. } => entity,
            Lookup::Absent(UnresolvedReason::External) => Entity::External,
            Lookup::Absent(UnresolvedReason::Builtin) => Entity::Builtin,
            Lookup::Absent(UnresolvedReason::OutsideProject) => Entity::Outside,
            Lookup::Any => Entity::Dynamic,
            Lookup::Absent(_) | Lookup::Untyped | Lookup::Maybe(_) => Entity::Unknown,
        }
    }

    /// What `path` names, as a chain from the scope: `Model.from_config`,
    /// `self.make`, `helpers.build`.
    fn path_entity(&self, f: usize, scope: &[Name], path: &[Name], depth: usize) -> Entity {
        let Some((head, rest)) = path.split_first() else {
            return Entity::Unknown;
        };
        let (mut entity, _) = self.head_entity(f, scope, head, depth);
        for name in rest {
            entity = self.step(f, &entity, name);
        }
        entity
    }

    var_instance_memo!();

    /// The instance a type written in code stands for.
    fn type_entity(&self, f: usize, scope: &[Name], text: &str) -> Entity {
        let text = text.trim().trim_matches(|c| c == '"' || c == '\'');
        if OPEN_TYPES.contains(&text) {
            return Entity::Dynamic;
        }
        if !is_dotted_name(text) {
            return Entity::Unknown;
        }
        match self.resolve_dotted(f, scope, text) {
            Entity::Class(c) => Entity::Instance(c),
            Entity::External => Entity::External,
            Entity::Builtin => Entity::Builtin,
            _ => Entity::Unknown,
        }
    }

    fn resolve_dotted(&self, f: usize, scope: &[Name], text: &str) -> Entity {
        let mut parts = text.split('.');
        let Some(head) = parts.next() else {
            return Entity::Unknown;
        };
        let head = Name::new(head);
        let mut entity = match self.lookup_name(f, scope, &head) {
            Some(hit) => hit.entity,
            None if is_builtin(head.as_str()) => Entity::Builtin,
            None => Entity::Unknown,
        };
        for part in parts {
            entity = self.step(f, &entity, &Name::new(part));
        }
        entity
    }

    // ---- members

    fn member(&self, f: usize, entity: &Entity, name: &Name) -> Lookup {
        match entity {
            Entity::Module(g) => {
                let mut through = Vec::new();
                let mut seen = Seen::new();
                match self.member_of_module(*g, name, 0, &mut through, &mut seen) {
                    Some(entity) => Lookup::Found {
                        entity,
                        through,
                        inherited: false,
                    },
                    None => Lookup::Absent(UnresolvedReason::NoBinding),
                }
            }
            Entity::Package(p) => match self.module(f, 0, &format!("{p}.{name}")) {
                ModuleRes::File(g) => Lookup::Found {
                    entity: Entity::Module(g),
                    through: Vec::new(),
                    inherited: false,
                },
                ModuleRes::Package(q) => Lookup::Found {
                    entity: Entity::Package(q),
                    through: Vec::new(),
                    inherited: false,
                },
                ModuleRes::Outside => Lookup::Absent(UnresolvedReason::OutsideProject),
                _ => Lookup::Absent(UnresolvedReason::NoBinding),
            },
            Entity::DoubtfulModule(gs) => {
                let mut through = Vec::new();
                let mut seen = Seen::new();
                match self.doubtful_member(gs, name, 0, &mut through, &mut seen) {
                    Some(entity) => Lookup::Found {
                        entity,
                        through,
                        inherited: false,
                    },
                    None => Lookup::Absent(UnresolvedReason::NoBinding),
                }
            }
            Entity::Maybe(_) => Lookup::Untyped,
            // A structural type is implemented by any class that has the member.
            Entity::Instance(c) if self.is_protocol(*c) => Lookup::Any,
            Entity::Class(c) => self.class_object_member(*c, name),
            Entity::Instance(c) => self.class_member(*c, name, false),
            Entity::Super(c) => self.class_member(*c, name, true),
            Entity::Def(id) => match self.ix.defs[*id].def.kind {
                DefKind::Variable | DefKind::Constant | DefKind::Field => {
                    match self.var_instance(*id) {
                        Entity::Unknown => Lookup::Untyped,
                        held => self.member(f, &held, name),
                    }
                }
                DefKind::Property => match self.return_instance(*id) {
                    Entity::Unknown => Lookup::Untyped,
                    held => self.member(f, &held, name),
                },
                _ => Lookup::Untyped,
            },
            Entity::Dynamic => Lookup::Any,
            Entity::External => Lookup::Absent(UnresolvedReason::External),
            Entity::Builtin => Lookup::Absent(UnresolvedReason::Builtin),
            Entity::Outside => Lookup::Absent(UnresolvedReason::OutsideProject),
            Entity::Unknown => Lookup::Untyped,
        }
    }

    /// Whether the class lists `Protocol` among its bases.
    fn is_protocol(&self, class: usize) -> bool {
        (self.ix.defs[class].def.signature.as_deref())
            .map_or(Vec::new(), base_names)
            .iter()
            .any(|base| base.rsplit('.').next() == Some("Protocol"))
    }

    /// A member of the class itself as an object: the class and its bases first,
    /// then the metaclass of any of them (`Model.create()` with `metaclass=Meta`).
    fn class_object_member(&self, class: usize, name: &Name) -> Lookup {
        let own = self.class_member(class, name, false);
        let Lookup::Absent(reason) = own else {
            return own;
        };
        let meta = self.metaclass_members(class, name);
        match self.ix.primary(&meta.found) {
            Some(id) => Lookup::Found {
                entity: self.entity_of_def(id),
                through: Vec::new(),
                inherited: true,
            },
            None if meta.opaque && reason == UnresolvedReason::NoMember => {
                Lookup::Absent(UnresolvedReason::ExternalBase)
            }
            None => Lookup::Absent(reason),
        }
    }

    /// The members called `name` of the first metaclass, over the class and its
    /// bases in breadth-first order, that has any, and whether a metaclass the
    /// repository does not hold stood in the way.
    fn metaclass_members(&self, class: usize, name: &Name) -> Members {
        let mut queue = VecDeque::from([class]);
        let mut seen = HashSet::new();
        let mut members = Members::default();
        while let Some(current) = queue.pop_front() {
            if !seen.insert(current) {
                continue;
            }
            let rec = &self.ix.defs[current];
            let written = (rec.def.signature.as_deref()).and_then(metaclass_name);
            if let Some(text) = written {
                match self.resolve_dotted(rec.file, &rec.def.local.container, &text) {
                    Entity::Class(meta) => {
                        let held = self.class_members(meta, name, false);
                        if !held.found.is_empty() {
                            return held;
                        }
                        members.opaque |= held.opaque;
                    }
                    Entity::Builtin => {}
                    _ => members.opaque = true,
                }
            }
            queue.extend(self.bases(current).iter().filter_map(|base| match base {
                Entity::Class(b) => Some(*b),
                _ => None,
            }));
        }
        members
    }

    /// The class `Class.name(..)` may build when `name` is a method of its
    /// metaclass: the call may run `cls(..)` there.
    fn metaclass_call(&self, f: usize, r: &Ref) -> Option<usize> {
        if r.use_kind != UseKind::Call || r.qualifier.len() != 1 {
            return None;
        }
        let scope = scope_path(&r.enclosing);
        let (Entity::Class(class), _) = self.base_entity(f, &scope, r, 0) else {
            return None;
        };
        let held = self.class_members(class, &r.name, false);
        let meta = self.metaclass_members(class, &r.name);
        (held.found.is_empty() && !meta.found.is_empty()).then_some(class)
    }

    fn class_member(&self, class: usize, name: &Name, bases_only: bool) -> Lookup {
        let members = self.class_members(class, name, bases_only);
        match self.ix.primary(&members.found) {
            Some(id) => {
                let found = &self.ix.defs[id];
                let owner = &self.ix.defs[class];
                let inherited = !bases_only
                    && (found.file != owner.file
                        || found.path[..found.path.len() - 1] != owner.path[..]);
                Lookup::Found {
                    entity: self.entity_of_def(id),
                    through: Vec::new(),
                    inherited,
                }
            }
            None => {
                let maybe = self.possible_members(class, &members.unbound, name);
                if !maybe.is_empty() {
                    Lookup::Maybe(maybe)
                } else if members.opaque {
                    Lookup::Absent(UnresolvedReason::ExternalBase)
                } else if members.owned {
                    Lookup::Absent(UnresolvedReason::Builtin)
                } else {
                    Lookup::Absent(UnresolvedReason::NoMember)
                }
            }
        }
    }

    /// The members called `name` of the classes of the repository, other than
    /// `class`, named like a base nothing in its file binds: what that base is
    /// may be any of them, so what a lookup did not find may be theirs.
    fn possible_members(&self, class: usize, unbound: &[Name], name: &Name) -> Vec<usize> {
        let mut found: Vec<usize> = unbound
            .iter()
            .filter_map(|base| self.ix.classes.get(base))
            .flatten()
            .filter(|named| **named != class)
            .flat_map(|named| self.class_members(*named, name, false).found)
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The last name of the class's base at `at`, as its header writes it.
    fn base_name(&self, class: usize, at: usize) -> Option<Name> {
        let signature = self.ix.defs[class].def.signature.as_deref()?;
        let text = base_names(signature).into_iter().nth(at)?;
        text.rsplit('.').next().map(Name::new)
    }

    fn own_members(&self, class: usize, name: &Name) -> Vec<usize> {
        let rec = &self.ix.defs[class];
        let Some(ids) = self.ix.files[rec.file].children.get(&rec.path) else {
            return Vec::new();
        };
        let named: Vec<usize> = ids
            .iter()
            .copied()
            .filter(|id| self.ix.defs[*id].def.local.name == *name)
            .collect();
        self.ix.primary(&named).into_iter().collect()
    }

    /// The bases of a class as written in its header, each resolved from the
    /// scope the class is defined in; one that is no class of the repository is
    /// `External`, `Builtin` or `Unknown`.
    fn bases(&self, class: usize) -> Rc<Vec<Entity>> {
        if let Some(known) = self.bases.borrow().get(&class) {
            return Rc::clone(known);
        }
        self.bases.borrow_mut().insert(class, Rc::new(Vec::new()));
        let rec = &self.ix.defs[class];
        let entities: Vec<Entity> = (rec.def.signature.as_deref())
            .map_or(Vec::new(), base_names)
            .iter()
            .map(|text| self.resolve_dotted(rec.file, &rec.def.local.container, text))
            .collect();
        let entities = Rc::new(entities);
        self.bases.borrow_mut().insert(class, Rc::clone(&entities));
        entities
    }

    /// The files the file imports names or modules from, and the files those
    /// names passed through.
    fn imported_files(&self, f: usize) -> Rc<HashSet<usize>> {
        if let Some(known) = self.imported.borrow().get(&f) {
            return Rc::clone(known);
        }
        let mut files = HashSet::new();
        for rec in &self.ix.files[f].imports {
            match &rec.spec {
                Spec::Module { relative, dotted } => match self.module(f, *relative, dotted) {
                    ModuleRes::File(g) => {
                        files.insert(g);
                    }
                    ModuleRes::Ambiguous(gs) => files.extend(gs),
                    _ => {}
                },
                Spec::Star { relative, module } => {
                    if let ModuleRes::File(g) = self.module(f, *relative, module) {
                        files.insert(g);
                    }
                }
                Spec::Member {
                    relative,
                    module,
                    name,
                } => {
                    if let ModuleRes::File(g) = self.module(f, *relative, module) {
                        files.insert(g);
                        let mut through = Vec::new();
                        let mut seen = Seen::new();
                        let found = self.member_of_module(g, name, 0, &mut through, &mut seen);
                        files.extend(through);
                        match found {
                            Some(Entity::Class(id) | Entity::Def(id)) => {
                                files.insert(self.ix.defs[id].file);
                            }
                            Some(Entity::Module(h)) => {
                                files.insert(h);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        let files = Rc::new(files);
        self.imported.borrow_mut().insert(f, Rc::clone(&files));
        files
    }

    // ---- imports

    fn import(&self, f: usize, import: &Import, out: &mut Vec<Binding>) {
        let file = &self.ix.files[f];
        let kind = if import.kind == ImportKind::Dynamic {
            EvidenceKind::DynamicImport
        } else {
            EvidenceKind::ImportedName
        };
        let make = |relation: Relation, name: Name, resolution: Resolution| Binding {
            file: file.facts.path.clone(),
            site: import.site.clone(),
            from: import.enclosing.clone(),
            relation,
            name,
            resolution,
            entry_guard: false,
        };
        let found = self.module(f, import.relative, import.module.as_str());
        if import.names.is_empty() {
            let resolution = match &found {
                ModuleRes::File(g) => Resolution::Module {
                    file: self.path_of(*g).clone(),
                    evidence: Evidence::new(kind),
                },
                ModuleRes::Ambiguous(gs) => Resolution::Module {
                    file: self.path_of(gs[0]).clone(),
                    evidence: Evidence::new(EvidenceKind::AmbiguousModule),
                },
                other => module_failure(other),
            };
            out.push(make(
                Relation::Imports,
                Name::new(import.module.as_str()),
                resolution,
            ));
            return;
        }
        let offered = file.is_init && matches!(import.enclosing, Scope::Module);
        for (name, alias) in &import.names {
            let local = alias.as_ref().unwrap_or(name);
            let relation =
                if (offered && !local.as_str().starts_with('_')) || file.exports.contains(local) {
                    Relation::Reexports
                } else {
                    Relation::Imports
                };
            let resolution = match &found {
                ModuleRes::File(g) => {
                    let mut through = Vec::new();
                    let mut seen = Seen::new();
                    match self.member_of_module(*g, name, 0, &mut through, &mut seen) {
                        Some(entity) => self.imported_resolution(
                            f,
                            entity,
                            Evidence::through(kind, self.paths(&through)),
                        ),
                        None => Resolution::Unresolved {
                            reason: UnresolvedReason::NoBinding,
                        },
                    }
                }
                ModuleRes::Ambiguous(gs) => {
                    let mut through = Vec::new();
                    let mut seen = Seen::new();
                    match self.doubtful_member(gs, name, 0, &mut through, &mut seen) {
                        Some(entity) => self.imported_resolution(
                            f,
                            entity,
                            Evidence::through(kind, self.paths(&through)),
                        ),
                        None => Resolution::Unresolved {
                            reason: UnresolvedReason::NoBinding,
                        },
                    }
                }
                ModuleRes::Package(p) => match self.module(f, 0, &format!("{p}.{name}")) {
                    ModuleRes::File(g) => Resolution::Module {
                        file: self.path_of(g).clone(),
                        evidence: Evidence::new(kind),
                    },
                    _ => Resolution::Unresolved {
                        reason: UnresolvedReason::Opaque,
                    },
                },
                other => module_failure(other),
            };
            out.push(make(relation, name.clone(), resolution));
        }
    }

    fn imported_resolution(&self, f: usize, entity: Entity, evidence: Evidence) -> Resolution {
        match entity {
            Entity::Class(id) | Entity::Def(id) => {
                if self.reachable(f, id) {
                    Resolution::Resolved {
                        target: self.ix.defs[id].key.clone(),
                        evidence,
                    }
                } else {
                    Resolution::Unresolved {
                        reason: UnresolvedReason::OutsideProject,
                    }
                }
            }
            Entity::Maybe(ids) => Resolution::Candidate {
                targets: self.keys_of(&ids),
                reason: CandidateReason::AmbiguousModule,
            },
            Entity::Module(g) => Resolution::Module {
                file: self.path_of(g).clone(),
                evidence,
            },
            Entity::External => Resolution::Unresolved {
                reason: UnresolvedReason::External,
            },
            _ => Resolution::Unresolved {
                reason: UnresolvedReason::Opaque,
            },
        }
    }

    // ---- overrides

    /// A method that replaces one of a base class of the repository.
    fn overrides(&self, out: &mut Vec<Binding>) {
        for (id, rec) in self.ix.defs.iter().enumerate() {
            if !matches!(rec.def.kind, DefKind::Method | DefKind::Property) || rec.path.len() < 2 {
                continue;
            }
            if self.ix.owner(rec.file, &rec.path) != Some(id) {
                continue;
            }
            let Some(class) = self.ix.owner(rec.file, &rec.path[..rec.path.len() - 1]) else {
                continue;
            };
            if self.ix.defs[class].def.kind != DefKind::Class {
                continue;
            }
            let found = self
                .members_up(class, &rec.def.local.name, true, false)
                .found;
            let Some(base) = self.ix.primary(&found) else {
                continue;
            };
            if !self.reachable(rec.file, base) {
                continue;
            }
            out.push(Binding {
                file: self.path_of(rec.file).clone(),
                site: rec.def.name_span.clone(),
                from: Scope::Def(rec.def.local.clone()),
                relation: Relation::Overrides,
                name: rec.def.local.name.clone(),
                resolution: Resolution::Resolved {
                    target: self.ix.defs[base].key.clone(),
                    evidence: Evidence::new(EvidenceKind::Overridden),
                },
                entry_guard: false,
            });
        }
    }
}

fn unresolved(relation: Relation, reason: UnresolvedReason) -> (Relation, Resolution) {
    (relation, Resolution::Unresolved { reason })
}

fn module_failure(found: &ModuleRes) -> Resolution {
    let reason = match found {
        ModuleRes::External => UnresolvedReason::External,
        ModuleRes::Outside => UnresolvedReason::OutsideProject,
        ModuleRes::Missing => UnresolvedReason::MissingModule,
        ModuleRes::File(_) | ModuleRes::Package(_) | ModuleRes::Ambiguous(_) => {
            UnresolvedReason::Opaque
        }
    };
    Resolution::Unresolved { reason }
}

/// A call of a class makes an object; a variable passed as an argument is read;
/// a class named where a value stands (`HANDLER = Handler`, `[Handler]`) is the
/// class held as a value, like one handed to a call.
fn relation_for(use_kind: UseKind, target: DefKind) -> Relation {
    match (use_kind, target) {
        (UseKind::Call, DefKind::Class) => Relation::Instantiates,
        (UseKind::Read, DefKind::Class) => Relation::PassesAsValue,
        (
            UseKind::PassAsValue,
            DefKind::Variable | DefKind::Constant | DefKind::Field | DefKind::TypeAlias,
        ) => Relation::Reads,
        _ => plain_relation(use_kind),
    }
}

/// The comma-separated items of a class header's parentheses.
fn header_items(signature: &str) -> Vec<String> {
    let Some(rest) = signature.strip_prefix("class ") else {
        return Vec::new();
    };
    let Some(open) = rest.find('(') else {
        return Vec::new();
    };
    let mut items: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for c in rest[open + 1..].chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                current.push(c);
            }
            ')' | ']' | '}' if depth > 0 => {
                depth -= 1;
                current.push(c);
            }
            ')' => break,
            ',' if depth == 0 => items.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    items.push(current);
    items
}

/// The base classes a `class Name(A, b.B[int], metaclass=M)` signature names.
fn base_names(signature: &str) -> Vec<String> {
    header_items(signature)
        .into_iter()
        .filter_map(|item| {
            let item = item.trim();
            let head = item.split('[').next().unwrap_or(item).trim();
            (!item.contains('=') && is_dotted_name(head)).then(|| head.to_string())
        })
        .collect()
}

/// The `M` of a `class Name(A, metaclass=M)` signature.
fn metaclass_name(signature: &str) -> Option<String> {
    header_items(signature).into_iter().find_map(|item| {
        let value = item.trim().strip_prefix("metaclass")?;
        let value = value.trim_start().strip_prefix('=')?.trim();
        is_dotted_name(value).then(|| value.to_string())
    })
}

/// Names Python provides without an import.
fn is_builtin(name: &str) -> bool {
    const BUILTINS: &[&str] = &[
        "abs",
        "aiter",
        "all",
        "anext",
        "any",
        "ascii",
        "bin",
        "bool",
        "breakpoint",
        "bytearray",
        "bytes",
        "callable",
        "chr",
        "classmethod",
        "compile",
        "complex",
        "delattr",
        "dict",
        "dir",
        "divmod",
        "enumerate",
        "eval",
        "exec",
        "filter",
        "float",
        "format",
        "frozenset",
        "getattr",
        "globals",
        "hasattr",
        "hash",
        "help",
        "hex",
        "id",
        "input",
        "int",
        "isinstance",
        "issubclass",
        "iter",
        "len",
        "list",
        "locals",
        "map",
        "max",
        "memoryview",
        "min",
        "next",
        "object",
        "oct",
        "open",
        "ord",
        "pow",
        "print",
        "property",
        "range",
        "repr",
        "reversed",
        "round",
        "set",
        "setattr",
        "slice",
        "sorted",
        "staticmethod",
        "str",
        "sum",
        "super",
        "tuple",
        "type",
        "vars",
        "zip",
        "__import__",
        "__name__",
        "__file__",
        "__doc__",
        "Exception",
        "BaseException",
        "ValueError",
        "TypeError",
        "KeyError",
        "IndexError",
        "AttributeError",
        "RuntimeError",
        "NotImplementedError",
        "StopIteration",
        "OSError",
        "IOError",
        "ImportError",
        "AssertionError",
        "NameError",
        "LookupError",
        "ArithmeticError",
        "ZeroDivisionError",
        "KeyboardInterrupt",
        "SystemExit",
        "FileNotFoundError",
        "PermissionError",
        "TimeoutError",
        "UnicodeDecodeError",
        "UnicodeEncodeError",
        "Warning",
        "DeprecationWarning",
        "UserWarning",
        "NotImplemented",
        "Ellipsis",
        "True",
        "False",
        "None",
        "self",
        "cls",
    ];
    BUILTINS.contains(&name)
}
