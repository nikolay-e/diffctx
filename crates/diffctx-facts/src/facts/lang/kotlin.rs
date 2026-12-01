//! What a Kotlin file's syntax states, as the facts contract names it. The tree
//! is read by the walk the first facts layer already ships (`facts::kotlin`:
//! declarations with owners, receivers, headers and modifiers; uses with the
//! receiver they are reached through; locals with the range they shadow in);
//! this file turns that reading into the path-free [`BlobFacts`] of the 2.0
//! contract. Conventions a reader of the facts cannot recover from the types:
//!
//! - The package a file declares is an [`Import`] of kind `SideEffect` whose
//!   module is the package: Kotlin ties a package to no directory, so the name
//!   is a fact of the blob, and a file without one has none.
//! - `@file:JvmName("X")` is an [`Export`] of kind `Default` whose `local` is `X`:
//!   the class Java reads the file's top-level declarations from.
//! - `import a.b.C as D` is module `a.b`, names `[(C, Some(D))]`; `import a.b.*`
//!   is module `a.b` with `star: Star::Glob`. Whether `a.b` is a package, a
//!   class or an object is for the resolver to find out.
//! - A definition's container is its owners (outermost first); an extension
//!   `fun String.pad()` has its receiver type as the last container name and
//!   the disambiguator `ImplOf(receiver)`. Overloads take `Overload(n)` in
//!   source order, the first keeping none. A secondary constructor is a
//!   `Constructor` named like its class; a companion without a name is
//!   `Companion`. The primary constructor is the class.
//! - A definition's `signature` is its header, whitespace collapsed (modifiers,
//!   annotations, type parameters, parameters, return type, supertypes), up to
//!   the body; when no type is written and the initializer or expression body
//!   is a plain call, ` = callee()` or ` = receiver.callee()` follows it, since
//!   that call is what types the value. `decorators` are the annotations.
//! - A reference names the last segment and carries the written chain before
//!   it in `qualifier` (`a.b.f()` is `f` with `[a, b]`; `A.B` as a type is `B`
//!   with `[A]`). The receiver describes the chain's head: `Typed(T)` for a
//!   local or parameter whose written type is `T`, `CallResult([f])` or
//!   `CallResult([r, f])` for one initialized by that call, `SelfType` for
//!   `this`, `CallResult([f])` with an empty qualifier for `f().m()`,
//!   `Unknown` with an empty qualifier for any other expression, `None` for a
//!   name the resolver finds in scope, package or imports. A `::name`
//!   reference is `PassAsValue`.
//! - A local's `site` is the range it is visible in: from the end of its
//!   binding to the end of its scope.
//! - A member that states `override` has an `Override` reference to its own
//!   name, owned by itself; `@Test`-like annotations and a top-level `main`
//!   are entry points.

use std::ops::Range;

use tree_sitter::Node;

use super::jvm::{
    Leaf, MAX_ALIAS_HOPS, POLL_EVERY, TEST_ANNOTATIONS, leaves_of, shared_reader_methods,
};
use super::{LineStarts, parse_or_lose};
use crate::facts::kotlin as old;
use crate::facts::model::{HeldAs, HeldString};
use crate::facts::{
    BlobFacts, Def, DefKind, Disambig, EntryKind, EntryPoint, Export, Extractor, Fact, Import,
    ImportKind, Language, Local, LocalKey, LocalKind, ModulePath, Name, Namespace, Receiver, Ref,
    Scope, Span, Star, TypeName, UseKind, Visibility, expired, hash_text, hash_tokens,
};
use diffctx_snapshot::snapshot::RunBudget;

pub struct KotlinExtractor;

impl Extractor for KotlinExtractor {
    fn language(&self) -> Language {
        Language::Kotlin
    }

    fn extract(&self, text: &[u8], budget: &RunBudget) -> BlobFacts {
        extract(text, budget)
    }
}

fn extract(text: &[u8], budget: &RunBudget) -> BlobFacts {
    blob_of(
        Language::Kotlin,
        Dialect::Kotlin,
        text,
        budget,
        old::extract,
    )
}

/// What differs between the languages this reader serves: Swift's syntax facts
/// take Kotlin's shape (`facts::lang::swift`), and the contract's conventions
/// are the same but for the ones the types of the Swift file say.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    Kotlin,
    Swift,
}

/// The facts of one blob, from the syntax facts the language's walk makes of its tree.
pub(super) fn blob_of(
    language: Language,
    dialect: Dialect,
    text: &[u8],
    budget: &RunBudget,
    walk: impl FnOnce(Node<'_>, &[u8]) -> old::KotlinFacts,
) -> BlobFacts {
    let mut blob = BlobFacts::new(language);
    let Some(tree) = parse_or_lose(&mut blob, language, text, budget) else {
        return blob;
    };
    let root = tree.root_node();
    let read = walk(root, text);
    let mut reader = Reader::new(dialect, text, root, &read, budget);
    reader.run();
    reader.into_blob(blob, text, root)
}

/// The class a `@file:JvmName("X")` annotation names, when it is a plain name.
fn jvm_name(annotation: &str) -> Option<&str> {
    let at = annotation.find("JvmName")?;
    if annotation[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let after = annotation[at + "JvmName".len()..]
        .trim_start()
        .strip_prefix('(')?;
    let open = after.find('"')?;
    let close = after[open + 1..].find('"')?;
    let name = &after[open + 1..open + 1 + close];
    let plain = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    plain.then_some(name)
}

struct Reader<'a> {
    dialect: Dialect,
    bytes: &'a [u8],
    read: &'a old::KotlinFacts,
    budget: &'a RunBudget,
    leaves: Vec<Leaf>,
    file_annotations: Vec<Range<usize>>,
    line_starts: LineStarts,
    keys: Vec<LocalKey>,
    facts: Vec<Fact>,
    halted: bool,
    ticks: usize,
}

impl<'a> Reader<'a> {
    fn new(
        dialect: Dialect,
        bytes: &'a [u8],
        root: Node<'_>,
        read: &'a old::KotlinFacts,
        budget: &'a RunBudget,
    ) -> Self {
        let line_starts = LineStarts::new(bytes);
        let mut file_annotations = Vec::new();
        let leaves = leaves_of(
            root,
            &["line_comment", "multiline_comment", "comment"],
            |node| {
                if node.kind() == "file_annotation" {
                    file_annotations.push(node.byte_range());
                }
            },
        );
        Self {
            dialect,
            bytes,
            read,
            budget,
            leaves,
            file_annotations,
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
        self.facade();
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

    // ---- package and imports

    fn facade(&mut self) {
        if self.dialect != Dialect::Kotlin {
            return;
        }
        for range in self.file_annotations.clone() {
            let Some(name) = jvm_name(self.slice(range.clone())) else {
                continue;
            };
            self.facts.push(Fact::Export(Export::Default {
                site: self.span(range),
                local: Some(Name::new(name)),
            }));
        }
    }

    fn kind_of(&self, d: &old::Declaration) -> DefKind {
        match d.kind {
            "extension" => DefKind::Class,
            "class" if has_word(&d.signature, "enum") => DefKind::Enum,
            "class" if self.dialect == Dialect::Swift && has_word(&d.signature, "struct") => {
                DefKind::Struct
            }
            "class" => DefKind::Class,
            "interface" => DefKind::Interface,
            "object" | "companion" => DefKind::Object,
            "typealias" => DefKind::TypeAlias,
            "constructor" => DefKind::Constructor,
            "fun" if d.owners.is_empty() || d.receiver.is_some() => DefKind::Function,
            "fun" => DefKind::Method,
            "property" if d.owners.is_empty() && d.receiver.is_none() => {
                if has_word(&d.signature, "const") {
                    DefKind::Constant
                } else {
                    DefKind::Variable
                }
            }
            _ => DefKind::Property,
        }
    }

    /// The header as the reader meets it, and the call that types a value when
    /// no type is written.
    fn signature(&self, d: &old::Declaration) -> String {
        let mut text = d.signature.clone();
        if d.kind == "property" {
            // An accessor written on the same line is in the node, not in the
            // header.
            let cut = [
                " get(",
                " set(",
                " get ",
                " set ",
                " private set",
                " protected set",
                " internal set",
            ]
            .iter()
            .filter_map(|marker| text.find(marker))
            .min();
            if let Some(at) = cut {
                text.truncate(at);
            }
        }
        if d.type_name.is_none() {
            if let Some(call) = &d.init_call {
                text.push_str(" = ");
                if let Some(receiver) = &call.receiver {
                    text.push_str(receiver);
                    text.push('.');
                }
                text.push_str(&call.callee);
                text.push_str("()");
            }
        }
        text
    }

    /// Where the name is written in the header.
    fn name_span(&self, d: &old::Declaration) -> Span {
        let header = self.slice(d.header.start..d.header.end.min(self.bytes.len()));
        let limit = match d.kind {
            "fun" => (header.match_indices('(').map(|(at, _)| at))
                .find(|&at| header[..at].split_whitespace().any(|word| word == "fun"))
                .unwrap_or(header.len()),
            "property" => header.find([':', '=', '\n']).unwrap_or(header.len()),
            _ => header.len(),
        };
        let name = if d.kind == "constructor" {
            "constructor"
        } else {
            d.name.as_str()
        };
        // A parse error can leave a declaration with no name; the search below would never advance on it.
        if name.is_empty() {
            return self.span(d.header.start..d.header.start);
        }
        let mut found: Option<usize> = None;
        let mut from = 0;
        while let Some(at) = header[from..limit.max(from)].find(name) {
            let start = from + at;
            let end = start + name.len();
            let before = header[..start].chars().next_back();
            let after = header[end..].chars().next();
            let boundary = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            if boundary(before) && boundary(after) {
                found = Some(start);
                if matches!(
                    d.kind,
                    "class" | "interface" | "object" | "companion" | "typealias" | "extension"
                ) {
                    break;
                }
            }
            from = end;
        }
        let start = d.header.start + found.unwrap_or(0);
        let end = if found.is_some() {
            start + name.len()
        } else {
            start
        };
        self.span(start..end)
    }

    /// A Swift type marked `@main` is the program's entry; a method named
    /// `test…` of an `XCTestCase` is a test a runner calls.
    fn swift_entry(&self, d: &old::Declaration) -> Option<EntryKind> {
        if d.kind == "class" && d.annotations.iter().any(|a| a == "main") {
            return Some(EntryKind::Main);
        }
        let owner = d.owners.last()?;
        let xctest = self
            .read
            .supertypes_of(owner)
            .iter()
            .any(|s| s == "XCTestCase");
        (d.kind == "fun" && d.name.starts_with("test") && xctest).then_some(EntryKind::Test)
    }

    fn entry_point(&mut self, index: usize) {
        let d = &self.read.declarations[index];
        if self.dialect == Dialect::Swift {
            if let Some(kind) = self.swift_entry(d) {
                self.entry(index, kind);
                return;
            }
        }
        if d.kind != "fun" {
            return;
        }
        let kind = if d
            .annotations
            .iter()
            .any(|a| TEST_ANNOTATIONS.contains(&a.as_str()))
        {
            EntryKind::Test
        } else if d.owners.is_empty() && d.receiver.is_none() && d.name == "main" {
            EntryKind::Main
        } else {
            return;
        };
        self.entry(index, kind);
    }

    // ---- references

    fn construction(&self, _u: &old::Use) -> Option<Vec<Name>> {
        None
    }

    fn overrides(&self, d: &old::Declaration) -> bool {
        d.is_override && d.kind != "constructor"
    }

    /// Whether the name is the target of an assignment.
    fn assigned(&self, u: &old::Use) -> bool {
        let end = u.at + u.name.len();
        let rest = self.slice(end..self.bytes.len().min(end + 9));
        // A quoted name's closing backtick is no part of the name the site reads.
        let rest = rest.strip_prefix('`').unwrap_or(rest);
        let rest = rest.trim_start_matches([' ', '\t']);
        (rest.starts_with('=') && !rest.starts_with("=="))
            || ["+=", "-=", "*=", "/=", "%=", "++", "--"]
                .iter()
                .any(|op| rest.starts_with(op))
    }
}

fn visibility_of(d: &old::Declaration) -> Visibility {
    match d.effective.or(d.visibility) {
        Some(old::Visibility::Private) => Visibility::Private,
        Some(old::Visibility::Protected) => Visibility::Protected,
        Some(old::Visibility::Internal) => Visibility::Crate,
        Some(old::Visibility::Public) | None => Visibility::Public,
    }
}

pub(super) fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|w| w == word)
}
