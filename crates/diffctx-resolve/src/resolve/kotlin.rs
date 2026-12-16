//! Kotlin: every reference and import of the facts layer bound to the
//! definitions it lands on.
//!
//! The facts state names and the chain written before them (see
//! `facts::lang::kotlin`); this layer walks the chain through what Kotlin itself
//! resolves a name by: the file's own declarations, an import and its alias, the
//! declared package, a wildcard import, the enclosing classes and the instance
//! they hold (an `inner` class sees the one around it), an object or companion
//! used as a qualifier, a receiver's declared type (a local, a parameter, a
//! property of the class or of a source-visible base class, what an initializer
//! or an expression body calls), and the extension functions and properties
//! that add members from outside. What the syntax cannot settle stays a
//! candidate with its reason: a call through a supertype that something
//! overrides, an overloaded name, a wildcard import that is one of several, a
//! receiver nothing types. What it settles against a declaration is rejected.
//! Compiler-grade typing is out of reach: a receiver typed by inference is
//! unresolved, never guessed.
//!
//! Swift reads through the same engine (`resolve::swift`, [`solve_swift`]): its facts
//! take Kotlin's shape, a module is the SwiftPM target a file sits in (the
//! "package": every file of a target sees the others' declarations, and an
//! `import` of a target brings its names), an `extension` adds members to the
//! type of its name from any file of the module, a `static` member is reached
//! through its type, and a member of a conforming type may run behind a call
//! through the protocol without stating `override`.
//!
//! Two projects are linked only through a declared dependency
//! (`WorkspaceModel::may_reference`); `internal` stops at the project, `private`
//! at the file.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use super::index::{Path, scope_path};
use super::jvm::{
    self, DefRec, Ent, FileRec, Flat, Found, Head, ImportRec, Projected, Super, declare_packages,
    is_extension, package_len, relation_for,
};
use super::{
    Binding, CandidateReason, Definition, Evidence, EvidenceKind, Relation, Resolution, Solved,
    UnresolvedReason, is_callable, plain_relation, unresolved,
};
use diffctx_facts::facts::{
    DefKey, DefKind, Disambig, Fact, FactsCache, FileFacts, Language, Name, Receiver, Ref, Scope,
    UseKind, Visibility, expired,
};
use diffctx_snapshot::snapshot::{AnalysisContext, Result, SideTag, WorkspaceModel};

/// A call through an untyped receiver is a candidate for at most this many
/// members; past it the list says nothing a reader could use.
const MAX_CANDIDATES: usize = 24;
/// Supertype hops followed to find an inherited member, and links of a chain of
/// values typed by one another.
const MAX_DEPTH: usize = 6;

/// The bindings of one snapshot's Kotlin and Java files, for a Kotlin cell: the
/// Kotlin definitions are its own, the Java files are read through the table of
/// `resolve::jvm`.
pub struct KotlinResolver {
    solved: Solved,
}

impl KotlinResolver {
    /// Resolves every Kotlin and Java file of `side`.
    pub fn open(ctx: &AnalysisContext, side: SideTag, cache: &FactsCache) -> Result<Self> {
        Solved::open_jvm(ctx, side, cache, Language::Kotlin).map(|solved| Self { solved })
    }
}

solved_by!(KotlinResolver);

/// The definitions of `files` and what their references land on, the Java files
/// read as the Kotlin engine reads its own.
pub(super) fn solve(
    ctx: &AnalysisContext,
    files: &[FileFacts],
    foreign: &[FileFacts],
) -> (Vec<Definition>, Vec<Binding>, bool) {
    if files.is_empty() {
        return (Vec::new(), Vec::new(), false);
    }
    let index = Index::build(files.to_vec(), foreign.to_vec(), &ctx.workspace, false);
    Engine::new(index, &ctx.workspace).run(ctx)
}

/// The definitions of the Swift `files` and what their references land on.
pub(super) fn solve_swift(
    ctx: &AnalysisContext,
    files: &[FileFacts],
) -> (Vec<Definition>, Vec<Binding>, bool) {
    if files.is_empty() {
        return (Vec::new(), Vec::new(), false);
    }
    let index = Index::build(files.to_vec(), Vec::new(), &ctx.workspace, true);
    Engine::new(index, &ctx.workspace).run(ctx)
}

// ---- the header of a definition

/// What the header text of a definition says (see the facts' conventions).
#[derive(Default, Clone, Debug)]
struct Sig {
    /// The modifiers in front of the keyword: `override`, `abstract`, `inner`...
    words: Vec<String>,
    /// The outer name of the written type of a value, or the return type.
    declared: Option<String>,
    /// `val x = Make()` or `fun f() = repo.make()`: the call that types it.
    init: Option<(Option<String>, String)>,
    /// The outer names of the supertypes a type states.
    supers: Vec<String>,
    /// The type parameters the header declares, each with the outer names of
    /// its bounds: `<T : Repo>` and `where T : Repo` alike.
    type_params: Vec<(String, Vec<String>)>,
}

impl Sig {
    fn has(&self, word: &str) -> bool {
        self.words.iter().any(|w| w == word)
    }
}

const KEYWORDS: &[&str] = &[
    "class",
    "interface",
    "object",
    "fun",
    "val",
    "var",
    "typealias",
    "constructor",
    // Swift's.
    "struct",
    "enum",
    "actor",
    "protocol",
    "extension",
    "func",
    "let",
];

impl Flat {
    fn text(&self, range: Range<usize>) -> String {
        self.chars[range.start.min(self.chars.len())..range.end.min(self.chars.len())]
            .iter()
            .collect()
    }

    /// The first top-level `needle` at or after `from`.
    fn find(&self, from: usize, needle: char) -> Option<usize> {
        (from..self.top.len()).find(|i| self.top[*i] == needle)
    }

    /// The end of the type that starts at `from`: the first top-level ` = `,
    /// ` by `, ` where ` or the end.
    fn type_end(&self, from: usize) -> usize {
        // `next` is the first non-blank at or after `at`, found once for a run
        // of blanks: a header's brackets are blanked, so its runs are long.
        let mut next = from;
        for at in from..self.top.len() {
            if self.top[at] == '=' {
                return at;
            }
            if self.top[at].is_whitespace() {
                next = next.max(at);
                while next < self.top.len() && self.top[next].is_whitespace() {
                    next += 1;
                }
                let rest = &self.top[next..];
                if rest.starts_with(&['b', 'y', ' '])
                    || rest.starts_with(&['w', 'h', 'e', 'r', 'e', ' '])
                    || rest.starts_with(&['=', ' '])
                {
                    return at;
                }
            }
        }
        self.top.len()
    }
}

/// The outer name of a written type: `a.b.List<T>?` is `List`; a function type
/// has none.
fn outer_name(written: &str) -> Option<String> {
    let mut text = written.trim();
    while let Some(rest) = text.strip_prefix("suspend ") {
        text = rest.trim_start();
    }
    if text.starts_with('(') || text.is_empty() {
        return None;
    }
    let cut = text
        .find(['<', '(', '?', ' ', '=', ',', '{'])
        .unwrap_or(text.len());
    let last = text[..cut].rsplit('.').next()?.trim_matches('`');
    (!last.is_empty()
        && last
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$'))
    .then(|| last.to_string())
}

/// Whether the token is the keyword the declaration is introduced by: Kotlin's
/// `enum class` and Swift's `class func` and `class var` have a modifier that
/// spells one.
fn is_keyword(tokens: &[(usize, usize, String)], at: usize) -> bool {
    let word = tokens[at].2.as_str();
    let next = tokens.get(at + 1).map(|(_, _, t)| t.as_str());
    match word {
        "enum" => next != Some("class"),
        "class" => !matches!(next, Some("func" | "var" | "let")),
        _ => KEYWORDS.contains(&word),
    }
}

/// The type parameters a header declares with the bounds written on them or in
/// its `where` clause. Kotlin's function list stands right after `fun`; a type's
/// and Swift's function's after the name (a `<` after a Kotlin function's
/// receiver is the receiver's own).
fn type_params(
    flat: &Flat,
    tokens: &[(usize, usize, String)],
    keyword: usize,
    kind: DefKind,
    body_end: usize,
) -> Vec<(String, Vec<String>)> {
    let mut params: Vec<(String, Vec<String>)> = Vec::new();
    let mut at = tokens[keyword].1;
    while flat.top.get(at).is_some_and(|c| c.is_whitespace()) {
        at += 1;
    }
    if !matches!(kind, DefKind::Function | DefKind::Method) || tokens[keyword].2 == "func" {
        while flat
            .top
            .get(at)
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '`'))
        {
            at += 1;
        }
    }
    if flat.top.get(at) == Some(&'<') {
        let close =
            (at + 1..flat.chars.len()).find(|i| flat.chars[*i] == '>' && flat.depth[*i] == 1);
        let end = close.unwrap_or(flat.chars.len());
        let mut part_start = at + 1;
        for i in at + 1..=end {
            if i == end || (flat.chars[i] == ',' && flat.depth[i] == 1) {
                bound_of_param(&flat.text(part_start..i), &mut params, true);
                part_start = i + 1;
            }
        }
    }
    if let Some((_, from, _)) = tokens[keyword..].iter().find(|(_, _, t)| t == "where") {
        let mut part_start = *from;
        for i in *from..=body_end.max(*from) {
            if i >= body_end || (flat.top[i] == ',') {
                bound_of_param(&flat.text(part_start..i), &mut params, false);
                part_start = i + 1;
            }
        }
    }
    params
}

/// One `T : Bound` of a parameter list or a `where` clause.
fn bound_of_param(part: &str, params: &mut Vec<(String, Vec<String>)>, declares: bool) {
    let (head, bound) = part.split_once(':').unzip();
    let head = head.unwrap_or(part);
    let Some(name) = head.split_whitespace().last().filter(|n| {
        n.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    }) else {
        return;
    };
    let bound: Vec<String> = bound
        .into_iter()
        .flat_map(|b| b.split('&').filter_map(outer_name))
        .collect();
    match params.iter_mut().find(|(n, _)| n == name) {
        Some((_, bounds)) => bounds.extend(bound),
        None if declares => params.push((name.to_string(), bound)),
        None => {}
    }
}

fn parse_sig(kind: DefKind, text: &str) -> Sig {
    let flat = Flat::new(text, jvm::KOTLIN);
    let tokens = flat.tokens();
    let Some(at) = (0..tokens.len()).find(|i| is_keyword(&tokens, *i)) else {
        return Sig::default();
    };
    let mut sig = Sig {
        words: tokens[..at]
            .iter()
            .filter(|(_, _, t)| !t.starts_with('@'))
            .map(|(_, _, t)| t.clone())
            .collect(),
        ..Sig::default()
    };
    let keyword_end = tokens[at].1;
    // The call a trailing ` = f()` states.
    let mut last_equals = None;
    for i in 1..flat.top.len().saturating_sub(1) {
        if flat.top[i] == '='
            && flat.top[i - 1] == ' '
            && flat.top[i + 1] == ' '
            && flat.depth[i] == 0
        {
            last_equals = Some(i);
        }
    }
    let mut body_end = flat.chars.len();
    if let Some(equals) = last_equals {
        let call = flat.text(equals + 2..flat.chars.len());
        if let Some(callee) = call.trim().strip_suffix("()") {
            let ident = |s: &str| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
            };
            let init = match callee.split_once('.') {
                Some((receiver, name)) if ident(receiver) && ident(name) => {
                    Some((Some(receiver.to_string()), name.to_string()))
                }
                None if ident(callee) => Some((None, callee.to_string())),
                _ => None,
            };
            if init.is_some() {
                sig.init = init;
                body_end = equals;
            }
        }
    }
    if !matches!(
        kind,
        DefKind::Property | DefKind::Variable | DefKind::Constant | DefKind::Field
    ) {
        sig.type_params = type_params(&flat, &tokens, at, kind, body_end);
    }
    match kind {
        DefKind::Property | DefKind::Variable | DefKind::Constant | DefKind::Field => {
            if let Some(colon) = flat.find(keyword_end, ':').filter(|c| *c < body_end) {
                let end = flat.type_end(colon + 1).min(body_end);
                sig.declared = outer_name(&flat.text(colon + 1..end));
            }
        }
        DefKind::Function | DefKind::Method => {
            if let Some(open) = flat.find(keyword_end, '(') {
                let close = (open + 1..flat.chars.len())
                    .find(|i| flat.chars[*i] == ')' && flat.depth[*i] == 1);
                if let Some(close) = close {
                    let rest = flat.text(close + 1..body_end);
                    if rest.trim_start().starts_with(':') {
                        let colon = close + 1 + rest.find(':').unwrap_or(0);
                        let end = flat.type_end(colon + 1).min(body_end);
                        sig.declared = outer_name(&flat.text(colon + 1..end));
                    } else if let Some(arrow) = rest.find("->") {
                        // Swift: `func f(…) async throws -> Track`.
                        let from = close + 1 + rest[..arrow].chars().count() + 2;
                        let end = flat.type_end(from).min(body_end);
                        sig.declared = outer_name(&flat.text(from..end));
                    }
                }
            }
        }
        DefKind::Class
        | DefKind::Interface
        | DefKind::Object
        | DefKind::Enum
        | DefKind::Struct
        | DefKind::Trait => {
            if let Some(colon) = flat.find(keyword_end, ':') {
                let end = flat.type_end(colon + 1).min(body_end);
                let mut part_start = colon + 1;
                for i in colon + 1..=end {
                    if i == end || flat.top[i] == ',' {
                        if let Some(name) = outer_name(&flat.text(part_start..i)) {
                            sig.supers.push(name);
                        }
                        part_start = i + 1;
                    }
                }
            }
        }
        _ => {}
    }
    sig
}

// ---- the index

#[derive(Default)]
struct Index {
    files: Vec<FileRec>,
    defs: Vec<DefRec<Sig>>,
    /// Every type, by name.
    types: HashMap<Name, Vec<usize>>,
    /// The declarations of a package, by package and name.
    tops: HashMap<(String, Name), Vec<usize>>,
    /// The packages declared, and every prefix of one.
    packages: HashSet<String>,
    /// Extensions by name.
    extensions: HashMap<Name, Vec<usize>>,
    /// Members of types by name: what an untyped receiver may be.
    members: HashMap<Name, Vec<usize>>,
    /// Members that state `override`, by name. In Swift every member: a type
    /// that conforms to a protocol or inherits states no `override` for what it
    /// implements.
    overriders: HashMap<Name, Vec<usize>>,
    /// The `extension`s of a type, by its name: the definitions that add members
    /// and conformances to a type declared elsewhere in the module.
    ext_types: HashMap<Name, Vec<usize>>,
    /// The files are Swift: a module is a target, an `internal` name is the
    /// module's.
    swift: bool,
}

fn is_type(kind: DefKind) -> bool {
    matches!(
        kind,
        DefKind::Class
            | DefKind::Interface
            | DefKind::Object
            | DefKind::Enum
            | DefKind::TypeAlias
            | DefKind::Struct
            | DefKind::Trait
    )
}

fn is_value(kind: DefKind) -> bool {
    matches!(
        kind,
        DefKind::Property | DefKind::Variable | DefKind::Constant | DefKind::Field
    )
}

impl Index {
    fn build(
        files: Vec<FileFacts>,
        foreign: Vec<FileFacts>,
        workspace: &WorkspaceModel,
        swift: bool,
    ) -> Self {
        let mut index = Self {
            swift,
            ..Self::default()
        };
        for (file, defs) in jvm::read_files(files, foreign, workspace, swift, jvm::java_as_kotlin) {
            let package = file.package.clone();
            index.files.push(file);
            declare_packages(&mut index.packages, &package);
            for item in defs {
                index.add_def(item, &package);
            }
        }
        index
    }

    fn add_def(&mut self, Projected { def, key }: Projected, package: &str) {
        let sig = parse_sig(def.kind, def.signature.as_deref().unwrap_or(""));
        let id = self.defs.len();
        let at = self.files.len() - 1;
        let path = self.files[at].place(&def, id);
        let name = def.local.name.clone();
        let container_empty = def.local.container.is_empty();
        let extension = is_extension(&def);
        // A Swift `extension T` is no type of its own.
        let extends_type = extension && is_type(def.kind);
        if is_type(def.kind) && !extends_type {
            self.types.entry(name.clone()).or_default().push(id);
        }
        if container_empty && !extends_type {
            self.tops
                .entry((package.to_string(), name.clone()))
                .or_default()
                .push(id);
        }
        if extends_type {
            self.ext_types.entry(name.clone()).or_default().push(id);
        } else if extension {
            self.extensions.entry(name.clone()).or_default().push(id);
        } else if !container_empty && !is_type(def.kind) {
            self.members.entry(name.clone()).or_default().push(id);
        }
        if sig.has("override")
            || (self.swift && !container_empty && !is_type(def.kind) && !extension)
        {
            self.overriders.entry(name).or_default().push(id);
        }
        self.defs.push(DefRec {
            file: at,
            def,
            path,
            key,
            sig,
        });
    }

    path_index!();
}

// ---- the engine

/// The instances a bare name may be a member of.
enum Implicit {
    Class(usize, bool),
    Foreign(Name),
}

struct Engine<'w> {
    ix: Index,
    workspace: &'w WorkspaceModel,
    supers: RefCell<HashMap<usize, Rc<Vec<Super>>>>,
}

impl<'w> Engine<'w> {
    fn new(ix: Index, workspace: &'w WorkspaceModel) -> Self {
        Self {
            ix,
            workspace,
            supers: RefCell::default(),
        }
    }

    ground_methods!();
    jvm_engine_methods!();

    // ---- reach

    /// Why another file may not use the definition: `private` stays in its file, `internal`
    /// in its project.
    fn hidden(&self, f: usize, rec: &DefRec<Sig>) -> Option<UnresolvedReason> {
        let shared = self.ix.swift || self.ix.files[f].project == self.ix.files[rec.file].project;
        match rec.def.visibility {
            Visibility::Private => Some(UnresolvedReason::NoMember),
            Visibility::Crate if !shared => Some(UnresolvedReason::OutsideProject),
            _ => None,
        }
    }

    // ---- types

    /// The named type as the file at `scope` means it.
    fn resolve_type(&self, f: usize, scope: &[Name], name: &Name) -> Found {
        if let Some(found) = self.local_type(f, scope, name) {
            return found;
        }
        let found = self.type_in_view(f, name);
        // Swift writes a type nested in another by its outer type's name; the
        // facts keep the last name only.
        if self.ix.swift && matches!(found, Found::Nothing) {
            let nested: Vec<usize> = (self.ix.types.get(name).into_iter().flatten().copied())
                .filter(|id| {
                    let rec = &self.ix.defs[*id];
                    !rec.def.local.container.is_empty()
                        && self.ix.files[rec.file].package == self.ix.files[f].package
                })
                .collect();
            if !nested.is_empty() {
                return self.pick(f, nested, EvidenceKind::ModuleAttribute);
            }
        }
        found
    }

    /// How many of the segments of a dotted path are its package's. A Swift module is
    /// named like a type (`Shop`): what is a declared module is no type.
    fn package_len(&self, owners: &[String]) -> usize {
        if self.ix.swift && self.ix.packages.contains(&owners.join(".")) {
            owners.len()
        } else {
            package_len(owners)
        }
    }

    /// What an import names under a type: its children, and for a Java type its
    /// statics, which this reading holds in a `Companion` that Java does not
    /// spell: `import shop.Pricing.total` is the static `total` of `Pricing`.
    fn members_named(&self, holder: usize, name: &Name) -> Vec<usize> {
        let mut kids = self.children_of(holder);
        if self.ix.files[self.ix.defs[holder].file].foreign {
            let companions = kids.iter().filter(|c| {
                let rec = &self.ix.defs[**c];
                rec.def.kind == DefKind::Object && rec.def.local.name.as_str() == "Companion"
            });
            let statics: Vec<usize> = companions.flat_map(|c| self.children_of(*c)).collect();
            kids.extend(statics);
        }
        kids.retain(|c| self.ix.defs[*c].def.local.name == *name);
        kids
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "a declaration with no row of members has no members"
    )]
    fn children_of(&self, holder: usize) -> Vec<usize> {
        let rec = &self.ix.defs[holder];
        let mut kids = self.ix.files[rec.file]
            .children
            .get(&rec.path)
            .cloned()
            .unwrap_or_default();
        // What the extensions of the type, in the module's other files, add.
        if self.ix.swift {
            for ext in self
                .ix
                .ext_types
                .get(&rec.def.local.name)
                .into_iter()
                .flatten()
            {
                let ext = &self.ix.defs[*ext];
                if ext.file != rec.file
                    && ext.def.local.container == rec.def.local.container
                    && self.ix.files[ext.file].package == self.ix.files[rec.file].package
                {
                    kids.extend(
                        self.ix.files[ext.file]
                            .children
                            .get(&ext.path)
                            .into_iter()
                            .flatten()
                            .copied(),
                    );
                }
            }
        }
        kids
    }

    // ---- the supertypes

    fn supers_of(&self, class: usize) -> Rc<Vec<Super>> {
        if let Some(known) = self.supers.borrow().get(&class) {
            return Rc::clone(known);
        }
        // A cycle is cut where it closes.
        self.supers.borrow_mut().insert(class, Rc::default());
        let rec = &self.ix.defs[class];
        let scope: Path = rec.def.local.container.clone();
        let mut out = Vec::new();
        let mut inside = scope.clone();
        inside.push(rec.def.local.name.clone());
        let mut stated: Vec<(usize, &[String])> = vec![(rec.file, rec.sig.supers.as_slice())];
        // The conformances a Swift extension of the type adds, and those of the type an extension extends.
        if self.ix.swift {
            let name = &rec.def.local.name;
            let extended = self.ix.types.get(name).filter(|_| is_extension(&rec.def));
            for id in (self.ix.ext_types.get(name).into_iter().chain(extended)).flatten() {
                let ext = &self.ix.defs[*id];
                if *id != class
                    && ext.def.local.container == rec.def.local.container
                    && self.ix.files[ext.file].package == self.ix.files[rec.file].package
                {
                    stated.push((ext.file, ext.sig.supers.as_slice()));
                }
            }
        }
        for (file, names) in stated {
            for name in names {
                let name = Name::new(name.as_str());
                let found = match self.resolve_type(file, &inside, &name) {
                    Found::Defs(ids, _) => Super::Repo(ids[0]),
                    _ => Super::Foreign(name),
                };
                if !out.contains(&found) {
                    out.push(found);
                }
            }
        }
        let out = Rc::new(out);
        self.supers.borrow_mut().insert(class, Rc::clone(&out));
        out
    }

    // ---- members

    /// The members called `name` of the class, of its companion, or of what it
    /// inherits; the first level that has any. `statics` leaves out a class's
    /// own instance members.
    fn members_of(
        &self,
        class: usize,
        name: &Name,
        statics: bool,
        depth: usize,
    ) -> Option<(Vec<usize>, bool)> {
        if depth > MAX_DEPTH {
            return None;
        }
        let rec = &self.ix.defs[class];
        let kids = self.children_of(class);
        let own: Vec<usize> = kids
            .iter()
            .copied()
            .filter(|c| {
                let k = &self.ix.defs[*c];
                k.def.local.name == *name
                    && (!is_type(k.def.kind) || k.def.kind == DefKind::Object)
                    // A Swift type's own members are reached through the type
                    // when they are `static` or `class` ones.
                    && (!(self.ix.swift && statics) || k.sig.has("static") || k.sig.has("class"))
            })
            .collect();
        let singleton = rec.def.kind == DefKind::Object || self.ix.swift;
        if !own.is_empty() && (!statics || singleton) {
            return Some((own, false));
        }
        for c in &kids {
            let k = &self.ix.defs[*c];
            if k.def.kind == DefKind::Object && k.sig.has("companion") {
                if let Some(found) = self.members_of(*c, name, false, depth + 1) {
                    return Some(found);
                }
            }
        }
        if statics && !singleton {
            return None;
        }
        for s in self.supers_of(class).iter() {
            if let Super::Repo(id) = s {
                if let Some((ids, _)) = self.members_of(*id, name, statics, depth + 1) {
                    return Some((ids, true));
                }
            }
        }
        None
    }

    // ---- scope

    fn implicit(&self, f: usize, scope: &[Name]) -> Vec<Implicit> {
        let mut out: Vec<Implicit> = Vec::new();
        let mut instance = true;
        for depth in (1..=scope.len()).rev() {
            let Some(id) = self.ix.owner(f, &scope[..depth]) else {
                continue;
            };
            let rec = &self.ix.defs[id];
            if let Some(Disambig::ImplOf(receiver)) = &rec.def.local.disambig {
                let name = Name::new(receiver.as_str());
                match self.resolve_type(f, &scope[..depth - 1], &name) {
                    Found::Defs(ids, _) => out.push(Implicit::Class(ids[0], true)),
                    _ => out.push(Implicit::Foreign(name)),
                }
                continue;
            }
            if matches!(
                rec.def.kind,
                DefKind::Class
                    | DefKind::Interface
                    | DefKind::Enum
                    | DefKind::Object
                    | DefKind::Struct
            ) {
                let singleton = rec.def.kind == DefKind::Object;
                out.push(Implicit::Class(id, instance || singleton));
                instance = instance && rec.sig.has("inner");
            }
        }
        out
    }

    // ---- values and their types

    /// The type of a definition that holds a value: the written one, or what its
    /// initializer calls.
    fn value_type(&self, id: usize, depth: usize) -> Ent {
        if depth > MAX_DEPTH {
            return Ent::Unknown;
        }
        let rec = &self.ix.defs[id];
        let mut scope = rec.def.local.container.clone();
        if is_extension(&rec.def) {
            scope.pop();
        }
        if let Some(written) = &rec.sig.declared {
            return self.bound_ent(rec.file, &scope, Some(id), &Name::new(written.as_str()));
        }
        match &rec.sig.init {
            Some((receiver, callee)) => {
                let mut chain: Vec<Name> = receiver.iter().map(|r| Name::new(r.as_str())).collect();
                chain.push(Name::new(callee.as_str()));
                self.call_result(rec.file, &scope, &chain, depth + 1)
            }
            None => Ent::Unknown,
        }
    }

    fn type_ent(&self, f: usize, scope: &[Name], name: &Name) -> Ent {
        match self.resolve_type(f, scope, name) {
            // Types of one name in different containers are different types.
            Found::Defs(ids, _)
                if ids.iter().any(|i| {
                    self.ix.defs[*i].def.local.container != self.ix.defs[ids[0]].def.local.container
                }) =>
            {
                Ent::Unknown
            }
            Found::Defs(ids, _) => self.alias_target(ids[0]),
            Found::Blocked(_) => Ent::Outside,
            Found::Nothing if self.declared_type(name) => Ent::Unknown,
            _ => Ent::Foreign(name.clone()),
        }
    }

    /// An alias stands for what it aliases when that is a type of the repository.
    fn alias_target(&self, id: usize) -> Ent {
        Ent::Instance(id)
    }

    /// The value a call makes: an instance of the class it constructs, or what
    /// the function it calls returns.
    fn call_result(&self, f: usize, scope: &[Name], chain: &[Name], depth: usize) -> Ent {
        if depth > MAX_DEPTH {
            return Ent::Unknown;
        }
        let Some((callee, before)) = chain.split_last() else {
            return Ent::Unknown;
        };
        if before.is_empty() {
            if let Found::Defs(ids, _) = self.resolve_type(f, scope, callee) {
                return Ent::Instance(ids[0]);
            }
            for implicit in self.implicit(f, scope) {
                if let Implicit::Class(class, _) = implicit {
                    if let Some((ids, _)) = self.members_of(class, callee, false, 0) {
                        if let Some(fun) =
                            ids.iter().find(|i| is_callable(self.ix.defs[**i].def.kind))
                        {
                            return self.value_type(*fun, depth);
                        }
                    }
                }
            }
            return match self.top_level(f, callee, is_callable) {
                Found::Defs(ids, _) => self.value_type(ids[0], depth),
                Found::External => Ent::External,
                _ if callee.as_str().starts_with(char::is_uppercase)
                    && !self.declared_type(callee) =>
                {
                    Ent::Foreign(callee.clone())
                }
                _ => Ent::Unknown,
            };
        }
        match &self.chain(f, scope, before, depth + 1) {
            Ent::Instance(class) | Ent::Type(class) => {
                match self.members_of(*class, callee, false, 0) {
                    Some((ids, _)) => ids
                        .iter()
                        .find(|i| is_callable(self.ix.defs[**i].def.kind))
                        .map_or(Ent::Unknown, |fun| self.value_type(*fun, depth)),
                    None => Ent::Unknown,
                }
            }
            _ => Ent::Unknown,
        }
    }

    /// What the first name of a chain stands for.
    fn head_entity(&self, f: usize, scope: &[Name], name: &Name, depth: usize) -> Ent {
        if self.ix.swift && name.as_str() == "Self" {
            match self.implicit(f, scope).into_iter().next() {
                Some(Implicit::Class(class, _)) => return Ent::Type(class),
                Some(Implicit::Foreign(own)) => return Ent::Foreign(own),
                None => {}
            }
        }
        for implicit in self.implicit(f, scope) {
            if let Implicit::Class(class, instance) = implicit {
                if let Some((ids, _)) = self.members_of(class, name, !instance, 0) {
                    if let Some(id) = ids.iter().find(|i| {
                        let k = self.ix.defs[**i].def.kind;
                        is_value(k) || k == DefKind::Object
                    }) {
                        return self.entity_of_member(*id, depth);
                    }
                }
            }
        }
        if let Found::Defs(ids, _) = self.top_level(f, name, is_value) {
            return self.value_type(ids[0], depth);
        }
        if let Some(found) = self.type_or_package(f, scope, name) {
            return found;
        }
        let text = name.as_str();
        if self.ix.swift && text.starts_with(char::is_uppercase) {
            // A type the repository may extend (`extension Int`).
            Ent::Foreign(name.clone())
        } else if text.starts_with(char::is_uppercase) && !self.declared_type(name) {
            Ent::External
        } else {
            Ent::Unknown
        }
    }

    /// A name no import and no package in reach binds is a library's only while the
    /// repository declares no type of it: one that does is a file whose package
    /// clause or imports do not reach it, and what it names is unknown. Swift reaches
    /// a module's types without a clause: its own rules stay.
    fn declared_type(&self, name: &Name) -> bool {
        !self.ix.swift && self.ix.types.contains_key(name)
    }

    fn entity_of_member(&self, id: usize, depth: usize) -> Ent {
        if self.ix.defs[id].def.kind == DefKind::Object {
            Ent::Type(id)
        } else {
            self.value_type(id, depth)
        }
    }

    /// The next step of a chain: a property of an instance, a nested type or a
    /// member of an object, a declaration of a package.
    fn step(&self, f: usize, from: &Ent, name: &Name, depth: usize) -> Ent {
        match from {
            Ent::Instance(class) | Ent::Type(class) => {
                let statics = matches!(from, Ent::Type(_));
                if let Some((ids, _)) = self.members_of(*class, name, statics, 0) {
                    if let Some(id) = ids.first() {
                        return self.entity_of_member(*id, depth);
                    }
                }
                if statics {
                    if let Some(id) = self.nested_type(*class, name) {
                        return Ent::Type(id);
                    }
                }
                match self.extension_for(f, from, name, is_value) {
                    Some(id) => self.value_type(id, depth),
                    None => Ent::Unknown,
                }
            }
            Ent::Foreign(_) => match self.extension_for(f, from, name, is_value) {
                Some(id) => self.value_type(id, depth),
                None => Ent::Unknown,
            },
            Ent::Package(package) => {
                let dotted = format!("{package}.{name}");
                if let Some(ids) = self.ix.tops.get(&(package.clone(), name.clone())) {
                    if let Some(ty) = ids.iter().find(|i| is_type(self.ix.defs[**i].def.kind)) {
                        return Ent::Type(*ty);
                    }
                    if let Some(v) = ids.iter().find(|i| is_value(self.ix.defs[**i].def.kind)) {
                        return self.value_type(*v, depth);
                    }
                }
                if self.ix.packages.contains(&dotted) {
                    Ent::Package(dotted)
                } else {
                    Ent::Unknown
                }
            }
            Ent::Outside => Ent::Outside,
            Ent::External => Ent::External,
            Ent::Unknown => Ent::Unknown,
        }
    }

    // ---- top-level names

    /// Whether a name with no receiver before it can be the definition: an extension needs one.
    fn stands_alone(&self, id: usize) -> bool {
        !is_extension(&self.ix.defs[id].def)
    }

    // ---- extensions

    /// An extension called `name` that the file sees and whose receiver type
    /// fits the entity.
    fn extension_for(
        &self,
        f: usize,
        from: &Ent,
        name: &Name,
        wanted: fn(DefKind) -> bool,
    ) -> Option<usize> {
        if let Ent::Foreign(own) = from {
            if let Some(id) = self.extension_member(f, own, name, wanted) {
                return Some(id);
            }
        }
        let ids = self.ix.extensions.get(name)?;
        let file = &self.ix.files[f];
        ids.iter().copied().find(|id| {
            let rec = &self.ix.defs[*id];
            if !wanted(rec.def.kind) || !self.extension_visible(f, *id, file) {
                return false;
            }
            let Some(Disambig::ImplOf(receiver)) = &rec.def.local.disambig else {
                return false;
            };
            let receiver = Name::new(receiver.as_str());
            match from {
                Ent::Instance(class) | Ent::Type(class) => {
                    let wanted_type = self.resolve_type(
                        rec.file,
                        &rec.def.local.container[..rec.def.local.container.len().saturating_sub(1)],
                        &receiver,
                    );
                    match wanted_type {
                        Found::Defs(types, _) => {
                            types.iter().any(|t| self.is_subtype(*class, *t, 0))
                        }
                        _ => {
                            self.ix.defs[*class].def.local.name == receiver
                                || self.has_foreign_super(*class, &receiver, 0)
                        }
                    }
                }
                Ent::Foreign(own) => *own == receiver,
                _ => false,
            }
        })
    }

    /// The extensions `name` of an outside type that the file does not see. A
    /// call of that name on the type with no import of one in view may still be
    /// one of them, through an import the code or the reader lacks; answered as
    /// a call into outside code, it would leave them with no caller.
    fn unseen_extensions(&self, f: usize, own: &Name, name: &Name) -> Vec<usize> {
        self.ix
            .extensions
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|id| {
                let rec = &self.ix.defs[*id];
                matches!(&rec.def.local.disambig, Some(Disambig::ImplOf(receiver)) if receiver.as_str() == own.as_str())
                    && self.reach(f, *id).is_ok()
            })
            .collect()
    }

    /// A member `name` of a Swift `extension` of a type the repository does not
    /// declare (`extension Int { … }`).
    fn extension_member(
        &self,
        f: usize,
        own: &Name,
        name: &Name,
        wanted: fn(DefKind) -> bool,
    ) -> Option<usize> {
        let file = &self.ix.files[f];
        self.ix.ext_types.get(own)?.iter().find_map(|ext| {
            let ext = &self.ix.defs[*ext];
            self.ix.files[ext.file]
                .children
                .get(&ext.path)?
                .iter()
                .copied()
                .find(|c| {
                    let k = &self.ix.defs[*c];
                    k.def.local.name == *name
                        && wanted(k.def.kind)
                        && self.extension_visible(f, *c, file)
                })
        })
    }

    /// An extension is seen from its own file, its package, an import of it, or
    /// a wildcard over its package.
    fn extension_visible(&self, f: usize, id: usize, file: &FileRec) -> bool {
        let rec = &self.ix.defs[id];
        if rec.file == f || self.reach(f, id).is_err() {
            return rec.file == f;
        }
        let there = &self.ix.files[rec.file];
        if there.package == file.package {
            return true;
        }
        file.imports.iter().any(|i| {
            if i.wildcard {
                i.path.join(".") == there.package
            } else {
                i.local.as_ref() == Some(&rec.def.local.name)
                    && i.path[..i.path.len() - 1].join(".") == there.package
            }
        })
    }

    // ---- references

    /// The type called `name` nested in `class`.
    fn nested_type(&self, class: usize, name: &Name) -> Option<usize> {
        self.children_of(class).into_iter().find(|c| {
            let rec = &self.ix.defs[*c];
            is_type(rec.def.kind) && rec.def.local.name == *name
        })
    }

    fn value_use(&self, f: usize, scope: &[Name], r: &Ref) -> (Relation, Resolution) {
        match self.chain_head(f, scope, r) {
            Head::Resolved(entity, how) => self.apply(f, scope, r, entity, how),
            Head::Bare => self.bare(f, scope, r, plain_relation(r.use_kind)),
        }
    }

    /// The extension that answers a use on a receiver with no member of the name.
    fn extension_use(
        &self,
        f: usize,
        receiver: &Ent,
        r: &Ref,
        how: EvidenceKind,
    ) -> Option<(Relation, Resolution)> {
        let id = self.extension_for(f, receiver, &r.name, |_| true)?;
        let resolution = match self.reach(f, id) {
            Ok(()) => self.resolved(id, how),
            Err(reason) => unresolved(reason),
        };
        Some((
            relation_for(r.use_kind, self.ix.defs[id].def.kind),
            resolution,
        ))
    }

    /// A member of a type found for a use: overloads are a candidate each; a
    /// member something overrides, reached through the supertype, may run in the
    /// override.
    fn member_result(
        &self,
        f: usize,
        r: &Ref,
        class: usize,
        ids: &[usize],
        how: EvidenceKind,
        statics: bool,
    ) -> (Relation, Resolution) {
        let kind = self.ix.defs[ids[0]].def.kind;
        let relation = relation_for(r.use_kind, kind);
        let ids = match self.reachable(f, ids.to_vec()) {
            Ok(kept) if !kept.is_empty() => kept,
            Ok(_) => return (relation, unresolved(UnresolvedReason::NoMember)),
            Err(reason) => return (relation, unresolved(reason)),
        };
        if ids.len() > 1 && ids.iter().all(|i| is_callable(self.ix.defs[*i].def.kind)) {
            return (relation, self.candidates(&ids, CandidateReason::Overloaded));
        }
        let member = ids[0];
        if statics {
            return (relation, self.resolved(member, how));
        }
        (relation, self.through_declaration(class, member, how))
    }

    /// The members that state `override` of the member's name in a type below the
    /// one the call is made through.
    fn implementations(&self, class: usize, member: usize) -> Vec<usize> {
        let name = &self.ix.defs[member].def.local.name;
        let holder = self.holder_of(member);
        let Some(overriders) = self.ix.overriders.get(name) else {
            return Vec::new();
        };
        overriders
            .iter()
            .copied()
            .filter(|id| *id != member)
            .filter(|id| {
                let Some(owner) = self.holder_of(*id) else {
                    return false;
                };
                self.answers(member, *id)
                    && owner != class
                    && self.is_subtype(owner, class, 0)
                    && holder.is_none_or(|h| h != owner)
            })
            .collect()
    }

    // ---- bare names

    fn bare(&self, f: usize, scope: &[Name], r: &Ref, plain: Relation) -> (Relation, Resolution) {
        if let Some(found) = self.received(f, scope, r, plain) {
            return found;
        }
        if self.local_visible(f, &r.name, r.site.bytes.start) {
            return (plain, unresolved(UnresolvedReason::Local));
        }
        // The enclosing instances: their members (inherited ones too), then the
        // extensions of the receivers a function adds.
        for implicit in self.implicit(f, scope) {
            let receiver = match implicit {
                Implicit::Class(class, instance) => {
                    let how = EvidenceKind::SameScope;
                    if let Some(found) = self.member_of(f, r, class, !instance, how) {
                        return found;
                    }
                    Ent::Instance(class)
                }
                Implicit::Foreign(name) => Ent::Foreign(name),
            };
            if let Some(found) = self.extension_use(f, &receiver, r, EvidenceKind::SelfReceiver) {
                return found;
            }
        }
        self.found_use(r, plain, self.top_level(f, &r.name, |k| !is_type(k)))
            .or_else(|| self.found_use(r, plain, self.resolve_type(f, scope, &r.name)))
            .unwrap_or_else(|| {
                let outside = r.name.as_str().starts_with(char::is_uppercase);
                let reason = if outside {
                    UnresolvedReason::External
                } else {
                    UnresolvedReason::NoBinding
                };
                (plain, unresolved(reason))
            })
    }

    /// What a reference lands on given what its chain stands for before the name.
    fn apply(
        &self,
        f: usize,
        scope: &[Name],
        r: &Ref,
        entity: Ent,
        how: EvidenceKind,
    ) -> (Relation, Resolution) {
        if let Some(found) = self
            .answered(f, r, &entity, how)
            .or_else(|| self.extension_use(f, &entity, r, EvidenceKind::TypedReceiver))
        {
            return found;
        }
        let (relation, resolution) = self.unanswered(f, scope, r, &entity);
        if let (Ent::Foreign(held), Resolution::Unresolved { reason }) = (&entity, &resolution) {
            let unseen = self.unseen_extensions(f, held, &r.name);
            if *reason == UnresolvedReason::External && !unseen.is_empty() {
                return (
                    relation,
                    self.candidates(&unseen, CandidateReason::UntypedReceiver),
                );
            }
        }
        (relation, resolution)
    }

    /// The innermost class around the scope whose instance is in reach.
    fn this(&self, f: usize, scope: &[Name]) -> Option<usize> {
        let mut around = self.implicit(f, scope).into_iter();
        around.find_map(|implicit| match implicit {
            Implicit::Class(class, true) => Some(class),
            _ => None,
        })
    }

    // ---- overrides

    /// Whether a member may override, and says `override`: a Swift one answers a protocol without saying so.
    fn states_override(&self, id: usize) -> Option<bool> {
        let rec = &self.ix.defs[id];
        let said = rec.sig.has("override");
        let answers = matches!(rec.def.kind, DefKind::Method | DefKind::Property)
            && !(rec.sig.has("static") || rec.sig.has("class"));
        (said || (self.ix.swift && answers)).then_some(said)
    }

    fn answers(&self, member: usize, other: usize) -> bool {
        self.ix.defs[other].def.kind == self.ix.defs[member].def.kind
    }

    // ---- imports

    /// Whether a wildcard import's path is one the repository declares.
    fn declares(&self, path: &[String]) -> bool {
        self.ix.packages.contains(&path.join("."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swift_header_gives_its_type_parameters_with_their_bounds() {
        let function = parse_sig(
            DefKind::Function,
            "func use<T: Marker & Repo, U>(_ t: T, _ u: U) -> Int where U: Other",
        );
        assert_eq!(
            function.type_params,
            [
                (
                    "T".to_string(),
                    vec!["Marker".to_string(), "Repo".to_string()]
                ),
                ("U".to_string(), vec!["Other".to_string()]),
            ]
        );
        let kotlin = parse_sig(DefKind::Function, "fun <T : Repo> Box<T>.use(): Int");
        assert_eq!(
            kotlin.type_params,
            [("T".to_string(), vec!["Repo".to_string()])]
        );
    }

    #[test]
    fn a_class_header_gives_its_modifiers_and_supertypes() {
        let sig = parse_sig(
            DefKind::Class,
            "class Cart(private val repo: Repo, plain: Int) : Base(), Repo",
        );
        assert_eq!(sig.supers, ["Base", "Repo"]);
        assert!(sig.words.is_empty());
        let sig = parse_sig(DefKind::Enum, "enum class Color(val rgb: Int) : Paint");
        assert_eq!(sig.words, ["enum"]);
        assert_eq!(sig.supers, ["Paint"]);
        let sig = parse_sig(DefKind::Class, "class Box<T : Bound>(val v: T)");
        assert!(sig.supers.is_empty(), "a bound is no supertype: {sig:?}");
    }

    #[test]
    fn a_value_gives_its_written_type_or_the_call_that_types_it() {
        let sig = parse_sig(DefKind::Property, "private val repo: Repo");
        assert_eq!(sig.words, ["private"]);
        assert_eq!(sig.declared.as_deref(), Some("Repo"));
        let sig = parse_sig(DefKind::Property, "val default = Cart()");
        assert_eq!(sig.declared, None);
        assert_eq!(sig.init, Some((None, "Cart".to_string())));
        let sig = parse_sig(DefKind::Property, "val client = factory.build()");
        assert_eq!(
            sig.init,
            Some((Some("factory".to_string()), "build".to_string()))
        );
    }

    #[test]
    fn a_function_gives_its_return_type_past_its_parameters() {
        let sig = parse_sig(DefKind::Method, "override fun find(id: Int): String");
        assert_eq!(sig.words, ["override"]);
        assert_eq!(sig.declared.as_deref(), Some("String"));
        let sig = parse_sig(
            DefKind::Function,
            "fun <T> Box<T>.map(f: (T) -> T): List<T>",
        );
        assert_eq!(sig.declared.as_deref(), Some("List"));
        let sig = parse_sig(DefKind::Function, "fun client() = Repo()");
        assert_eq!(sig.declared, None);
        assert_eq!(sig.init, Some((None, "Repo".to_string())));
        let sig = parse_sig(DefKind::Function, "fun f(x: Int = g()) = h()");
        assert_eq!(
            sig.init,
            Some((None, "h".to_string())),
            "a default is no body"
        );
    }

    #[test]
    fn the_outer_name_of_a_written_type() {
        assert_eq!(outer_name("a.b.List<T>?").as_deref(), Some("List"));
        assert_eq!(outer_name(" String? ").as_deref(), Some("String"));
        assert_eq!(outer_name("(A) -> B"), None);
        assert_eq!(outer_name("suspend () -> Unit"), None);
    }
}
