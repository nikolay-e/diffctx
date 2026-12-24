//! The modules and types a path goes through, which the code using it reads: a written
//! qualifier, and the path of the `use` a name came in by.

use rustc_hash::{FxHashMap, FxHashSet};

use diffctx_facts::facts::Span;

use super::{
    Binding, Engine, Ent, EvidenceKind, Import, ImportRec, Name, Namespace, PRIMITIVES, Receiver,
    Ref, Relation, Resolution, Scope, Site, UnresolvedReason, UseKind, Want, path_names,
    scope_path, twins, unresolved,
};

/// What a segment of a path names: a definition, or the name it leads nowhere by.
type Through = Result<usize, Name>;

/// What the `use`s of one file have been credited with.
#[derive(Default)]
pub(super) struct Credited {
    /// The modules on each import's path, walked once.
    paths: FxHashMap<usize, Vec<(Name, Through)>>,
    /// A definition reads a module once, however often it uses what came through it.
    read: FxHashSet<(Scope, Through)>,
    /// A `use` names a module once, however many names it brings through it.
    lined: FxHashSet<(u32, Through)>,
}

pub(super) fn want_of(kind: UseKind) -> Want {
    match kind {
        UseKind::TypeUse => Want::Type,
        UseKind::Call | UseKind::PassAsValue | UseKind::Instantiate => Want::Value,
        _ => Want::Any,
    }
}

impl Engine<'_> {
    /// The module items (the item `mod m`) and types on `path`, each with the position of the
    /// segment that names it, and the segment where the path leaves the modules for
    /// nothing: a removed one is read by that name.
    fn through(&self, site: &Site, path: &[Name]) -> Vec<(usize, Through)> {
        path.iter()
            .enumerate()
            .filter(|(_, name)| !matches!(name.as_str(), "self" | "super" | "crate" | "Self"))
            .filter_map(|(at, name)| {
                let def = match self.walk(site, &path[..=at], Want::Type, 0) {
                    Some(Ent::Def(d)) if self.ix.defs[d].def.local.ns == Namespace::Type => Ok(d),
                    Some(Ent::Mod(m)) => Ok(*self.ix.mod_items.get(&m)?),
                    None if match at {
                        // A primitive is what the segment names where no module took its name.
                        0 => {
                            !PRIMITIVES.contains(&name.as_str()) && !self.declared_crate(site, name)
                        }
                        _ => matches!(
                            self.walk(site, &path[..at], Want::Type, 0),
                            Some(Ent::Mod(_))
                        ),
                    } =>
                    {
                        Err(name.clone())
                    }
                    _ => return None,
                };
                Some((at, def))
            })
            .collect()
    }

    fn credit(&self, f: usize, found: &Through, kind: EvidenceKind) -> Resolution {
        found.as_ref().map_or_else(
            |_| unresolved(UnresolvedReason::NoBinding),
            |d| self.def_resolution(f, *d, kind),
        )
    }

    /// The `use` line names the modules on its path as it names what it imports, which is no
    /// use of them.
    pub(super) fn import_path(
        &self,
        f: usize,
        import: &Import,
        credited: &mut Credited,
        out: &mut Vec<Binding>,
    ) {
        let Some(line) = out
            .last()
            .filter(|b| b.site == import.site && b.file == *self.path_of(f))
            .cloned()
        else {
            return;
        };
        let site = self.site(f, scope_path(&import.enclosing));
        let path = path_names(import.module.as_str());
        for (at, d) in self.through(&site, &path) {
            // A glob over an enum binds the type itself.
            if d.as_ref()
                .is_ok_and(|d| line.targets().contains(&&self.ix.defs[*d].key))
                || !credited.lined.insert((import.site.bytes.start, d.clone()))
            {
                continue;
            }
            out.push(Binding {
                name: path[at].clone(),
                resolution: self.credit(f, &d, EvidenceKind::ImportedName),
                ..line.clone()
            });
        }
    }

    /// `Type::name` and `Enum::Variant` also use the type they are written through, a path
    /// every module it goes through, and a name a `use` brought in those on the `use`'s path.
    pub(super) fn reads_through(
        &self,
        f: usize,
        r: &Ref,
        credited: &mut Credited,
        out: &mut Vec<Binding>,
    ) {
        if r.receiver != Receiver::None || r.use_kind == UseKind::Override {
            return;
        }
        let site = self.site(f, scope_path(&r.enclosing));
        let name = r.name.as_str();
        if !name.ends_with('!') {
            for (at, d) in self.through(&site, &r.qualifier) {
                out.push(Binding {
                    site: twins::qualifier_sites(self.text(f).as_deref(), r)[at].clone(),
                    name: r.qualifier[at].clone(),
                    ..Binding::of(
                        self.path_of(f),
                        r,
                        Relation::Reads,
                        self.credit(f, &d, EvidenceKind::ModuleAttribute),
                    )
                });
            }
        }
        let (head, want) = match r.qualifier.first() {
            Some(head) => (head.clone(), Want::Type),
            None => (Name::new(name.trim_end_matches('!')), want_of(r.use_kind)),
        };
        // A `use` that leads nowhere still says which path the name came by.
        let import = match self.find(&site, &head, want, 0) {
            Some((_, _, import)) => import,
            None => self.ix.files[f]
                .imports_named(head.as_str())
                .filter(|i| i.module == site.module && site.scope.starts_with(&i.scope))
                .max_by_key(|i| i.scope.len()),
        };
        let Some(import) = import else {
            return;
        };
        let key = std::ptr::from_ref::<ImportRec>(import) as usize;
        let modules = credited.paths.entry(key).or_insert_with(|| {
            let path = &import.segs[..import.segs.len() - usize::from(!import.glob)];
            let at = Site {
                file: f,
                module: import.module,
                scope: import.scope.clone(),
            };
            let through = self.through(&at, path).into_iter();
            through.map(|(i, d)| (path[i].clone(), d)).collect()
        });
        for (module, d) in modules.iter() {
            if !credited.read.insert((r.enclosing.clone(), d.clone())) {
                continue;
            }
            // The module's name is not written where it is used: the site holds no word, and
            // so takes no occurrence from the name that is written there.
            out.push(Binding {
                site: Span::new(r.site.bytes.start..r.site.bytes.start, r.site.lines),
                name: module.clone(),
                ..Binding::of(
                    self.path_of(f),
                    r,
                    Relation::Reads,
                    self.credit(f, d, EvidenceKind::ImportedName),
                )
            });
        }
    }
}
