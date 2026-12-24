//! Reading what a range changed into changed definitions: the semantic changes, the moved declarations,
//! the reshaped defaults.

use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use anyhow::Result;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::fold::{self, Basis};

use diffctx_facts::facts::{
    Def, DefChange, DefKey, DefKind, Delta, EntryKind, EntryPoint, Export, Fact, FileFacts,
    Framework, HeldAs, HeldString, Import, Language, Lexical, ModulePath, Name, Origin, ProjectId,
    Scope, SemanticDef, Star, Visibility, facts_of, facts_of_each, holds_data, members_of,
    semantic_changes,
};

use diffctx_resolve::resolve::{Binding, Definition, Relation, Resolution};

use diffctx_resolve::vocabulary::family::{Family, Resolver};

use diffctx_snapshot::snapshot::{ChangeKind, RepoPath, SideTag};

use super::super::verdict::{Reach, Subject};

use super::super::changed::{Changed, How, Whole, is_label_definition, own_span, own_tokens_held};

use diffctx_occurrence::tokens::Names;

use super::super::cells::{merge, strands};

use super::Cell;
use super::within_scope;

fn subject(def: &diffctx_resolve::resolve::Definition, reach: Reach) -> Subject {
    Subject {
        key: def.key.clone(),
        reach,
        within: own_span(def.kind, def.span.lines),
        passing: None,
    }
}

/// What a file hands out: a name, or the module a star takes, and the lines that say so.
type HandedOut = Vec<(Option<Name>, Option<ModulePath>, (u32, u32))>;

fn held_strings(file: &FileFacts) -> Rc<Vec<HeldString>> {
    let held = file.blob.facts.iter().filter_map(|fact| match fact {
        Fact::HeldString(held) => Some(held.clone()),
        _ => None,
    });
    Rc::new(held.collect())
}

/// The languages whose docstring a program may read as a value (`__doc__`, a
/// grammar or a CLI help text, a doctest, a tool description).
const READS_DOCSTRINGS_AT_RUN_TIME: &[Language] = &[Language::Python];

/// Families whose top-level names share one namespace in the program: a definition
/// moved to another file is still found by every use.
const PROGRAM_NAMESPACE: &[Family] = &[Family::C];

/// What says which type a member is declared in.
type Holder<'a> = (
    &'a ProjectId,
    &'a ModulePath,
    Language,
    &'a [Name],
    &'a Name,
);

fn as_holder(key: &DefKey) -> Holder<'_> {
    let local = &key.local;
    let (container, name) = (local.container.as_slice(), &local.name);
    (&key.project, &key.module, key.language, container, name)
}

fn holder_of(member: &DefKey) -> Option<Holder<'_>> {
    let (name, outer) = member.local.container.split_last()?;
    Some((
        &member.project,
        &member.module,
        member.language,
        outer,
        name,
    ))
}

/// Whether `holder` names the type that `member` is declared in.
fn holds(holder: &DefKey, member: &DefKey) -> bool {
    holder_of(member) == Some(as_holder(holder))
}

const DATA_MEMBERS: [DefKind; 3] = [DefKind::Field, DefKind::Variable, DefKind::Constant];

/// Where a definition moved from, when nothing it says changed.
fn moved_as_it_was(d: &SemanticDef) -> Option<&DefKey> {
    match &d.change {
        DefChange::Changed {
            origin: Origin::Moved { from },
            delta,
        } if !(delta.signature || delta.body || delta.visibility || delta.decorators) => Some(from),
        _ => None,
    }
}

/// A data member whose holder is built from it, and the kind of definition holding it.
const HOLDERS: [(Family, DefKind, DefKind); 4] = [
    (Family::Python, DefKind::Field, DefKind::Class),
    (Family::Python, DefKind::Variable, DefKind::Class),
    (Family::Python, DefKind::Constant, DefKind::Class),
    (Family::Swift, DefKind::Property, DefKind::Struct),
];

/// Names a head file spells when it reads a docstring: `__doc__` itself, the
/// `inspect` readers, a doctest runner, a CLI parser or a grammar library that
/// takes its rule from one, a tool registered by its function.
const DOCSTRING_READERS: [&str; 8] = [
    "__doc__", "getdoc", "cleandoc", "doctest", "docopt", "ply", "yacc", "add_tool",
];

const DOCTEST_PROMPT: &str = ">>>";

impl Cell {
    /// What the range did to the family's definitions: the cell's changed list.
    pub(super) fn read_changes(&mut self) -> Result<()> {
        let set = semantic_changes(&self.ctx, &self.cache)?;
        self.losses.extend(set.losses.iter().cloned());
        self.renumbered = set.renumbered;
        let (reshaped, away) = self.reshaped_defaults(&set.defs)?;
        let python: Vec<_> = set
            .defs
            .iter()
            .filter(|d| !away.contains(&d.key))
            .chain(reshaped.iter())
            .filter(|d| self.family.has(d.key.language))
            .filter(|d| {
                [&d.head, &d.base]
                    .into_iter()
                    .flatten()
                    .any(|file| within_scope(&self.scope, file.as_str()))
            })
            .collect();
        // A file git renames byte for byte took its definitions along: their
        // place changed, nothing they say did (#593). The stale readers of the
        // old path are the file-level channel's.
        let pure_moves: FxHashSet<(&RepoPath, &RepoPath)> = self
            .ctx
            .changes
            .changes
            .iter()
            .filter(|c| c.kind == ChangeKind::Renamed && c.similarity == Some(100))
            .filter_map(|c| Some((c.from.as_ref()?, &c.path)))
            .collect();
        let moved_with_its_file = |d: &SemanticDef| {
            moved_as_it_was(d).is_some()
                && matches!((&d.base, &d.head), (Some(from), Some(to))
                    if pure_moves.contains(&(from, to)))
        };
        let (moved, lifted) = self.moved_declarations(&python)?;
        let python: Vec<_> = python
            .into_iter()
            .filter(|&d| !moved.contains(&d.key) && !moved_with_its_file(d))
            .collect();
        // A decorated function, method or class is never set aside as a doc or
        // layout edit: a decorator may read the docstring (CLI help, routes), and
        // neither is one whose docstring the program reads (gh#637). A docstring
        // edit lists its rows; a comment-only one is traced and its rows fold as
        // no code change (`basis_of`).
        let mut decorated: FxHashSet<DefKey> = FxHashSet::default();
        let mut doctested = FxHashMap::default();
        for d in &python {
            if own_tokens_held(d)
                && (self.decorated_at_head(d) || self.docstring_is_read(d, &mut doctested))
            {
                decorated.insert(d.key.clone());
            }
        }
        let entries: FxHashMap<&DefKey, &SemanticDef> =
            python.iter().map(|d| (&d.key, *d)).collect();
        let mut wholes = FxHashMap::default();
        for d in python.iter().filter(|d| own_tokens_held(d)) {
            self.whole(d, &entries, &decorated, &mut wholes)?;
        }
        let whole = |d: &SemanticDef| {
            (own_tokens_held(d) && !decorated.contains(&d.key))
                .then(|| wholes.get(&d.key).copied().unwrap_or(Whole::Layout))
        };
        let layout_only = |d: &SemanticDef| whole(d) == Some(Whole::Layout);
        // A definition whose members were added, removed or edited, and nothing
        // else: their own rows are the change, and say what it was.
        let folded = |d: &SemanticDef| whole(d) == Some(Whole::Members);
        for d in &python {
            if !layout_only(d) && !folded(d) {
                self.changed_keys.insert(d.key.clone());
            }
        }
        let gone_holders: FxHashSet<Holder<'_>> = (python.iter())
            .filter(|c| c.head.is_none() && matches!(c.change, DefChange::Removed))
            .map(|c| as_holder(&c.key))
            .collect();
        // The members of a Rust type that moved (an enum's variants, a struct's
        // fields) went with it: they are no removals of their own.
        let moved_holders: FxHashSet<Holder<'_>> = (python.iter())
            .filter(|_| self.family == Family::Rust)
            .filter_map(|c| match &c.change {
                DefChange::Changed {
                    origin: Origin::Moved { from },
                    ..
                } => Some(as_holder(from)),
                _ => None,
            })
            .collect();
        let added: FxHashSet<&DefKey> = (python.iter())
            .filter(|d| matches!(d.change, DefChange::Added))
            .map(|d| &d.key)
            .collect();
        // The names each file imports from a definition the range adds: such a
        // top-level Python name moved, and its old module still offers it.
        let bindings = self.head.bindings();
        let reexported: FxHashSet<(&str, &str)> = (self.bindings_by_file.iter())
            .filter(|_| self.family == Family::Python && !added.is_empty())
            .flat_map(|(file, at)| at.iter().map(move |at| (file.as_str(), &bindings[*at])))
            .filter(|(_, b)| {
                matches!(b.relation, Relation::Imports | Relation::Reexports)
                    && b.targets().into_iter().any(|target| added.contains(target))
            })
            .map(|(file, b)| (file, b.name.as_str()))
            .collect();
        let mut by_key: BTreeMap<(DefKey, String), Changed> = BTreeMap::new();
        let mut removed: Vec<Changed> = Vec::new();
        for d in &python {
            match &d.change {
                // A definition the range removed, or one whose pairing is ambiguous and
                // that only the base has: reported either way, the second as not
                // determined (`Gap::Unpaired`), never dropped.
                DefChange::Removed | DefChange::Unknown { .. } if d.head.is_none() => {
                    let unpaired = matches!(d.change, DefChange::Unknown { .. });
                    let Some(file) = d.base.as_ref() else {
                        continue;
                    };
                    if d.key.local.container.is_empty()
                        && reexported.contains(&(file.as_str(), d.key.local.name.as_str()))
                    {
                        continue;
                    }
                    let Some((kind, lines, public)) = self.base_definition(file, &d.key)? else {
                        continue;
                    };
                    // The members of a class that left go with its line.
                    let holder = holder_of(&d.key);
                    if DATA_MEMBERS.contains(&kind)
                        && holder.is_some_and(|h| gone_holders.contains(&h))
                    {
                        continue;
                    }
                    if holder.is_some_and(|h| moved_holders.contains(&h))
                        || self.moved_within_type(&d.key, kind, None)
                    {
                        continue;
                    }
                    let gone = Changed {
                        name: self.shown_name(kind, d.key.local.name.as_str(), file.as_str()),
                        kind,
                        file: file.as_str().to_string(),
                        lines,
                        stale: vec![d.key.clone()],
                        unpaired,
                        public,
                        overload: self.overload(SideTag::Base, file, &d.key)?,
                        ..Changed::default()
                    };
                    // A class that lost its constructor or a field is changed like
                    // one whose constructor or field was edited: what builds,
                    // extends or names it is affected, and nothing says so under
                    // the removed member.
                    let rebuilt = match kind {
                        DefKind::Constructor => Some(Reach::Constructor),
                        DefKind::Field | DefKind::Variable | DefKind::Constant => {
                            Some(Reach::Construction)
                        }
                        _ => None,
                    };
                    if let (Some(reach), Family::Python) = (rebuilt, self.family) {
                        if let Some(class) = self.class_holding(&gone.file, &d.key, DefKind::Class)
                        {
                            let passing = (reach == Reach::Construction)
                                .then(|| self.passed_to_reach(&gone.file, &d.key, class))
                                .flatten();
                            merge(
                                &mut by_key,
                                Changed {
                                    name: class.key.local.name.as_str().to_string(),
                                    kind: class.kind,
                                    file: class.file.as_str().to_string(),
                                    lines: class.span.lines,
                                    how: How::Edited { layout_only: false },
                                    subjects: vec![Subject {
                                        passing,
                                        ..subject(class, reach)
                                    }],
                                    ..Changed::default()
                                },
                            );
                        }
                    }
                    if !lifted.contains_key(&d.key) {
                        removed.push(gone);
                    }
                }
                _ if folded(d)
                    || (lifted.contains_key(&d.key) && !matches!(d.change, DefChange::Added)) => {}
                change => {
                    // The file is walked only where another one holds the key first.
                    let in_head = |first: &'_ Definition| match &d.head {
                        Some(file) if first.file != *file => {
                            self.defs_in(file.as_str()).find(|def| def.key == d.key)
                        }
                        _ => None,
                    };
                    let Some(def) = self
                        .definition(&d.key)
                        .map(|first| in_head(first).unwrap_or(first))
                    else {
                        continue;
                    };
                    if wholes.get(&d.key) == Some(&Whole::Members)
                        && self.lost_only_omittable_fields(d, def, &python)
                    {
                        continue;
                    }
                    // A decorated type whose data members swapped is just as
                    // unaccounted: `whole` sets decorated ones aside, `wholes` does not.
                    let unaccounted = wholes.get(&d.key) == Some(&Whole::Unaccounted);
                    let how = match change {
                        DefChange::Added if !lifted.contains_key(&d.key) => How::Added,
                        _ => How::Edited {
                            layout_only: layout_only(d),
                        },
                    };
                    let basis = match change {
                        DefChange::Changed {
                            origin: Origin::Same,
                            delta,
                        } if !unaccounted => self.basis_of(d, def, *delta),
                        _ => None,
                    };
                    let mut stale = match change {
                        DefChange::Changed {
                            origin: Origin::Moved { from } | Origin::Renamed { from },
                            ..
                        } => vec![from.clone()],
                        _ => lifted.get(&d.key).map_or_else(Vec::new, Clone::clone),
                    };
                    // A definition that moved while a file still names the old
                    // path is a removal as well: what names it broke, and says so
                    // under the old path, not as a caller of the new one.
                    if let (
                        DefChange::Changed {
                            origin: Origin::Moved { from },
                            ..
                        },
                        Some(base_file),
                    ) = (change, d.base.as_ref())
                    {
                        if let Some((kind, lines, public)) = self
                            .base_definition(base_file, from)?
                            .filter(|(kind, ..)| !self.moved_within_type(from, *kind, Some(&d.key)))
                        {
                            let gone = Changed {
                                name: from.local.name.as_str().to_string(),
                                kind,
                                file: base_file.as_str().to_string(),
                                lines,
                                stale: vec![from.clone()],
                                public,
                                ..Changed::default()
                            };
                            let landed = Some(&d.key).filter(|k| k.local.container.is_empty());
                            if self.stranded(&gone, landed) {
                                removed.push(gone);
                                stale = Vec::new();
                            }
                        }
                    }
                    // The selectors that selected labels at the base, and select
                    // nothing after the edit, are the readers the edit broke: the
                    // key is its own stale name.
                    if self.family == Family::Config
                        && is_label_definition(&d.key)
                        && matches!(change, DefChange::Changed { origin: Origin::Same, delta }
                            if delta.body)
                    {
                        stale = vec![d.key.clone()];
                    }
                    let unpaired = matches!(change, DefChange::Unknown { .. });
                    // A default export that only changed its form is one export: its
                    // place in the surface moves with its signature, not its name.
                    let reshaped_here = reshaped.iter().any(|r| r.key == d.key);
                    let api = self.surface_moved(d, change, reshaped_here);
                    // Its lines moved as they were, but to another holder: other code reaches it now.
                    let rehomed = lifted.contains_key(&d.key)
                        || matches!(change, DefChange::Changed { origin: Origin::Moved { from }, .. }
                            if from.local.container != d.key.local.container);
                    let overload = self.overload(SideTag::Head, &def.file, &d.key)?;
                    let was_public = match (change, &d.base) {
                        (DefChange::Changed { origin, delta }, Some(file)) if delta.visibility => {
                            let old = match origin {
                                Origin::Same => self.base_key(&d.key),
                                Origin::Moved { from } | Origin::Renamed { from } => from,
                            };
                            self.base_definition(file, old)?
                                .is_some_and(|(.., public)| public)
                        }
                        _ => false,
                    };
                    for mut changed in self.report_as(def, how, stale, unpaired, true) {
                        changed.overload.clone_from(&overload);
                        changed.basis.clone_from(&basis);
                        changed.not_layout = decorated.contains(&d.key) || unaccounted || rehomed;
                        let own = changed.subjects.first().is_some_and(|s| s.key == d.key);
                        changed.api = api && own;
                        changed.public = was_public && own;
                        if own {
                            if let DefChange::Changed { origin, delta } = change {
                                changed.delta = Some(*delta);
                                changed.origin = match origin {
                                    Origin::Same => None,
                                    Origin::Moved { .. } => Some("moved"),
                                    Origin::Renamed { .. } => Some("renamed"),
                                };
                            }
                        }
                        merge(&mut by_key, changed);
                    }
                }
            }
        }
        self.changed = by_key.into_values().chain(removed).collect();
        self.withdraw()?;
        self.changed.sort_by(|a, b| {
            (a.file.as_str(), a.lines, a.name.as_str()).cmp(&(
                b.file.as_str(),
                b.lines,
                b.name.as_str(),
            ))
        });
        Ok(())
    }

    /// The names `file` hands out on one side, with the lines that say so: what it imports at
    /// its top level or exports. A star is known by the module it takes. `None`: the file could
    /// not be read, and the range's own reading of it has said so.
    fn handed_out(&self, side: SideTag, file: &RepoPath) -> Result<Option<HandedOut>> {
        let mut out = HandedOut::default();
        let facts = match facts_of(&self.ctx, side, &self.cache, file) {
            Err(e) if !e.is_interruption() => return Ok(None),
            read => read?,
        };
        let Some(facts) = facts else {
            return Ok(Some(out));
        };
        for fact in &facts.blob.facts {
            match fact {
                Fact::Import(i) if i.enclosing == Scope::Module => {
                    for (name, alias) in &i.names {
                        let name = alias.as_ref().unwrap_or(name).clone();
                        out.push((Some(name), None, i.site.lines));
                    }
                    if i.star == Star::Glob {
                        out.push((None, Some(i.module.clone()), i.site.lines));
                    }
                }
                Fact::Export(Export::Named {
                    site, name, alias, ..
                }) => {
                    let name = alias.as_ref().unwrap_or(name).clone();
                    out.push((Some(name), None, site.lines));
                }
                Fact::Export(Export::Star { site, from, .. }) => {
                    out.push((None, Some(from.clone()), site.lines));
                }
                _ => {}
            }
        }
        Ok(Some(out))
    }

    /// Adds the names an edited file no longer hands out though what they name still
    /// stands: a dropped re-export, an export list that lost an entry. Only a definition is
    /// a subject of a change, so a use that reached one through that file would be named
    /// nowhere (fj#571). One is found by the use it broke: resolved at the base, unknown now.
    fn withdraw(&mut self) -> Result<()> {
        let mut lost: Vec<(&RepoPath, HandedOut)> = Vec::new();
        for c in (self.ctx.changes.changes.iter()).filter(|c| c.kind == ChangeKind::Modified) {
            let (Some(head), Some(mut gone)) = (
                self.handed_out(SideTag::Head, &c.path)?,
                self.handed_out(SideTag::Base, &c.path)?,
            ) else {
                continue;
            };
            gone.retain(|(name, star, _)| !head.iter().any(|(n, s, _)| n == name && s == star));
            if !gone.is_empty() {
                lost.push((&c.path, gone));
            }
        }
        if lost.is_empty() {
            return Ok(());
        }
        let broken: FxHashMap<(&RepoPath, &Scope, &Name), &Binding> = (self
            .ground()
            .unresolved
            .values()
            .flatten())
        .map(|at| &self.head.bindings()[*at])
        .filter(
            |b| matches!(b.resolution, Resolution::Unresolved { reason } if reason.is_unknown()),
        )
        .map(|b| ((&b.file, &b.from, &b.name), b))
        .collect();
        let surface = |b: &Binding| {
            lost.iter().find_map(|(file, names)| {
                let (.., lines) = (names.iter())
                    .find(|(name, ..)| name.as_ref().is_none_or(|name| *name == b.name))?;
                let reaches = || {
                    let workspace = &self.ctx.workspace;
                    workspace.may_reference(b.file.as_str(), file.as_str())
                };
                (**file != b.file && reaches()).then_some((*file, *lines))
            })
        };
        if !broken.values().any(|b| surface(b).is_some()) {
            return Ok(());
        }
        let base = self.base().map_err(|gap| anyhow::anyhow!("{gap}"))?;
        let mut found: BTreeMap<(&DefKey, &RepoPath), Vec<Changed>> = BTreeMap::new();
        for b in base.bindings() {
            let Resolution::Resolved { target, .. } = &b.resolution else {
                continue;
            };
            if !strands(self.family, b.relation)
                || !broken.contains_key(&(&b.file, &b.from, &b.name))
            {
                continue;
            }
            let (Some((file, lines)), Some(def)) = (surface(b), self.definition(target)) else {
                continue;
            };
            found.entry((target, file)).or_insert_with(|| {
                let stale = vec![target.clone()];
                if def.file == *file {
                    let how = How::Edited { layout_only: false };
                    let mut own = self.report_as(def, how, stale, false, true);
                    for changed in &mut own {
                        changed.api = true;
                    }
                    return own;
                }
                vec![Changed {
                    name: b.name.as_str().to_string(),
                    kind: def.kind,
                    file: file.as_str().to_string(),
                    lines,
                    stale,
                    public: true,
                    ..Changed::default()
                }]
            });
        }
        let found: Vec<Changed> = found.into_values().flatten().collect();
        for mut changed in found {
            let known = self.changed.iter_mut().find(|c| {
                c.how != How::Removed && c.file == changed.file && c.key() == changed.key()
            });
            match known {
                Some(known) => {
                    known.api = true;
                    known.stale.append(&mut changed.stale);
                }
                None => self.changed.push(changed),
            }
        }
        Ok(())
    }

    /// Whether a Rust member that left its `impl` is still a member of its type:
    /// an `impl` of that type, in any module, has one of its name and kind. An
    /// inherent member is matched by an inherent one and a trait impl's by the
    /// impl of the same trait. Elsewhere only a move (`moved_to`) keeps its owner:
    /// the container its key names, or a class the old one derives from. A top-level
    /// name has no owner to keep outside `PROGRAM_NAMESPACE`.
    fn moved_within_type(&self, key: &DefKey, kind: DefKind, moved_to: Option<&DefKey>) -> bool {
        let Resolver::Rust(head) = &self.head else {
            return moved_to.is_some_and(|to| {
                (to.local.container == key.local.container
                    && (!key.local.container.is_empty()
                        || PROGRAM_NAMESPACE.contains(&self.family)))
                    || self.derives_from(key, to)
            });
        };
        if key.local.container.is_empty() {
            return false;
        }
        let Ok(Resolver::Rust(base)) = self.base() else {
            return false;
        };
        let Some(owner) = base.owner_of(key) else {
            return false;
        };
        let owned = self.owned.get_or_init(|| {
            (head.definitions().iter())
                .filter_map(|d| {
                    let local = &d.key.local;
                    let owner = head.owner_of(&d.key)?.clone();
                    Some((owner, local.name.clone(), local.disambig.clone(), d.kind))
                })
                .collect()
        });
        let local = &key.local;
        owned.contains(&(
            owner.clone(),
            local.name.clone(),
            local.disambig.clone(),
            kind,
        ))
    }

    /// Whether the class holding `old` extends, through the head's bindings, the
    /// one holding `new`: the old class's callers still reach the member.
    fn derives_from(&self, old: &DefKey, new: &DefKey) -> bool {
        let (Some(sub), Some(sup)) = (self.owner_class(old), self.owner_class(new)) else {
            return false;
        };
        let (mut down, mut at) = (vec![sup], 0);
        while let Some(base) = down.get(at).cloned() {
            at += 1;
            let found: Vec<_> = (self.head.references_to(&base).into_iter())
                .filter_map(|b| self.extended_in_header(b))
                .filter(|holder| !down.contains(holder))
                .collect();
            down.extend(found);
        }
        down.contains(&sub)
    }

    /// The class that names the binding before its first member, so extends it.
    fn extended_in_header(&self, b: &Binding) -> Option<DefKey> {
        let key = self.key_in(b.file.as_str(), &b.from)?;
        let class = self.definition(&key)?;
        let body = (self.defs_by_file.get(class.file.as_str())?.iter())
            .map(|at| self.head.definitions()[*at].span.bytes.start)
            .filter(|at| (class.span.bytes.start + 1..class.span.bytes.end).contains(at))
            .min();
        (matches!(
            class.kind,
            DefKind::Class | DefKind::Interface | DefKind::Trait
        ) && body.is_none_or(|start| b.site.bytes.start < start))
        .then_some(key)
    }

    fn owner_class(&self, member: &DefKey) -> Option<DefKey> {
        let (name, outer) = member.local.container.split_last()?;
        (self.head.definitions().iter())
            .find(|d| {
                d.key.local.name == *name
                    && d.key.local.container[..] == *outer
                    && d.key.module == member.module
                    && d.key.project == member.project
            })
            .map(|d| d.key.clone())
    }

    /// Whether the range moved the definition's place in the module's surface: it
    /// is new, moved to another file or container, renamed, or has another
    /// signature or visibility than at the base. A body, doc or layout edit is
    /// none, and a default export that only changed its form (`reshaped`) moves
    /// with its signature and visibility alone. In Kotlin and Java (JVM callers and the
    /// modules that depend on them name it) it also has to be public at the head: a Java
    /// interface's member is, whatever the text says.
    fn surface_moved(&self, d: &SemanticDef, change: &DefChange, reshaped: bool) -> bool {
        let moved = match change {
            DefChange::Changed { delta, .. } if reshaped => delta.signature || delta.visibility,
            DefChange::Changed { origin, delta } => {
                !matches!(origin, Origin::Same) || delta.signature || delta.visibility
            }
            _ => true,
        };
        moved
            && (!matches!(self.family, Family::Kotlin | Family::Java)
                || d.head.as_ref().is_some_and(|file| {
                    self.declared(SideTag::Head, file, &d.key)
                        .unwrap_or(None)
                        .is_some_and(|def| def.visibility == Visibility::Public)
                }))
    }

    /// The definition of `file` at the head named `name` whose span meets `lines`,
    /// the first in the resolver's order.
    fn first_definition_at(
        &self,
        file: &str,
        name: &str,
        lines: (u32, u32),
    ) -> Option<&diffctx_resolve::resolve::Definition> {
        self.defs_in(file).find(|d| {
            d.key.local.name.as_str() == name
                && d.span.lines.0 <= lines.1
                && lines.0 <= d.span.lines.1
        })
    }

    /// Whether the definition at the head is linked by its bare name: a C function the
    /// linker exports (`static` makes it private), or a Go function a `//export`
    /// comment hands to C. Any language that loads the library reaches it by name.
    /// The facts say it, never the declaration's text.
    pub(crate) fn linked_by_name_at(&self, file: &str, name: &str, lines: (u32, u32)) -> bool {
        let Some(def) = self.first_definition_at(file, name, lines) else {
            return false;
        };
        let Ok(Some(facts)) = facts_of(&self.ctx, SideTag::Head, &self.cache, &def.file) else {
            return false;
        };
        let language = facts.language();
        facts.defs().any(|d| {
            d.local == def.key.local
                && d.kind == DefKind::Function
                && match language {
                    Language::C => d.visibility != Visibility::Private,
                    Language::Go => d.decorators.iter().any(|n| n.as_str() == "export"),
                    _ => false,
                }
        })
    }

    /// The annotations a Kotlin definition states at the head, by where it is:
    /// the JVM entry points a framework calls are read off them. `None` for
    /// another family or a definition the facts do not hold.
    pub(crate) fn annotations_at(
        &self,
        file: &str,
        name: &str,
        lines: (u32, u32),
    ) -> Option<Vec<String>> {
        if self.family != Family::Kotlin {
            return None;
        }
        let def = self.first_definition_at(file, name, lines)?;
        let found = self
            .declared(SideTag::Head, &def.file, &def.key)
            .unwrap_or(None)?;
        Some(
            found
                .decorators
                .iter()
                .map(|n| n.as_str().to_string())
                .collect(),
        )
    }

    /// Whether a call spanning `line` of `file` at the head reaches a definition by a
    /// name the code computes (`getattr(obj, name)`, `globals()[key]`, `eval`).
    pub(crate) fn computes_name_at(&self, file: &str, line: u32) -> Result<bool> {
        let path = RepoPath::new(file)?;
        let Some(facts) = facts_of(&self.ctx, SideTag::Head, &self.cache, &path)? else {
            return Ok(false);
        };
        Ok(facts.blob.facts.iter().any(|fact| {
            matches!(fact, Fact::ComputedName { site, .. }
                if (site.lines.0..=site.lines.1).contains(&line))
        }))
    }

    /// Whether Jackson calls the Java definition at the head, by where it is: a
    /// getter of a class it serializes.
    pub(crate) fn serialized_at(&self, file: &str, name: &str, lines: (u32, u32)) -> bool {
        self.first_definition_at(file, name, lines)
            .is_some_and(|def| self.head.serialized(&def.key))
    }

    /// The imports `file` states at the head.
    pub(crate) fn imports_at(&self, file: &str) -> Result<Vec<Import>> {
        let path = RepoPath::new(file)?;
        let Some(facts) = facts_of(&self.ctx, SideTag::Head, &self.cache, &path)? else {
            return Ok(Vec::new());
        };
        Ok(facts
            .blob
            .facts
            .iter()
            .filter_map(|fact| match fact {
                Fact::Import(import) => Some(import.clone()),
                _ => None,
            })
            .collect())
    }

    /// The strings of `file` at the head that span `line`, with what their
    /// position in the file's tree holds them as. A Go package's callable strings
    /// count only where the package itself resolves a name by string (`Lookup`,
    /// `MethodByName`, `FieldByName`).
    pub(crate) fn held_strings_at(&self, file: &str, line: u32) -> Result<Vec<(HeldAs, String)>> {
        let path = RepoPath::new(file)?;
        let Some(strings) = self.held_strings_in(&path)? else {
            return Ok(Vec::new());
        };
        let mut held: Vec<(HeldAs, String)> = strings
            .iter()
            .filter(|held| (held.site.lines.0..=held.site.lines.1).contains(&line))
            .map(|held| (held.held.clone(), held.text.clone()))
            .collect();
        if self.family == Family::Go
            && held.iter().any(|(how, _)| *how == HeldAs::Callable)
            && self.owns(file)
            && !self.package_looks_up_by_name(file)
        {
            held.retain(|(how, _)| *how != HeldAs::Callable);
        }
        Ok(held)
    }

    /// Parses `files` together for [`Self::held_strings_at`]. A file that cannot
    /// be read is left out: the line that asks for it reads it again and notes it.
    pub(crate) fn prefetch_held_strings(&self, files: &[&str]) {
        if self.ctx.run.read_fault.is_some() {
            return;
        }
        let paths: Vec<RepoPath> = {
            let known = self.held_strings.borrow();
            (files.iter().flat_map(|file| RepoPath::new(file)))
                .filter(|path| !known.contains_key(path))
                .collect()
        };
        let asked: Vec<&RepoPath> = paths.iter().collect();
        let read = facts_of_each(&self.ctx, SideTag::Head, &self.cache, &asked);
        let mut known = self.held_strings.borrow_mut();
        for (path, facts) in paths.into_iter().zip(read) {
            if let Ok(facts) = facts {
                known.insert(path, facts.as_ref().map(held_strings));
            }
        }
    }

    fn held_strings_in(&self, path: &RepoPath) -> Result<Option<Rc<Vec<HeldString>>>> {
        let known = self.held_strings.borrow().get(path).cloned();
        if let Some(known) = known {
            return Ok(known);
        }
        let facts = facts_of(&self.ctx, SideTag::Head, &self.cache, path)?;
        let strings = facts.as_ref().map(held_strings);
        self.held_strings
            .borrow_mut()
            .insert(path.clone(), strings.clone());
        Ok(strings)
    }

    /// The head text of `file` and the byte ranges of its string literals, as the
    /// file's tree reads them; `None` where no tree records the strings.
    pub(crate) fn string_pieces(&self, file: &str) -> Result<Option<(String, Vec<Range<u32>>)>> {
        let path = RepoPath::new(file)?;
        let Some(facts) = facts_of(&self.ctx, SideTag::Head, &self.cache, &path)? else {
            return Ok(None);
        };
        let ranges: Vec<Range<u32>> = facts
            .blob
            .lexical
            .iter()
            .filter(|(_, kind)| *kind == Lexical::String)
            .map(|(range, _)| range.clone())
            .collect();
        if ranges.is_empty() {
            return Ok(None);
        }
        let Some(bytes) = self.ctx.head.read(&path)? else {
            return Ok(None);
        };
        let Ok(text) = String::from_utf8(bytes.to_vec()) else {
            return Ok(None);
        };
        Ok(Some((text, ranges)))
    }

    /// Whether a file of `file`'s directory, the Go package, references one of the calls
    /// that resolve a name given as a string.
    fn package_looks_up_by_name(&self, file: &str) -> bool {
        fn dir(path: &str) -> Option<&str> {
            path.rsplit_once('/').map(|(dir, _)| dir)
        }
        let target = dir(file);
        self.bindings_by_file
            .iter()
            .filter(|(path, _)| dir(path) == target)
            .flat_map(|(_, at)| at)
            .any(|&at| {
                diffctx_facts::facts::lang::go::BY_NAME_LOOKUPS
                    .contains(&self.head.bindings()[at].name.as_str())
            })
    }

    fn framework_entries_in(
        &self,
        side: SideTag,
        path: &RepoPath,
    ) -> Result<Option<Rc<Vec<EntryPoint>>>> {
        let key = (path.clone(), side);
        let known = self.framework_entries.borrow().get(&key).cloned();
        if let Some(known) = known {
            return Ok(known);
        }
        let facts = facts_of(&self.ctx, side, &self.cache, path)?;
        let entries = facts.map(|f| {
            Rc::new(
                f.blob
                    .facts
                    .iter()
                    .filter_map(|fact| match fact {
                        Fact::EntryPoint(entry) => Some(entry.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
            )
        });
        self.framework_entries
            .borrow_mut()
            .insert(key, entries.clone());
        Ok(entries)
    }

    /// The entries a framework makes of the definition at the head, by where it
    /// is: what the facts state of who calls it (a route, a scheduled job, a
    /// command, a tool, a fixture). Empty for a definition no rule matches, and
    /// for one the facts do not hold; an `Err` where the file could not be read.
    pub(crate) fn framework_entries_at(
        &self,
        file: &str,
        name: &str,
        lines: (u32, u32),
    ) -> Result<Vec<(EntryKind, Framework)>> {
        let Some(def) = self.first_definition_at(file, name, lines) else {
            return Ok(Vec::new());
        };
        let Some(entries) = self.framework_entries_in(SideTag::Head, &def.file)? else {
            return Ok(Vec::new());
        };
        Ok(entries
            .iter()
            .filter_map(|entry| match &entry.target {
                Scope::Def(local) if *local == def.key.local => {
                    Some((entry.kind, entry.framework.clone()?))
                }
                _ => None,
            })
            .collect())
    }

    /// The entries a framework made of the definition a range removed, read off
    /// the base: what its callers outside the code (a route's clients) reached it
    /// by. `lines` are its span at the base.
    pub(crate) fn removed_entries_at(
        &self,
        file: &str,
        name: &str,
        lines: (u32, u32),
    ) -> Result<Vec<(EntryKind, Framework)>> {
        let path = RepoPath::new(file)?;
        let Some(entries) = self.framework_entries_in(SideTag::Base, &path)? else {
            return Ok(Vec::new());
        };
        Ok(entries
            .iter()
            .filter(|entry| {
                matches!(&entry.target, Scope::Def(local) if local.name.as_str() == name)
                    && entry.site.lines.0 <= lines.1
                    && lines.0 <= entry.site.lines.1
            })
            .filter_map(|entry| Some((entry.kind, entry.framework.clone()?)))
            .collect())
    }

    /// Whether a handler of `file` at the head serves the route: the one that did was
    /// renamed or moved, and its clients still reach it.
    pub(crate) fn serves(&self, file: &str, route: &Framework) -> Result<bool> {
        let entries = self.framework_entries_in(SideTag::Head, &RepoPath::new(file)?)?;
        Ok(entries.is_some_and(|entries| {
            entries.iter().any(|entry| {
                entry.kind == EntryKind::Route
                    && entry.framework.as_ref().is_some_and(|served| {
                        served.label == route.label
                            && (served.verb.is_none() || served.verb == route.verb)
                    })
            })
        }))
    }

    /// Whether the definition at the head is a function, method or class with
    /// decorators, or a field, type or variant with attributes or annotations
    /// written before it (a Go name's only decorator is its export).
    fn decorated_at_head(&self, d: &SemanticDef) -> bool {
        let Some(file) = d.head.as_ref() else {
            return false;
        };
        // A definition whose facts cannot be read is not known to be undecorated:
        // `true` keeps it listed.
        let Ok(found) = self.declared(SideTag::Head, file, &d.key) else {
            return true;
        };
        found.is_some_and(|def| {
            !def.decorators.is_empty()
                && match def.kind {
                    DefKind::Function | DefKind::Method | DefKind::Constructor | DefKind::Class => {
                        true
                    }
                    DefKind::Field
                    | DefKind::Struct
                    | DefKind::Enum
                    | DefKind::EnumMember
                    | DefKind::Trait
                    | DefKind::Interface => d.key.language != Language::Go,
                    _ => false,
                }
        })
    }

    /// Whether the edit of a definition's docstring is an edit of the program:
    /// something at the head reads docstrings at run time, or the file's strings
    /// hold a doctest. What cannot be told is read (`true`): it stays listed.
    fn docstring_is_read<'a>(
        &self,
        d: &'a SemanticDef,
        doctested: &mut FxHashMap<&'a RepoPath, bool>,
    ) -> bool {
        let DefChange::Changed { delta, .. } = &d.change else {
            return false;
        };
        if !delta.doc || !READS_DOCSTRINGS_AT_RUN_TIME.contains(&d.key.language) {
            return false;
        }
        let group = self.tokens.group(self.family.group());
        if !group.unread().is_empty()
            || !group
                .spelling(&Names::new(DOCSTRING_READERS.iter().copied()))
                .is_empty()
        {
            return true;
        }
        let Some(file) = d.head.as_ref() else {
            return true;
        };
        *doctested
            .entry(file)
            .or_insert_with(|| match self.string_pieces(file.as_str()) {
                Ok(Some((text, pieces))) => pieces.iter().any(|piece| {
                    text.get(piece.start as usize..piece.end as usize)
                        .is_none_or(|string| string.contains(DOCTEST_PROMPT))
                }),
                _ => true,
            })
    }

    /// What an edit in place did to a definition, as the folding table reads it.
    /// None when the facts of either side are unread, or when the edit moved the
    /// definition's visibility or only its docstring (a decorator may read it): then
    /// nothing folds. A comment-only edit has a basis with no code delta.
    fn basis_of(&self, d: &SemanticDef, def: &Definition, delta: Delta) -> Option<Basis> {
        // The folding table has no row for a configuration definition: one changed
        // key reaching one reader is the whole answer, whatever the kind says
        // (a Helm named template and a shell function are `Function`s).
        if matches!(
            self.family,
            Family::Config | Family::Terraform | Family::Dockerfile | Family::Shell
        ) {
            return None;
        }
        let code = delta.signature || delta.body || delta.decorators;
        if delta.visibility || (!code && delta.doc) {
            return None;
        }
        let (head, base) = (d.head.as_ref()?, d.base.as_ref()?);
        let at_head = self.declared(SideTag::Head, head, &d.key).unwrap_or(None)?;
        let compatible = if delta.signature && !delta.decorators {
            let at_base = self
                .declared(SideTag::Base, base, self.base_key(&d.key))
                .unwrap_or(None)?;
            fold::compatible(
                at_base.signature.as_deref()?,
                at_head.signature.as_deref()?,
                d.key.local.name.as_str(),
                d.key.language,
            )
        } else {
            None
        };
        Some(Basis {
            kind: def.kind,
            signature: delta.signature,
            body: delta.body,
            decorators: delta.decorators,
            compatible,
            typed: fold::declared_types(
                def.kind,
                d.key.language,
                at_head.signature.as_deref(),
                d.key.local.name.as_str(),
            ),
        })
    }

    /// Whether the fields lifted from `from` into `to`, a class the range adds, left the
    /// subclass's data members in the order they had: its base ones are the new base's
    /// followed by those it keeps. Without that proof the class and the fields are shown.
    fn lifted_in_order(
        &self,
        entries: &[&SemanticDef],
        base_file: &RepoPath,
        from: &DefKey,
        to: &DefKey,
    ) -> Result<bool> {
        let (Some(sub), Some(base)) = (self.owner_class(from), self.owner_class(to)) else {
            return Ok(false);
        };
        let (Some(sub_at), Some(base_at)) = (self.definition(&sub), self.definition(&base)) else {
            return Ok(false);
        };
        let data = |side, file: &RepoPath, class: &DefKey| -> Result<Option<Vec<_>>> {
            Ok(self.members(side, file, class)?.map(|members| {
                (members.into_iter())
                    .filter(|(_, data)| *data)
                    .map(|(key, _)| key.local.name)
                    .collect()
            }))
        };
        let (Some(before), Some(lifted), Some(kept)) = (
            data(SideTag::Base, base_file, &sub)?,
            data(SideTag::Head, &base_at.file, &base)?,
            data(SideTag::Head, &sub_at.file, &sub)?,
        ) else {
            return Ok(false);
        };
        Ok(before == [lifted, kept].concat()
            && (entries.iter()).any(|c| matches!(c.change, DefChange::Added) && holds(&c.key, to)))
    }

    /// The fields lifted into a base class, which every reader still reaches through the
    /// subclass: never removed. Returns the keys folded away on both sides (a lift into a
    /// base the range adds that keeps the subclass's member order, or a field the file took
    /// along), and every lift's keys, a receiver mapped to the sources it took that no
    /// longer exist (their readers are its, as of a move). A source with two candidate
    /// receivers is shown as it is.
    fn moved_declarations(
        &self,
        entries: &[&SemanticDef],
    ) -> Result<(FxHashSet<DefKey>, FxHashMap<DefKey, Vec<DefKey>>)> {
        let (mut dropped, mut lifted) = (FxHashSet::default(), FxHashMap::default());
        if self.family != Family::Python {
            return Ok((dropped, lifted));
        }
        struct Field<'a> {
            entry: &'a SemanticDef,
            declaration: Def,
        }
        for d in entries {
            let (Some(from), Some(file)) = (moved_as_it_was(d), &d.base) else {
                continue;
            };
            let same_class =
                !d.key.local.container.is_empty() && from.local.container == d.key.local.container;
            if (self.definition(&d.key)).is_some_and(|def| DATA_MEMBERS.contains(&def.kind))
                && (same_class
                    || (self.derives_from(from, &d.key)
                        && self.lifted_in_order(entries, file, from, &d.key)?))
            {
                dropped.insert(d.key.clone());
            }
        }
        let mut gone: Vec<Field<'_>> = Vec::new();
        let mut added: Vec<Field<'_>> = Vec::new();
        for &entry in entries {
            let (side, file, into) = match (&entry.change, &entry.base, &entry.head) {
                (DefChange::Removed, Some(file), None) => (SideTag::Base, file, &mut gone),
                (
                    DefChange::Changed {
                        origin: Origin::Same,
                        ..
                    },
                    Some(file),
                    Some(_),
                ) if !own_tokens_held(entry) => (SideTag::Base, file, &mut gone),
                (DefChange::Added, None, Some(file)) => (SideTag::Head, file, &mut added),
                _ => continue,
            };
            let Some(declaration) = self.declared(side, file, &entry.key)? else {
                continue;
            };
            if DATA_MEMBERS.contains(&declaration.kind) {
                into.push(Field { entry, declaration });
            }
        }
        added.sort_by(|a, b| a.entry.key.local.name.cmp(&b.entry.key.local.name));
        let pairs = gone.iter().filter_map(|from| {
            let name = &from.entry.key.local.name;
            let first = added.partition_point(|to| to.entry.key.local.name < *name);
            let namesakes =
                (added[first..].iter()).take_while(|to| to.entry.key.local.name == *name);
            let mut receivers = namesakes.filter(|to| {
                to.declaration.visibility == from.declaration.visibility
                    && to.declaration.decorators == from.declaration.decorators
                    && (from.entry.head.is_none()
                        || (to.declaration.signature == from.declaration.signature
                            && to.declaration.body_hash == from.declaration.body_hash))
                    && self.derives_from(&from.entry.key, &to.entry.key)
            });
            let only = receivers.next()?;
            receivers.next().is_none().then_some((from, only))
        });
        for (from, to) in pairs {
            let (a, b) = (&from.entry.key, &to.entry.key);
            lifted.entry(a.clone()).or_default();
            let sources = lifted.entry(b.clone()).or_default();
            if let (None, Some(file)) = (&from.entry.head, &from.entry.base) {
                sources.push(a.clone());
                if self.lifted_in_order(entries, file, a, b)? {
                    dropped.extend([a.clone(), b.clone()]);
                }
            }
        }
        Ok((dropped, lifted))
    }

    pub(super) fn declared(
        &self,
        side: SideTag,
        file: &RepoPath,
        key: &DefKey,
    ) -> Result<Option<Def>> {
        Ok(self
            .declarations(side, file)?
            .and_then(|declared| declared.of(&key.local).first().cloned()))
    }

    /// The parameters of a definition whose name others of its holder share.
    fn overload(&self, side: SideTag, file: &RepoPath, key: &DefKey) -> Result<Option<String>> {
        let Some(declared) = self.declarations(side, file)? else {
            return Ok(None);
        };
        let local = &key.local;
        let shared = declared.named(&local.container, &local.name).len() > 1;
        Ok((declared.of(local).first())
            .filter(|_| shared)
            .and_then(|d| d.signature.as_deref())
            .and_then(|s| fold::written_parameters(s, local.name.as_str())))
    }

    /// The module's default export when it changed its form and nothing else: `export
    /// default (a) => …` became `export default function name(a) { … }`, or `export
    /// default f` over a constant. The facts see the removal of `default` and a new
    /// named definition; the export is one, so the two are one rename of it (with the
    /// signature compared, since the name was never part of it), and neither is an
    /// export removed or added. The second list holds the keys the pair replaces. A
    /// named definition the range changed keeps its own row: only the removal goes.
    fn reshaped_defaults(&self, defs: &[SemanticDef]) -> Result<(Vec<SemanticDef>, Vec<DefKey>)> {
        let mut pairs = Vec::new();
        let mut away = Vec::new();
        if self.family != Family::TypeScript {
            return Ok((pairs, away));
        }
        for gone in defs.iter().filter(|d| {
            matches!(d.change, DefChange::Removed)
                && d.head.is_none()
                && d.key.local.name.as_str() == "default"
                && d.key.local.container.is_empty()
        }) {
            let Some(file) = gone.base.as_ref() else {
                continue;
            };
            let Some(head) = facts_of(&self.ctx, SideTag::Head, &self.cache, file)? else {
                continue;
            };
            let Some(local) = head.blob.facts.iter().find_map(|fact| match fact {
                Fact::Export(Export::Default { local: Some(l), .. }) => Some(l.clone()),
                _ => None,
            }) else {
                continue;
            };
            let after =
                (head.defs()).find(|d| d.local.name == local && d.local.container.is_empty());
            let before = self.declared(SideTag::Base, file, &gone.key)?;
            let (Some(before), Some(after)) = (before, after) else {
                continue;
            };
            let key = DefKey {
                local: after.local.clone(),
                ..gone.key.clone()
            };
            away.push(gone.key.clone());
            match defs.iter().find(|d| d.key == key).map(|d| &d.change) {
                None => {}
                Some(DefChange::Added) => away.push(key.clone()),
                Some(_) => continue,
            }
            pairs.push(SemanticDef {
                key,
                change: DefChange::Changed {
                    origin: Origin::Renamed {
                        from: gone.key.clone(),
                    },
                    delta: Delta {
                        signature: before.kind != after.kind || before.signature != after.signature,
                        body: true,
                        ..Delta::default()
                    },
                },
                base: Some(file.clone()),
                head: Some(file.clone()),
            });
        }
        Ok((pairs, away))
    }

    /// The name the answer gives a definition: a script is named by its path, its
    /// definition being the program of the file.
    fn shown_name(&self, kind: DefKind, name: &str, file: &str) -> String {
        if self.family == Family::Shell && kind == DefKind::Module {
            file.to_string()
        } else {
            name.to_string()
        }
    }

    pub(super) fn definition(&self, key: &DefKey) -> Option<&diffctx_resolve::resolve::Definition> {
        self.defs_by_key
            .get(key)
            .map(|at| &self.head.definitions()[*at])
    }

    /// Whether a function is what holds the definition.
    fn inside_function(&self, def: &diffctx_resolve::resolve::Definition) -> bool {
        def.key
            .local
            .container
            .split_last()
            .is_some_and(|(name, outer)| {
                (self.held_as(def.file.as_str(), outer, name).iter())
                    .map(|&at| &self.head.definitions()[at])
                    .filter(|d| matches!(d.kind, DefKind::Function | DefKind::Method))
                    .any(|d| holds(&d.key, &def.key))
            })
    }

    /// The class at the head that holds a member, or held one the range removed:
    /// the definition its container names.
    fn class_holding(
        &self,
        file: &str,
        key: &DefKey,
        holder: DefKind,
    ) -> Option<&diffctx_resolve::resolve::Definition> {
        let (name, outer) = key.local.container.split_last()?;
        (self.held_as(file, outer, name).iter())
            .filter(|&&at| self.head.definitions()[at].kind == holder)
            .min()
            .map(|&at| &self.head.definitions()[at])
    }

    pub(super) fn report_as(
        &self,
        def: &diffctx_resolve::resolve::Definition,
        how: How,
        stale: Vec<DefKey>,
        unpaired: bool,
        holder: bool,
    ) -> Vec<Changed> {
        let mut out = Vec::new();
        let own = |def: &diffctx_resolve::resolve::Definition, reach| Changed {
            name: self.shown_name(def.kind, def.key.local.name.as_str(), def.file.as_str()),
            kind: def.kind,
            file: def.file.as_str().to_string(),
            lines: def.span.lines,
            how,
            subjects: vec![subject(def, reach)],
            stale: stale.clone(),
            unpaired,
            local: self.inside_function(def),
            ..Changed::default()
        };
        let edited = !matches!(how, How::Edited { layout_only: true });
        match def.kind {
            DefKind::Constructor => {
                match self.class_holding(def.file.as_str(), &def.key, DefKind::Class) {
                    Some(class) => {
                        let mut changed = own(class, Reach::Constructor);
                        changed.subjects.push(subject(def, Reach::Every));
                        out.push(changed);
                    }
                    None => out.push(own(def, Reach::Every)),
                }
            }
            // Python data only the range reads is no change to anyone else's code.
            DefKind::Variable | DefKind::Constant | DefKind::Field
                if how == How::Added
                    && self.family == Family::Python
                    && self
                        .landings(def)
                        .all(|(file, line)| self.in_hunk(file, *line)) => {}
            _ => out.push(own(def, Reach::Every)),
        }
        let rule = HOLDERS
            .iter()
            .find(|&&(f, m, _)| f == self.family && m == def.kind);
        if let (true, true, Some(&(_, _, kind))) = (edited, holder, rule) {
            if let Some(class) = self.class_holding(def.file.as_str(), &def.key, kind) {
                let mut changed = own(class, Reach::Construction);
                changed.stale = Vec::new();
                changed.unpaired = false;
                changed.how = How::Edited { layout_only: false };
                out.push(changed);
            }
        }
        out
    }

    /// The base key of what stands under `head` at the head.
    fn base_key<'k>(&'k self, head: &'k DefKey) -> &'k DefKey {
        self.renumbered.get(head).unwrap_or(head)
    }

    /// The `Whole` of `d`, whose own tokens held, and of its members on the way.
    /// A member decorated at the head is never a layout edit.
    fn whole(
        &self,
        d: &SemanticDef,
        by_key: &FxHashMap<&DefKey, &SemanticDef>,
        decorated: &FxHashSet<DefKey>,
        out: &mut FxHashMap<DefKey, Whole>,
    ) -> Result<Whole> {
        if let Some(known) = out.get(&d.key) {
            return Ok(*known);
        }
        let (Some(base), Some(head)) = (&d.base, &d.head) else {
            return Ok(Whole::Layout);
        };
        let whole = match (
            self.members(SideTag::Base, base, self.base_key(&d.key))?,
            self.members(SideTag::Head, head, &d.key)?,
        ) {
            (Some(mut before), Some(after)) => {
                for (key, _) in &mut before {
                    let mut heads = after.iter().map(|(head, _)| head);
                    if let Some(head) = heads.find(|head| self.renumbered.get(head) == Some(key)) {
                        *key = head.clone();
                    }
                }
                let mut copies: FxHashMap<&DefKey, [usize; 2]> = FxHashMap::default();
                for (side, members) in [&before, &after].into_iter().enumerate() {
                    for (key, _) in members {
                        copies.entry(key).or_default()[side] += 1;
                    }
                }
                let mut kept: FxHashSet<&DefKey> = FxHashSet::default();
                let mut accounted = true;
                let mut changed = false;
                for (key, _) in before.iter().chain(&after) {
                    let paired = copies.get(key) == Some(&[1, 1]);
                    let same = match by_key.get(key) {
                        None => paired,
                        Some(m) if paired && own_tokens_held(m) && !decorated.contains(key) => {
                            self.whole(m, by_key, decorated, out)? == Whole::Layout
                        }
                        Some(_) => false,
                    };
                    if same {
                        kept.insert(key);
                    } else {
                        changed = true;
                        accounted &= by_key.contains_key(key);
                    }
                }
                let data = |members: &[(DefKey, bool)]| -> Vec<DefKey> {
                    members
                        .iter()
                        .filter(|(key, data)| *data && kept.contains(key))
                        .map(|(key, _)| key.clone())
                        .collect()
                };
                if !accounted || data(&before) != data(&after) {
                    Whole::Unaccounted
                } else if changed {
                    Whole::Members
                } else {
                    Whole::Layout
                }
            }
            _ => Whole::Unaccounted,
        };
        out.insert(d.key.clone(), whole);
        Ok(whole)
    }

    /// The direct members of the definition `key` names in `file` on one side, in
    /// source order, each with whether its place holds data. `None` when the
    /// file does not hold exactly one definition of that name.
    fn members(
        &self,
        side: SideTag,
        file: &RepoPath,
        key: &DefKey,
    ) -> Result<Option<Vec<(DefKey, bool)>>> {
        let Some(declared) = self.declarations(side, file)? else {
            return Ok(None);
        };
        let [outer] = declared.of(&key.local) else {
            return Ok(None);
        };
        // The facts are in source order: what a definition holds starts within it.
        let facts = &declared.facts.blob.facts;
        let from = facts.partition_point(|f| f.site().bytes.start < outer.span.bytes.start);
        let inside = (facts[from..].iter())
            .take_while(|f| f.site().bytes.start <= outer.span.bytes.end)
            .filter_map(|fact| match fact {
                Fact::Definition(def) => Some(def),
                _ => None,
            });
        Ok(Some(
            members_of(inside, outer)
                .into_iter()
                .map(|member| {
                    let key = declared.facts.key(&member.local);
                    (key, holds_data(member.kind))
                })
                .collect(),
        ))
    }

    fn base_definition(
        &self,
        file: &RepoPath,
        key: &DefKey,
    ) -> Result<Option<(DefKind, (u32, u32), bool)>> {
        let Some(declared) = self.declarations(SideTag::Base, file)? else {
            return Ok(None);
        };
        let Some(def) = declared.of(&key.local).first() else {
            return Ok(None);
        };
        // A member is public when the definition holding it is too.
        let held = key
            .local
            .container
            .split_last()
            .is_none_or(|(name, outer)| {
                (declared.named(outer, name).iter()).any(|c| c.visibility == Visibility::Public)
            });
        Ok(Some((
            def.kind,
            def.span.lines,
            held && self
                .head
                .exports(file.as_str(), def.visibility, &self.ctx.workspace),
        )))
    }
}
