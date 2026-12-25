//! The definitions, scopes and imports of every Python file of a snapshot,
//! indexed for the questions the resolver asks.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use diffctx_facts::facts::{
    Def, DefKey, DefKind, Disambig, EntryKind, Export, Fact, FileFacts, Import, ImportKind,
    LocalKind, Name, Receiver, Scope, UseKind,
};
use diffctx_snapshot::snapshot::WorkspaceModel;
use diffctx_snapshot::snapshot::workspace::ProjectId;

/// The names from the outermost definition to the one in question.
pub(super) type Path = Vec<Name>;

/// The definitions a scope can name, outermost first; empty for a module.
pub(super) fn scope_path(scope: &Scope) -> Path {
    match scope {
        Scope::Module => Vec::new(),
        Scope::Def(key) => {
            let mut path = key.container.clone();
            path.push(key.name.clone());
            path
        }
        Scope::Callback { parent, .. } => scope_path(parent),
    }
}

pub(super) struct DefRec {
    pub file: usize,
    pub def: Def,
    pub path: Path,
    pub key: DefKey,
    /// Where the definition sits among its file's facts.
    pub fact: usize,
}

/// What an import statement binds.
pub(super) enum Spec {
    /// A module, bound whole: `import a.b as c`, or `import a.b` which binds
    /// its head `a`.
    Module { relative: u32, dotted: String },
    /// `from module import name`.
    Member {
        relative: u32,
        module: String,
        name: Name,
    },
    /// `from module import *`.
    Star { relative: u32, module: String },
}

pub(super) struct ImportRec {
    /// The scope the import statement sits in.
    pub scope: Path,
    /// The name it binds; none for a star import.
    pub local: Option<Name>,
    pub spec: Spec,
}

pub(super) struct FileRec {
    pub facts: FileFacts,
    pub dir: String,
    pub is_init: bool,
    pub project: Option<ProjectId>,
    /// Definitions by the path of the scope that holds them.
    pub children: HashMap<Path, Vec<usize>>,
    /// Definitions by their own path (twins share one).
    pub by_path: HashMap<Path, Vec<usize>>,
    /// The names bound as locals in a scope, parameters included.
    pub locals: HashMap<Path, HashSet<Name>>,
    /// The first parameter of each function-like scope.
    pub first_param: HashMap<Path, Name>,
    /// Where a local variable is bound, by scope and name: fact indices.
    pub variables: HashMap<(Path, Name), Vec<usize>>,
    /// The `def`s and `class`es functions give a module's name under `global`.
    pub global_defs: HashMap<Name, BTreeSet<usize>>,
    pub imports: Vec<ImportRec>,
    /// The bytes of the `if __name__ == "__main__":` statements.
    pub guards: Vec<Range<u32>>,
    /// Literal and computed paths put on `sys.path`.
    pub mentions: Vec<String>,
    /// Names the module lists in `__all__`.
    pub exports: HashSet<Name>,
    /// `__all__` is built of more than the names it lists: what it leaves out is unknown.
    pub open_exports: bool,
}

#[derive(Default)]
pub(super) struct Index {
    pub files: Vec<FileRec>,
    pub defs: Vec<DefRec>,
    pub by_file: HashMap<String, usize>,
    /// Directories holding a Python file anywhere below.
    pub dirs: HashSet<String>,
    /// Files by every dotted tail of their module path: `lib/core.py` is under
    /// `lib/core` and `core`.
    pub by_module: HashMap<String, Vec<usize>>,
    /// Methods and nested classes by name: what an untyped receiver may be.
    pub members: HashMap<Name, Vec<usize>>,
    /// Classes by name: what a base nothing binds may be.
    pub classes: HashMap<Name, Vec<usize>>,
    /// The import roots of each file, once found.
    pub roots_cache: RefCell<HashMap<usize, Vec<String>>>,
    /// The directories some file's `sys.path` edit or test suite puts on the
    /// path for the files that rule covers, found once.
    pub placed_roots: OnceCell<HashSet<String>>,
}

pub(super) fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

pub(super) fn join(dir: &str, rest: &str) -> String {
    match (dir.is_empty(), rest.is_empty()) {
        (_, true) => dir.to_string(),
        (true, false) => rest.to_string(),
        (false, false) => format!("{dir}/{rest}"),
    }
}

/// A path without `.` and `..` segments.
pub(super) fn normalise(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out.join("/")
}

impl Index {
    pub(super) fn build(files: Vec<FileFacts>, workspace: &WorkspaceModel) -> Self {
        let mut index = Self::default();
        for (at, facts) in files.into_iter().enumerate() {
            let path = facts.path.as_str().to_string();
            index.by_file.insert(path.clone(), at);
            let stem = path
                .rsplit_once('.')
                .map_or(path.as_str(), |(stem, _)| stem);
            let mut tail = stem.strip_suffix("/__init__").unwrap_or(stem);
            loop {
                index
                    .by_module
                    .entry(tail.to_string())
                    .or_default()
                    .push(at);
                match tail.split_once('/') {
                    Some((_, rest)) => tail = rest,
                    None => break,
                }
            }
            index.add_dirs(&path);
            let project = workspace.project_of(&path);
            let is_init = path.rsplit('/').next() == Some("__init__.py");
            let file = FileRec {
                dir: dir_of(&path).to_string(),
                is_init,
                project,
                facts,
                children: HashMap::new(),
                by_path: HashMap::new(),
                locals: HashMap::new(),
                first_param: HashMap::new(),
                variables: HashMap::new(),
                global_defs: HashMap::new(),
                imports: Vec::new(),
                guards: Vec::new(),
                mentions: Vec::new(),
                exports: HashSet::new(),
                open_exports: false,
            };
            index.files.push(file);
            index.read(at);
        }
        index
    }

    fn add_dirs(&mut self, path: &str) {
        let mut dir = dir_of(path);
        loop {
            if !self.dirs.insert(dir.to_string()) || dir.is_empty() {
                break;
            }
            dir = dir_of(dir);
        }
    }

    /// A symlink holds what it names: the module a link to a file is, and the
    /// package a link to a directory is, are the target's own.
    pub(super) fn follow(&mut self, link: &str, target: &str) {
        let under = format!("{target}/");
        let held: Vec<(String, usize)> = self
            .by_file
            .iter()
            .filter_map(|(path, at)| {
                if path == target {
                    return Some((link.to_string(), *at));
                }
                let rest = path.strip_prefix(&under)?;
                Some((join(link, rest), *at))
            })
            .collect();
        for (path, at) in held {
            self.add_dirs(&path);
            self.by_file.entry(path).or_insert(at);
        }
    }

    fn read(&mut self, at: usize) {
        let blob = std::sync::Arc::clone(&self.files[at].facts.blob);
        let mut writes = Vec::new();
        for (fact_at, fact) in blob.facts.iter().enumerate() {
            match fact {
                Fact::Definition(def) => self.add_def(at, fact_at, def),
                Fact::LocalBinding(local) => {
                    let scope = scope_path(&local.enclosing);
                    let file = &mut self.files[at];
                    file.locals
                        .entry(scope.clone())
                        .or_default()
                        .insert(local.name.clone());
                    if local.kind == LocalKind::Parameter {
                        file.first_param
                            .entry(scope.clone())
                            .or_insert_with(|| local.name.clone());
                    }
                    if local.kind == LocalKind::Variable {
                        file.variables
                            .entry((scope, local.name.clone()))
                            .or_default()
                            .push(fact_at);
                    }
                }
                Fact::Import(import) => self.add_import(at, import),
                Fact::Reference(r)
                    if r.use_kind == UseKind::Write
                        && r.qualifier.is_empty()
                        && matches!(r.receiver, Receiver::None) =>
                {
                    writes.push((scope_path(&r.enclosing), r.name.clone()));
                }
                Fact::Export(Export::Named {
                    name, from: None, ..
                }) => {
                    self.files[at].exports.insert(name.clone());
                }
                Fact::EntryPoint(entry) if entry.kind == EntryKind::ScriptGuard => {
                    self.files[at].guards.push(entry.site.bytes.clone());
                }
                Fact::Export(Export::Star { .. }) => self.files[at].open_exports = true,
                Fact::Reference(r)
                    if r.qualifier.first().is_some_and(|q| q.as_str() == "__all__") =>
                {
                    self.files[at].open_exports = true;
                }
                Fact::PathMention(mention) => {
                    self.files[at].mentions.push(mention.text.clone());
                }
                _ => {}
            }
        }
        // A function writes a name it does not bind only under `global`; a class
        // body's write makes a member of the class.
        for (mut path, name) in writes {
            let in_function = self
                .owner(at, &path)
                .is_some_and(|owner| self.defs[owner].def.kind != DefKind::Class);
            let file = &mut self.files[at];
            if !in_function || file.locals.get(&path).is_some_and(|l| l.contains(&name)) {
                continue;
            }
            path.push(name.clone());
            if let Some(ids) = file.by_path.get(&path) {
                file.global_defs.entry(name).or_default().extend(ids);
            }
        }
        // Methods and nested classes by name, once the owners are known.
        let ids: Vec<usize> = self
            .defs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.file == at)
            .map(|(i, _)| i)
            .collect();
        for id in ids {
            let rec = &self.defs[id];
            if rec.path.len() < 2 {
                continue;
            }
            let owner_path = &rec.path[..rec.path.len() - 1];
            let owner_is_class = self.files[at]
                .by_path
                .get(owner_path)
                .is_some_and(|owners| {
                    owners
                        .iter()
                        .any(|o| self.defs[*o].def.kind == DefKind::Class)
                });
            if owner_is_class && matches!(rec.def.kind, DefKind::Method | DefKind::Class) {
                let name = rec.def.local.name.clone();
                self.members.entry(name).or_default().push(id);
            }
        }
    }

    fn add_def(&mut self, at: usize, fact_at: usize, def: &Def) {
        let key = self.files[at].facts.key(&def.local);
        let mut path = def.local.container.clone();
        path.push(def.local.name.clone());
        let id = self.defs.len();
        self.defs.push(DefRec {
            file: at,
            def: def.clone(),
            path: path.clone(),
            key,
            fact: fact_at,
        });
        if def.kind == DefKind::Class {
            let named = self.classes.entry(def.local.name.clone());
            named.or_default().push(id);
        }
        let file = &mut self.files[at];
        file.children
            .entry(def.local.container.clone())
            .or_default()
            .push(id);
        file.by_path.entry(path).or_default().push(id);
    }

    fn add_import(&mut self, at: usize, import: &Import) {
        if matches!(import.kind, ImportKind::Dynamic | ImportKind::SideEffect) {
            return;
        }
        let scope = scope_path(&import.enclosing);
        let module = import.module.as_str().to_string();
        let file = &mut self.files[at];
        if import.names.is_empty() && !import.star.is_star() && import.relative == 0 {
            // `import a.b.c` binds `a`; `import a.b.c as x` binds `x` to the whole.
            let (local, dotted) = match &import.default {
                Some(alias) => (alias.clone(), module),
                None => {
                    let head = module.split('.').next().unwrap_or("").to_string();
                    (Name::new(head.as_str()), head)
                }
            };
            file.imports.push(ImportRec {
                scope,
                local: Some(local),
                spec: Spec::Module {
                    relative: 0,
                    dotted,
                },
            });
            return;
        }
        if import.star.is_star() {
            file.imports.push(ImportRec {
                scope,
                local: None,
                spec: Spec::Star {
                    relative: import.relative,
                    module,
                },
            });
            return;
        }
        for (name, alias) in &import.names {
            file.imports.push(ImportRec {
                scope: scope.clone(),
                local: Some(alias.clone().unwrap_or_else(|| name.clone())),
                spec: Spec::Member {
                    relative: import.relative,
                    module: module.clone(),
                    name: name.clone(),
                },
            });
        }
    }

    /// The definition a path names: the primary of its twins.
    pub(super) fn owner(&self, file: usize, path: &[Name]) -> Option<usize> {
        let ids = self.files[file].by_path.get(path)?;
        self.primary(ids)
    }

    /// Of definitions sharing one key apart from their disambiguator: the one
    /// the code means by the name. A `TYPE_CHECKING` twin and an `@overload`
    /// stub stand behind it.
    pub(super) fn primary(&self, ids: &[usize]) -> Option<usize> {
        self.primary_at(ids, None)
    }

    /// The same, read at byte `at` of the scope that declares the name: a later
    /// declaration rebinds it, so the last one before the use holds. A use in
    /// another scope runs when all of them have.
    pub(super) fn primary_at(&self, ids: &[usize], at: Option<u32>) -> Option<usize> {
        let plain = |id: &usize| self.defs[*id].def.local.disambig.is_none();
        let bound = |id: &usize| at.is_none_or(|at| self.defs[*id].def.span.bytes.start <= at);
        ids.iter()
            .copied()
            .rfind(|id| plain(id) && bound(id))
            .or_else(|| ids.iter().copied().find(plain))
            .or_else(|| {
                ids.iter()
                    .copied()
                    .find(|id| !matches!(self.defs[*id].def.local.disambig, Some(Disambig::Cfg(_))))
            })
            .or_else(|| ids.first().copied())
    }

    /// A definition an `except` handler gives a name its `try` body imports:
    /// what the import binds is meant, and this is what stands in when it fails.
    pub(super) fn is_fallback(&self, id: usize) -> bool {
        matches!(&self.defs[id].def.local.disambig, Some(Disambig::Cfg(c)) if c == "fallback")
    }

    pub(super) fn has_init(&self, dir: &str) -> bool {
        self.by_file.contains_key(&join(dir, "__init__.py"))
    }

    /// The file of module `rest` (`a/b`) under the import root `root`.
    pub(super) fn find_module(&self, root: &str, rest: &str) -> Option<usize> {
        let base = join(root, rest);
        if rest.is_empty() {
            return self.by_file.get(&join(root, "__init__.py")).copied();
        }
        [
            // Python looks for the package before the module of the same name.
            format!("{base}/__init__.py"),
            format!("{base}.py"),
            format!("{base}.pyi"),
        ]
        .iter()
        .find_map(|candidate| self.by_file.get(candidate).copied())
    }
}
