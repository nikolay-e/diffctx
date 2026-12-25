//! The methods the tree walkers of the language extractors write alike, once each.

use rustc_hash::FxHashMap;
use tree_sitter::Node;
use unicode_normalization::UnicodeNormalization;

use crate::facts::{Hasher, Language, hash_text};

/// The languages that compare an identifier after NFKC (Python's language reference),
/// each with the node kind that is one. A language with no row compares as written.
const NFKC_IDENTIFIERS: &[(Language, &str)] = &[(Language::Python, "identifier")];

/// The NFKC form of the identifiers of `root` that differ from it, by byte range.
/// An ASCII blob holds none, and is not walked.
pub(super) fn nfkc_identifiers(
    language: Language,
    bytes: &[u8],
    root: Node<'_>,
) -> FxHashMap<(usize, usize), String> {
    let mut folded = FxHashMap::default();
    let Some((_, kind)) = NFKC_IDENTIFIERS.iter().find(|(l, _)| *l == language) else {
        return folded;
    };
    if bytes.is_ascii() {
        return folded;
    }
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.kind() != *kind {
            let mut cursor = node.walk();
            stack.extend(node.children(&mut cursor));
            continue;
        }
        let range = (node.start_byte(), node.end_byte());
        let Ok(text) = std::str::from_utf8(&bytes[range.0..range.1]) else {
            continue;
        };
        if text.is_ascii() {
            continue;
        }
        let normal: String = text.nfkc().collect();
        if normal != text {
            folded.insert(range, normal);
        }
    }
    folded
}

/// Hash of a node's text without the members that are facts of their own.
pub(super) fn hash_outside(bytes: &[u8], node: Node<'_>, members: &[Node<'_>]) -> u64 {
    let mut cuts: Vec<(usize, usize)> = members
        .iter()
        .map(|m| (m.start_byte(), m.end_byte()))
        .collect();
    cuts.sort_unstable();
    let mut pieces: Vec<&[u8]> = Vec::new();
    let mut at = node.start_byte();
    for (from, to) in cuts {
        if from >= at {
            pieces.push(bytes[at..from].trim_ascii());
            at = to;
        }
    }
    pieces.push(bytes[at..node.end_byte()].trim_ascii());
    hash_text(&pieces.join(&b'\n'))
}

/// Whether `kind` is hashed by its text, children and all: Python keeps a string's characters
/// in a hidden token, so once an escape (`\n`, `{{`) is a child the text around it belongs to
/// no node; Kotlin's `character_literal` holds its character, or the hex digits of a `\u`
/// escape, in a hidden token between two quote leaves.
pub(super) fn is_text(kind: &str) -> bool {
    matches!(
        kind,
        "string_content" | "format_specifier" | "character_literal"
    )
}

/// Mixes a node's tree into `hash`: node kinds and leaf text, left out the comments and,
/// below the root, every node `held` names.
pub(super) fn hash_tree_into(
    bytes: &[u8],
    root: Node<'_>,
    hash: &mut Hasher,
    held: impl Fn(Node<'_>) -> bool,
) {
    let mut stack = vec![(root, false)];
    while let Some((node, closing)) = stack.pop() {
        if closing {
            hash.bytes(&[2]);
            continue;
        }
        if node.kind().ends_with("comment") || (node.id() != root.id() && held(node)) {
            continue;
        }
        if node.child_count() == 0 || is_text(node.kind()) {
            hash.bytes(&[3]).token(node.kind().as_bytes());
            let text = std::str::from_utf8(&bytes[node.start_byte()..node.end_byte()]);
            hash.token(text.unwrap_or("").as_bytes());
        } else {
            hash.bytes(&[1]).token(node.kind().as_bytes());
            stack.push((node, true));
            let mut cursor = node.walk();
            let kids: Vec<Node<'_>> = node.children(&mut cursor).collect();
            stack.extend(kids.into_iter().rev().map(|k| (k, false)));
        }
    }
}

/// [`hash_tree_into`] on a fresh hash: `0` when nothing was mixed in.
pub(super) fn hash_tree(bytes: &[u8], root: Node<'_>, held: impl Fn(Node<'_>) -> bool) -> u64 {
    let mut hash = Hasher::new();
    hash_tree_into(bytes, root, &mut hash, held);
    hash.finish().unwrap_or(0)
}

/// Whether `node` is one of the `members` a declaration's own hash leaves to them.
pub(super) fn is_member(members: &[Node<'_>], node: Node<'_>) -> bool {
    members.iter().any(|m| m.id() == node.id())
}

/// Budget polling and text slicing of a tree walker.
macro_rules! walker_methods {
    () => {
        walker_methods!(@tick);

        fn text(&self, node: Node<'_>) -> &'t str {
            let bytes: &'t [u8] = self.bytes;
            std::str::from_utf8(&bytes[node.start_byte()..node.end_byte()]).unwrap_or("")
        }
    };
    // A walker whose `folded` field is [`nfkc_identifiers`] reads a folded identifier folded.
    (folded) => {
        walker_methods!(@tick);

        fn text(&self, node: Node<'_>) -> &'t str {
            let folded: &'t rustc_hash::FxHashMap<(usize, usize), String> = self.folded;
            if let Some(text) = folded.get(&(node.start_byte(), node.end_byte())) {
                return text;
            }
            let bytes: &'t [u8] = self.bytes;
            std::str::from_utf8(&bytes[node.start_byte()..node.end_byte()]).unwrap_or("")
        }
    };
    (@tick) => {
        fn tick(&mut self) -> bool {
            if self.ticks % POLL_EVERY == 0 && expired(self.budget) {
                self.halted = true;
            }
            self.ticks += 1;
            !self.halted
        }
    };
}

/// The depth guard of a walker that recurses into expressions.
macro_rules! walker_depth {
    () => {
        fn deeper(&mut self, depth: u16) -> bool {
            if depth > MAX_DEPTH {
                self.too_deep = true;
                return false;
            }
            self.tick()
        }
    };
}

/// A reference fact of a walker.
macro_rules! walker_emit {
    () => {
        fn emit(
            &mut self,
            node: Node<'t>,
            cx: &Cx,
            receiver: Receiver,
            use_kind: UseKind,
            name: &str,
            qualifier: Vec<Name>,
        ) {
            self.facts.push(Fact::Reference(Ref {
                site: span(node),
                enclosing: cx.scope.clone(),
                receiver,
                use_kind,
                name: Name::new(name),
                qualifier,
            }));
        }
    };
}
