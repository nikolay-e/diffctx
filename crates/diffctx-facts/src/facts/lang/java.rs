//! What a Java file's syntax states, as the facts contract names it. The tree is
//! read by the walk the first facts layer ships for Java (`facts::java`:
//! declarations with owners, headers and modifiers; uses with the receiver they
//! are reached through; locals with the range they are visible in); this file
//! turns that reading into the path-free [`BlobFacts`] of the 2.0 contract, in
//! the conventions the Kotlin file keeps (`facts::lang::kotlin`), so the two
//! JVM languages read alike. What a reader of the facts cannot recover from the
//! types:
//!
//! - The package a file declares is an [`Import`] of kind `SideEffect` whose
//!   module is the package: Java ties a package to a directory by convention
//!   only, so the name is a fact of the blob, and a file without one has none.
//! - `import a.b.C;` is module `a.b`, names `[(C, None)]`; `import a.b.*;` is
//!   module `a.b` with `star: Star::Glob`; `import static a.b.C.m;` is module
//!   `a.b.C`, names `[(m, None)]`, and `import static a.b.C.*;` module `a.b.C`
//!   with `Star::Glob`. Whether `a.b` is a package or a class is for the
//!   resolver to find out.
//! - A definition's container is its owners (outermost first). Overloads and
//!   same-named members take `Overload(n)` in source order, the first keeping
//!   none. A constructor is a `Constructor` named like its class. An anonymous
//!   class is a `Class` named `new T` for what it instantiates, owned by the type
//!   around it. A record's components are `Field`s of the record, an enum's
//!   constants are `EnumMember`s of the enum, a `static final` field is a
//!   `Constant`; an annotation type is an `Interface`.
//! - A definition's `signature` is its header, whitespace collapsed (modifiers,
//!   annotations, type parameters, parameters, return type, `extends` and
//!   `implements`), up to the body. `decorators` are the annotations.
//! - A reference names the last segment and carries the written chain before it
//!   in `qualifier` (`a.b.f()` is `f` with `[a, b]`; `new a.B()` is `B`
//!   instantiated with `[a]`). The receiver describes the chain's head: `Typed(T)`
//!   for a local or parameter whose written type is `T`, `CallResult([f])` or
//!   `CallResult([r, f])` for one initialized by that call (`var x = new T()` is
//!   `CallResult([T])`), `SelfType` for `this`, `CallResult([f])` with an empty
//!   qualifier for `f().m()`, `Unknown` with an empty qualifier for any other
//!   expression, `None` for a name the resolver finds in scope, package or
//!   imports. `new T(..)` is an `Instantiate`; `T::m` and `x::m` are
//!   `PassAsValue`. A call inside the chain is its name with `()` after it: `a.b().f()`
//!   is `f` with `[a, b()]`.
//! - A local's `site` is the range it is visible in: from the end of its binding
//!   to the end of its scope.
//! - A method that states `@Override` has an `Override` reference to its own
//!   name, owned by itself; `@Test`-like annotations and `public static void
//!   main` are entry points.

use std::ops::Range;

use tree_sitter::Node;

use super::jvm::{
    Leaf, MAX_ALIAS_HOPS, POLL_EVERY, TEST_ANNOTATIONS, leaves_of, shared_reader_methods,
};
use super::kotlin::has_word;
use super::{LineStarts, parse_or_lose};
use crate::facts::framework::jvm::balanced;
use crate::facts::kotlin as old;
use crate::facts::model::{HeldAs, HeldString};
use crate::facts::{
    BlobFacts, Def, DefKind, Disambig, EntryKind, EntryPoint, Extractor, Fact, Import, ImportKind,
    Language, Local, LocalKey, LocalKind, ModulePath, Name, Namespace, Receiver, Ref, Scope, Span,
    Star, TypeName, UseKind, Visibility, expired, hash_text, hash_tokens,
};
use diffctx_snapshot::snapshot::RunBudget;

/// Where the parameter list opens: the first parenthesis that is no annotation's
/// (`@GetMapping("/x") void list()` opens at the one after `list`).
fn parameters_start(header: &str) -> usize {
    let mut at = 0;
    while let Some(next) = header[at..].find(['@', '(']) {
        let found = at + next;
        if header[found..].starts_with('(') {
            return found;
        }
        let name_end = header[found + 1..]
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '.')))
            .map_or(header.len(), |n| found + 1 + n);
        let after = header[name_end..].trim_start();
        at = match after.strip_prefix('(') {
            Some(open) => match balanced(open) {
                Some(end) => header.len() - open.len() + end + 1,
                None => return header.len(),
            },
            None => name_end,
        };
    }
    header.len()
}

pub struct JavaExtractor;

impl Extractor for JavaExtractor {
    fn language(&self) -> Language {
        Language::Java
    }

    fn extract(&self, text: &[u8], budget: &RunBudget) -> BlobFacts {
        extract(text, budget)
    }
}

fn extract(text: &[u8], budget: &RunBudget) -> BlobFacts {
    let mut blob = BlobFacts::new(Language::Java);
    let Some(tree) = parse_or_lose(&mut blob, Language::Java, text, budget) else {
        return blob;
    };
    let root = tree.root_node();
    let mut read = crate::facts::java::extract(root, text);
    enum_members(root, text, &mut read);
    let mut reader = Reader::new(text, root, &read, budget);
    reader.run();
    reader.into_blob(blob, text, root)
}

/// The constants of every enum, which the first walk does not declare: each is a
/// member of the enum around it, named by its identifier.
fn enum_members(root: Node<'_>, bytes: &[u8], read: &mut old::KotlinFacts) {
    let mut found: Vec<old::Declaration> = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.kind() == "enum_constant" {
            if let Some(member) = enum_member(node, bytes) {
                found.push(member);
            }
        }
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
    }
    if found.is_empty() {
        return;
    }
    read.declarations.extend(found);
    read.declarations
        .sort_by_key(|d| (d.span.start, std::cmp::Reverse(d.span.end)));
}

fn enum_member(node: Node<'_>, bytes: &[u8]) -> Option<old::Declaration> {
    let name = old::text(node.child_by_field_name("name")?, bytes)?.to_string();
    let mut owners: Vec<String> = Vec::new();
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration" => {
                if let Some(owner) = parent
                    .child_by_field_name("name")
                    .and_then(|n| old::text(n, bytes))
                {
                    owners.push(owner.to_string());
                }
            }
            "object_creation_expression" => {
                if let Some(t) = parent
                    .child_by_field_name("type")
                    .and_then(|t| old::text(t, bytes))
                {
                    owners.push(format!("new {t}"));
                }
            }
            _ => {}
        }
        current = parent.parent();
    }
    owners.reverse();
    let header_end = node
        .child_by_field_name("body")
        .map_or_else(|| node.end_byte(), |b| b.start_byte());
    Some(old::Declaration {
        type_name: owners.last().cloned(),
        name,
        kind: "constant",
        owners,
        receiver: None,
        init_call: None,
        visibility: Some(old::Visibility::Public),
        effective: Some(old::Visibility::Public),
        is_override: false,
        inner: false,
        annotations: Vec::new(),
        start_line: old::line_of(node),
        end_line: node.end_position().row as u32 + 1,
        span: node.byte_range(),
        header: node.start_byte()..header_end,
        signature: old::squash(bytes, node.start_byte()..header_end),
    })
}

struct Reader<'a> {
    bytes: &'a [u8],
    read: &'a old::KotlinFacts,
    budget: &'a RunBudget,
    leaves: Vec<Leaf>,
    line_starts: LineStarts,
    keys: Vec<LocalKey>,
    facts: Vec<Fact>,
    halted: bool,
    ticks: usize,
}

impl<'a> Reader<'a> {
    fn new(
        bytes: &'a [u8],
        root: Node<'_>,
        read: &'a old::KotlinFacts,
        budget: &'a RunBudget,
    ) -> Self {
        let line_starts = LineStarts::new(bytes);
        let leaves = leaves_of(root, &["line_comment", "block_comment"], |_| {});
        Self {
            bytes,
            read,
            budget,
            leaves,
            line_starts,
            keys: Vec::new(),
            facts: Vec::new(),
            halted: false,
            ticks: 0,
        }
    }

    shared_reader_methods!();

    fn run(&mut self) {
        self.package();
        self.imports();
        self.definitions();
        if self.halted {
            return;
        }
        self.references();
        if self.halted {
            return;
        }
        self.locals();
        self.held_strings();
        self.computed_names();
    }

    fn signature(&self, d: &old::Declaration) -> String {
        d.signature.clone()
    }

    fn kind_of(&self, d: &old::Declaration) -> DefKind {
        match d.kind {
            "class" if has_word(&d.signature, "enum") => DefKind::Enum,
            "class" => DefKind::Class,
            "interface" => DefKind::Interface,
            "constructor" => DefKind::Constructor,
            "fun" => DefKind::Method,
            "constant" => DefKind::EnumMember,
            "property" if has_word(&d.signature, "static") && has_word(&d.signature, "final") => {
                DefKind::Constant
            }
            _ => DefKind::Field,
        }
    }

    /// Where the name is written in the header: a type's after its keyword, a
    /// method's or a constructor's before the parameter list, a field's before
    /// its initializer, a separator or the end.
    fn name_span(&self, d: &old::Declaration) -> Span {
        // A parse error can leave a declaration with no name; the search below would never advance on it.
        if d.name.is_empty() {
            return self.span(d.header.start..d.header.start);
        }
        let header = self.slice(d.header.start..d.header.end.min(self.bytes.len()));
        let limit = match d.kind {
            "fun" | "constructor" => parameters_start(header),
            _ => header.len(),
        };
        let boundary =
            |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
        let mut found: Option<usize> = None;
        let mut from = 0;
        while let Some(at) = header[from..limit.max(from)].find(d.name.as_str()) {
            let start = from + at;
            let end = start + d.name.len();
            if boundary(header[..start].chars().next_back())
                && boundary(header[end..].chars().next())
            {
                match d.kind {
                    "class" | "interface" | "constant" => {
                        found = Some(start);
                        break;
                    }
                    "property" => {
                        let next = header[end..].trim_start().chars().next();
                        if next.is_none_or(|c| matches!(c, '=' | ';' | ',' | '[')) {
                            found = Some(start);
                            break;
                        }
                    }
                    _ => found = Some(start),
                }
            }
            from = end;
        }
        let start = d.header.start + found.unwrap_or(0);
        let end = if found.is_some() {
            start + d.name.len()
        } else {
            start
        };
        self.span(start..end)
    }

    fn entry_point(&mut self, index: usize) {
        let d = &self.read.declarations[index];
        if d.kind != "fun" {
            return;
        }
        let kind = if d
            .annotations
            .iter()
            .any(|a| TEST_ANNOTATIONS.contains(&a.as_str()))
        {
            EntryKind::Test
        } else if d.name == "main" && has_word(&d.signature, "static") {
            EntryKind::Main
        } else {
            return;
        };
        self.entry(index, kind);
    }

    fn overrides(&self, d: &old::Declaration) -> bool {
        d.is_override && d.kind == "fun"
    }

    /// What is written before the type `u` constructs, when it follows `new`.
    fn construction(&self, u: &old::Use) -> Option<Vec<Name>> {
        (u.kind == old::UseKind::Call && self.after_new(u.at)).then(|| self.written_qualifier(u))
    }

    /// Whether the type written at `at` follows the keyword `new`.
    fn after_new(&self, at: usize) -> bool {
        let before = &self.bytes[..at.min(self.bytes.len())];
        let trimmed = before.trim_ascii_end();
        trimmed.ends_with(b"new")
            && trimmed.len() < before.len()
            && trimmed[..trimmed.len() - 3]
                .last()
                .is_none_or(|b| !(b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$'))
    }

    /// The package or outer types written before a constructed type:
    /// `new a.b.Foo()` names `Foo` with `[a, b]`.
    fn written_qualifier(&self, u: &old::Use) -> Vec<Name> {
        let written: String = self
            .slice(u.at..(u.at + 256).min(self.bytes.len()))
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
            .collect();
        match written.strip_suffix(u.name.as_str()) {
            Some(prefix) if prefix.ends_with('.') => prefix
                .trim_end_matches('.')
                .split('.')
                .map(Name::new)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Whether the name is the target of an assignment.
    fn assigned(&self, u: &old::Use) -> bool {
        let rest = self.slice(u.at + u.name.len()..self.bytes.len().min(u.at + u.name.len() + 8));
        let rest = rest.trim_start_matches([' ', '\t']);
        (rest.starts_with('=') && !rest.starts_with("=="))
            || ["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "++", "--"]
                .iter()
                .any(|op| rest.starts_with(op))
    }
}

/// What the declaration reaches: Java's unmarked, package-private declaration is
/// the one the shared walk spells `Internal`.
fn visibility_of(d: &old::Declaration) -> Visibility {
    match d.effective.or(d.visibility) {
        Some(old::Visibility::Private) => Visibility::Private,
        Some(old::Visibility::Protected) => Visibility::Protected,
        Some(old::Visibility::Internal) => Visibility::Package,
        Some(old::Visibility::Public) | None => Visibility::Public,
    }
}
