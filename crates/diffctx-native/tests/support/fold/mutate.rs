// The edits of the fold sweep, read off the grammar. For every node kind a
// definition's text holds, one edit of a single token or character inside a node
// of that kind: the text of a literal, a name or an operator changes and the
// tree keeps its shape. What the grammar calls an extra (a comment) is no node
// of code and is only counted; whitespace is no node at all.

use std::collections::BTreeSet;
use std::ops::Range;

use tree_sitter::{Language, Node, Parser, Tree};

use crate::support::seeds::Lang;

// Whole tokens that have a counterpart of the same shape.
const SWAPS: &[(&str, &str)] = &[
    ("+", "-"),
    ("-", "+"),
    ("*", "/"),
    ("/", "*"),
    ("<", ">"),
    (">", "<"),
    ("<=", ">="),
    (">=", "<="),
    ("==", "!="),
    ("!=", "=="),
    ("===", "!=="),
    ("!==", "==="),
    ("&&", "||"),
    ("||", "&&"),
    ("and", "or"),
    ("or", "and"),
    ("&", "|"),
    ("|", "&"),
    ("+=", "-="),
    ("-=", "+="),
    ("True", "False"),
    ("False", "True"),
    ("true", "false"),
    ("false", "true"),
];

pub(crate) fn grammar(lang: Lang) -> Language {
    match lang {
        Lang::Python => Language::new(tree_sitter_python::LANGUAGE),
        Lang::TypeScript => Language::new(tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        Lang::Rust => Language::new(tree_sitter_rust::LANGUAGE),
        Lang::Kotlin => Language::new(brokk_tree_sitter_kotlin::LANGUAGE),
    }
}

// Every named, visible node type the grammar declares.
pub(crate) fn grammar_kinds(language: &Language) -> BTreeSet<String> {
    (0..language.node_kind_count())
        .filter_map(|id| u16::try_from(id).ok())
        .filter(|&id| language.node_kind_is_named(id) && language.node_kind_is_visible(id))
        .filter_map(|id| language.node_kind_for_id(id))
        .filter(|kind| *kind != "ERROR")
        .map(str::to_string)
        .collect()
}

fn parse(language: &Language, text: &str) -> Tree {
    let mut parser = Parser::new();
    parser
        .set_language(language)
        .expect("the grammar matches the tree-sitter runtime");
    parser.parse(text, None).expect("tree-sitter parses")
}

fn descend<'t>(node: Node<'t>, out: &mut Vec<Node<'t>>) {
    out.push(node);
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        descend(child, out);
    }
}

// What an edit has to keep: the nesting of the named nodes and how many there
// are. A token may become another token of its kind's place (a literal, a name,
// an operator); a statement may not become a different one.
fn shape(tree: &Tree) -> (Vec<u16>, usize) {
    let mut all = Vec::new();
    descend(tree.root_node(), &mut all);
    let named: Vec<Node> = all.into_iter().filter(|n| n.is_named()).collect();
    let inner = named
        .iter()
        .filter(|n| n.named_child_count() > 0)
        .map(|n| n.kind_id())
        .collect();
    (inner, named.len())
}

// The bytes of a node no child covers: the text a grammar keeps in a hidden token
// (the characters between a string's escapes).
fn gap_bytes(node: Node<'_>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = node.start_byte();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        out.extend(at..child.start_byte());
        at = child.end_byte();
    }
    out.extend(at..node.end_byte());
    out
}

fn flipped(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'8' | b'a'..=b'y' | b'A'..=b'Y' => Some(byte + 1),
        b'9' => Some(b'0'),
        b'z' => Some(b'a'),
        b'Z' => Some(b'A'),
        _ => None,
    }
}

// One-token replacements inside a node, then one-character ones: first in the
// bytes the node holds itself, then in its children.
fn candidates(text: &str, node: Node<'_>, name: &Range<usize>) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut subtree = Vec::new();
    descend(node, &mut subtree);
    for leaf in subtree.iter().filter(|n| n.child_count() == 0) {
        let range = leaf.byte_range();
        let token = &text[range.clone()];
        if let Some((_, other)) = SWAPS.iter().find(|(from, _)| *from == token)
            && !overlaps(&range, name)
        {
            out.push((range, (*other).to_string()));
        }
    }
    let own = gap_bytes(node);
    let rest = node.byte_range().filter(|at| !own.contains(at));
    for at in own.iter().copied().chain(rest) {
        if let Some(byte) = text.as_bytes().get(at).copied().and_then(flipped)
            && !name.contains(&at)
        {
            out.push((at..at + 1, char::from(byte).to_string()));
        }
    }
    out
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

// A definition the host names: where its text lies in the file, where its body
// starts (the rest is its head: decorators, attributes, signature), and its name.
pub(crate) struct Region {
    pub label: String,
    pub span: Range<usize>,
    pub body_from: usize,
    pub name: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Zone {
    Head,
    Body,
}

pub(crate) struct Edit {
    pub region: usize,
    pub kind: String,
    pub at: usize,
    pub removed: String,
    pub inserted: String,
    pub zone: Zone,
    pub text: String,
}

impl Edit {
    // The same edit, whatever kind of node asked for it.
    pub(crate) fn key(&self) -> (usize, usize, &str) {
        (self.at, self.removed.len(), self.inserted.as_str())
    }
}

// What a host's file holds, by region.
pub(crate) struct Sweep {
    pub edits: Vec<Edit>,
    // (region, kind) of node kinds of code in no edit could keep the tree's shape.
    pub unmutable: Vec<(usize, String)>,
    // Kinds the grammar marks as extra, with the region they stand in.
    pub extras: Vec<(usize, String)>,
    // Every named kind a region holds.
    pub hosted: BTreeSet<String>,
}

pub(crate) fn sweep(language: &Language, text: &str, regions: &[Region]) -> Sweep {
    let base = parse(language, text);
    assert!(
        !base.root_node().has_error(),
        "the host text does not parse with its grammar"
    );
    let base_shape = shape(&base);
    let mut nodes = Vec::new();
    descend(base.root_node(), &mut nodes);
    let mut out = Sweep {
        edits: Vec::new(),
        unmutable: Vec::new(),
        extras: Vec::new(),
        hosted: BTreeSet::new(),
    };
    for (index, region) in regions.iter().enumerate() {
        let mut done: BTreeSet<&str> = BTreeSet::new();
        let mut tried: BTreeSet<&str> = BTreeSet::new();
        for node in nodes
            .iter()
            .filter(|n| n.is_named() && !n.is_missing())
            .filter(|n| region.span.start <= n.start_byte() && n.end_byte() <= region.span.end)
        {
            let kind = node.kind();
            out.hosted.insert(kind.to_string());
            if node.is_extra() {
                if tried.insert(kind) {
                    done.insert(kind);
                    out.extras.push((index, kind.to_string()));
                }
                continue;
            }
            tried.insert(kind);
            if done.contains(kind) {
                continue;
            }
            for (range, with) in candidates(text, *node, &region.name) {
                let edited = format!("{}{with}{}", &text[..range.start], &text[range.end..]);
                let tree = parse(language, &edited);
                if tree.root_node().has_error() || shape(&tree) != base_shape {
                    continue;
                }
                out.edits.push(Edit {
                    region: index,
                    kind: kind.to_string(),
                    at: range.start,
                    removed: text[range.clone()].to_string(),
                    inserted: with,
                    zone: if range.start < region.body_from {
                        Zone::Head
                    } else {
                        Zone::Body
                    },
                    text: edited,
                });
                done.insert(kind);
                break;
            }
        }
        for kind in tried.difference(&done) {
            out.unmutable.push((index, (*kind).to_string()));
        }
    }
    out
}
