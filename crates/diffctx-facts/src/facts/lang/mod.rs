//! The extractors the crate ships, registered by language in [`shipped`]: a
//! language file provides its extractor (the TypeScript file one per language it
//! reads, since it serves JavaScript too) and gains a line there; nothing else
//! changes when a language joins.

use std::sync::{Arc, OnceLock};

use tree_sitter::{Node, Tree};

use crate::facts::config::syntax::{self, lines_of, span};
use crate::facts::extractor::{Extractor, Registry};
use crate::facts::hash::Hasher;
use crate::facts::language::Language;
use crate::facts::{BlobFacts, Span, expired};
use diffctx_snapshot::snapshot::RunBudget;

/// Runs the tree walker `$make` makes over `$root` and records what it read in `$blob`: the
/// facts, the deadline and the depth limit (the walker's `$too_deep` field, read as written).
macro_rules! walked_by {
    ($blob:expr, $root:expr, $make:expr, $($too_deep:tt)+) => {{
        let mut walker = $make;
        walker.run($root);
        $blob.walked(
            std::mem::take(&mut walker.facts),
            walker.halted,
            walker.$($too_deep)+,
        );
    }};
}

#[macro_use]
mod walker;

pub mod c;
pub mod config;
pub mod dockerfile;
pub mod go;
pub mod helm;
pub mod html;
pub mod java;
mod jvm;
pub mod kotlin;
pub mod php;
pub mod python;
pub mod rust;
pub mod shell;
pub mod sql;
pub mod swift;
pub mod terraform;
pub mod typescript;

fn shipped() -> Vec<Arc<dyn Extractor>> {
    let mut all: Vec<Arc<dyn Extractor>> = vec![
        Arc::new(python::PythonExtractor),
        Arc::new(java::JavaExtractor),
        Arc::new(go::GoExtractor),
        Arc::new(kotlin::KotlinExtractor),
        Arc::new(rust::RustExtractor),
        Arc::new(php::PhpExtractor),
        Arc::new(c::CExtractor),
        Arc::new(c::CppExtractor),
        Arc::new(config::ConfigExtractor),
        Arc::new(helm::HelmTemplateExtractor),
        Arc::new(helm::HelmValuesExtractor),
        Arc::new(terraform::TerraformExtractor),
        Arc::new(dockerfile::DockerfileExtractor),
        Arc::new(shell::ShellExtractor),
        Arc::new(shell::UnreadShellExtractor),
        Arc::new(html::HtmlExtractor),
        Arc::new(html::AstroExtractor),
        Arc::new(swift::SwiftExtractor),
        Arc::new(sql::SqlExtractor),
    ];
    all.extend(typescript::extractors());
    all
}

/// Every extractor the crate ships.
pub fn builtin() -> Registry {
    let mut registry = Registry::new();
    for extractor in shipped() {
        registry.register(extractor);
    }
    registry
}

pub(crate) fn builtin_shared() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(builtin)
}

static DIGESTS: [OnceLock<u64>; 21] = [const { OnceLock::new() }; 21];

const fn slot(language: Language) -> usize {
    match language {
        Language::Python => 0,
        Language::JavaScript => 1,
        Language::TypeScript => 2,
        Language::Rust => 3,
        Language::Kotlin => 4,
        Language::Go => 5,
        Language::Java => 6,
        Language::Php => 7,
        Language::C => 8,
        Language::Cpp => 9,
        Language::Config => 10,
        Language::HelmTemplate => 11,
        Language::HelmValues => 12,
        Language::Terraform => 13,
        Language::Dockerfile => 14,
        Language::Shell => 15,
        Language::ShellUnread => 16,
        Language::Html => 17,
        Language::Astro => 18,
        Language::Swift => 19,
        Language::Sql => 20,
    }
}

/// A fingerprint of the grammars a language is parsed with: the ABI version, the
/// sizes of the parse tables and every node kind name. Any grammar release that
/// changes what a parse can say changes it, so a cached fact never outlives the
/// grammar it was read with. `0` for a language whose grammar this build lacks.
pub fn grammar_digest(language: Language) -> u64 {
    *DIGESTS[slot(language)].get_or_init(|| {
        let mut hasher = Hasher::new();
        hasher.token(language.name().as_bytes());
        for grammar in grammars(language) {
            hasher.token(&(grammar.abi_version() as u64).to_le_bytes());
            hasher.token(&(grammar.parse_state_count() as u64).to_le_bytes());
            hasher.token(&(grammar.field_count() as u64).to_le_bytes());
            for id in 0..grammar.node_kind_count() {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "node kind ids are u16 in the grammar ABI, so the conversion cannot fail; an unnamed kind hashes as the empty name"
                )]
                let kind = u16::try_from(id)
                    .ok()
                    .and_then(|id| grammar.node_kind_for_id(id))
                    .unwrap_or("");
                hasher.token(kind.as_bytes());
            }
        }
        hasher.finish().unwrap_or(0)
    })
}

fn grammars(language: Language) -> Vec<tree_sitter::Language> {
    let mut found: Vec<tree_sitter::Language> = Vec::new();
    // The JavaScript and TypeScript extractors share their grammars (JSX in
    // `.tsx`, plain script in `.ts`), so either is outdated when one is.
    if matches!(
        language,
        Language::JavaScript | Language::TypeScript | Language::Html | Language::Astro
    ) {
        #[cfg(feature = "tree-sitter-javascript")]
        found.push(tree_sitter::Language::new(tree_sitter_javascript::LANGUAGE));
        #[cfg(feature = "tree-sitter-typescript")]
        {
            found.push(tree_sitter::Language::new(
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
            ));
            found.push(tree_sitter::Language::new(
                tree_sitter_typescript::LANGUAGE_TSX,
            ));
        }
        return found;
    }
    match language {
        #[cfg(feature = "tree-sitter-python")]
        Language::Python => found.push(tree_sitter::Language::new(tree_sitter_python::LANGUAGE)),
        #[cfg(feature = "tree-sitter-rust")]
        Language::Rust => found.push(tree_sitter::Language::new(tree_sitter_rust::LANGUAGE)),
        #[cfg(feature = "brokk-tree-sitter-kotlin")]
        Language::Kotlin => found.push(tree_sitter::Language::new(
            brokk_tree_sitter_kotlin::LANGUAGE,
        )),
        #[cfg(feature = "tree-sitter-go")]
        Language::Go => found.push(tree_sitter::Language::new(tree_sitter_go::LANGUAGE)),
        #[cfg(feature = "tree-sitter-java")]
        Language::Java => found.push(tree_sitter::Language::new(tree_sitter_java::LANGUAGE)),
        #[cfg(feature = "tree-sitter-cpp")]
        Language::Cpp => found.push(tree_sitter::Language::new(tree_sitter_cpp::LANGUAGE)),
        #[cfg(feature = "tree-sitter-c")]
        Language::C => found.push(tree_sitter::Language::new(tree_sitter_c::LANGUAGE)),
        #[cfg(feature = "tree-sitter-php")]
        Language::Php => found.push(tree_sitter::Language::new(tree_sitter_php::LANGUAGE_PHP)),
        #[cfg(feature = "tree-sitter-swift")]
        Language::Swift => found.push(tree_sitter::Language::new(tree_sitter_swift::LANGUAGE)),
        #[cfg(feature = "tree-sitter-bash")]
        Language::Shell => found.push(tree_sitter::Language::new(tree_sitter_bash::LANGUAGE)),
        #[cfg(feature = "tree-sitter-yaml")]
        Language::Config | Language::HelmTemplate | Language::HelmValues => {
            found.push(tree_sitter::Language::new(tree_sitter_yaml::LANGUAGE));
        }
        #[cfg(feature = "tree-sitter-hcl")]
        Language::Terraform => found.push(tree_sitter::Language::new(tree_sitter_hcl::LANGUAGE)),
        _ => {}
    }
    found
}

fn parse_tree(language: Language, text: &[u8], budget: &RunBudget) -> Option<Tree> {
    syntax::parse(&grammars(language).pop()?, text, budget)
}

/// The hash of a doc comment's words, comment markers trimmed: equal docs hash alike.
pub(super) fn doc_hash(doc: Option<&str>) -> Option<u64> {
    let mut hasher = Hasher::new();
    for word in doc?.split_whitespace() {
        hasher.token(word.trim_matches(|c| c == '/' || c == '*').as_bytes());
    }
    hasher.finish()
}

/// The tree of the text; when there is none, the loss it names is the blob's: the deadline or
/// an unsupported text.
fn parse_or_lose(
    blob: &mut BlobFacts,
    grammar: Language,
    text: &[u8],
    budget: &RunBudget,
) -> Option<Tree> {
    let tree = parse_tree(grammar, text, budget);
    if tree.is_none() {
        if expired(budget) {
            blob.deadline();
        } else {
            blob.unsupported();
        }
    }
    tree
}

/// What the extractors that parse a tree and walk it do around their walk: a blob that
/// is the deadline or an unsupported text, the unread lines, the walk, the lexical spans.
fn read_tree(
    language: Language,
    grammar: Language,
    text: &[u8],
    budget: &RunBudget,
    error_lines: impl FnOnce(Node) -> Vec<(u32, u32)>,
    walk: impl FnOnce(Node, &mut BlobFacts),
) -> BlobFacts {
    let mut blob = BlobFacts::new(language);
    let Some(tree) = parse_or_lose(&mut blob, grammar, text, budget) else {
        return blob;
    };
    let root = tree.root_node();
    if root.has_error() {
        blob.parse_error(error_lines(root));
    }
    walk(root, &mut blob);
    blob.record_lexical(root, text);
    blob.in_source_order();
    blob
}

/// How many ranges of unread lines a file's facts keep.
pub(crate) const ERROR_RANGES_KEPT: usize = 32;

/// Sorted ranges with the touching ones joined, the first `keep` of them.
pub(crate) fn merge_ranges(mut ranges: Vec<(u32, u32)>, keep: usize) -> Vec<(u32, u32)> {
    ranges.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (from, to) in ranges {
        match merged.last_mut() {
            Some(last) if from <= last.1 + 1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    merged.truncate(keep);
    merged
}

/// The line ranges the parse could not read, merged. An error node where the walk reads
/// items (under a node `holds` names, given whether its parent is such a place, or under
/// another such error) gives up the constructs it holds whole, which `reads` names: its
/// stray tokens stay unread, and of a construct with an error of its own the whole
/// (`whole`) or that error. An error node anywhere else (inside a body, say) is unread whole.
fn unread_lines(
    root: Node,
    holds: impl Fn(&str, bool) -> bool,
    reads: impl Fn(&str) -> bool,
    whole: bool,
) -> Vec<(u32, u32)> {
    let mut ranges = Vec::new();
    let mut stack = vec![(root, true)];
    while let Some((node, among_items)) = stack.pop() {
        let mut cursor = node.walk();
        if node.is_error() && among_items {
            if node.child_count() == 0 {
                ranges.push(lines_of(node));
            }
            for child in node.children(&mut cursor) {
                let stray = child.is_missing() || !reads(child.kind());
                if child.is_error() {
                    stack.push((child, true));
                } else if stray || whole && child.has_error() {
                    ranges.push(lines_of(child));
                } else if child.has_error() {
                    stack.push((child, true));
                }
            }
        } else if node.is_error() || node.is_missing() {
            ranges.push(lines_of(node));
        } else if node.has_error() {
            let among = holds(node.kind(), among_items);
            stack.extend(node.children(&mut cursor).map(|c| (c, among)));
        }
    }
    merge_ranges(ranges, ERROR_RANGES_KEPT)
}

/// The tokens of a language that take no space: before them, after them, and an opening
/// bracket after a word or one of the tokens beside it.
struct Hugs {
    before: &'static [&'static str],
    after: &'static [&'static str],
    opens: &'static [(&'static str, &'static [&'static str])],
}

/// Tokens of a declaration written for a reader: a space between two tokens
/// unless one hugs the other, so equal declarations print equal.
fn join_tokens(tokens: &[&str], hugs: &Hugs) -> String {
    let word_end = |s: &str| s.ends_with(|c: char| c.is_alphanumeric() || c == '_');
    let mut out = String::new();
    let mut previous: Option<&str> = None;
    for &token in tokens {
        if let Some(a) = previous {
            let opens = |(open, closers): &(&str, &[&str])| {
                *open == token && (word_end(a) || closers.contains(&a))
            };
            if !(hugs.before.contains(&token)
                || hugs.after.contains(&a)
                || hugs.opens.iter().any(opens))
            {
                out.push(' ');
            }
        }
        out.push_str(token);
        previous = Some(token);
    }
    out
}

/// Where each line of a text starts, for the readers that take spans off byte ranges.
pub(super) struct LineStarts(Vec<usize>);

impl LineStarts {
    pub(super) fn new(text: &[u8]) -> Self {
        let mut starts = vec![0];
        starts.extend(
            text.iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
                .map(|(at, _)| at + 1),
        );
        Self(starts)
    }

    fn line_at(&self, byte: usize) -> u32 {
        self.0.partition_point(|start| *start <= byte) as u32
    }

    pub(super) fn span(&self, range: std::ops::Range<usize>) -> Span {
        let first = self.line_at(range.start);
        let last = self.line_at(range.end.saturating_sub(1).max(range.start));
        Span::new(
            range.start as u32..range.end as u32,
            (first, last.max(first)),
        )
    }
}

impl std::ops::Deref for LineStarts {
    type Target = [usize];

    fn deref(&self) -> &[usize] {
        &self.0
    }
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

/// The leaves of `node` in source order: nothing under what `skip` takes, and a kind
/// `whole` takes is one leaf.
fn leaves<'t>(
    node: Node<'t>,
    skip: impl Fn(Node<'t>) -> bool,
    whole: impl Fn(&str) -> bool,
) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if skip(n) {
            continue;
        }
        if n.child_count() == 0 || whole(n.kind()) {
            out.push(n);
            continue;
        }
        let mut cursor = n.walk();
        let kids: Vec<Node<'t>> = n.children(&mut cursor).collect();
        stack.extend(kids.into_iter().rev());
    }
    out
}

/// The named children of an item container in source order, those the grammar
/// parked under an error node included: a stray token leaves the items around it
/// whole inside the error, and their attributes, docs and container are still theirs.
fn through_errors<'t>(parent: Node<'t>) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    let mut stack: Vec<Node<'t>> = children(parent).into_iter().rev().collect();
    while let Some(node) = stack.pop() {
        if node.is_error() {
            stack.extend(children(node).into_iter().rev());
        } else {
            out.push(node);
        }
    }
    out
}

/// How many definitions each key has had.
#[derive(Default)]
struct Twins(std::collections::HashMap<super::LocalKey, u16>);

impl Twins {
    fn nth(&mut self, key: &super::LocalKey) -> u16 {
        let seen = self.0.entry(key.clone()).or_insert(0);
        *seen += 1;
        *seen - 1
    }

    /// The key itself the first time, and told apart in source order after that.
    fn apart(&mut self, key: super::LocalKey) -> super::LocalKey {
        match self.nth(&key) {
            0 => key,
            nth => key.with_disambig(super::Disambig::Overload(nth)),
        }
    }
}
