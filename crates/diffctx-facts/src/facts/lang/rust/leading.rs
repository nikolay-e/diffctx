//! What is written before an item: the attributes that belong to its definition and the
//! doc comments that describe it. An attribute is code (a derive, a parser's argument, a
//! lint level), so the definition starts at the first one and its text covers them all; a
//! doc comment is not, and an edit to one changes nothing a caller sees.

use tree_sitter::Node;

use super::lines_of;
use crate::facts::{Hasher, Span};

/// The definition's span and text hash with its leading attributes in them. Whitespace
/// inside an attribute is layout, and a doc comment above or between them stays out of
/// the hash.
pub(super) fn with_attributes(bytes: &[u8], node: Node<'_>, text_hash: u64) -> (Span, u64) {
    let (_, last) = lines_of(node);
    let mut first = node;
    let mut hasher = Hasher::new();
    let mut current = node.prev_sibling();
    while let Some(sibling) = current {
        match sibling.kind() {
            "attribute_item" => {
                first = sibling;
                let text = &bytes[sibling.start_byte()..sibling.end_byte()];
                let squeezed: Vec<u8> = text
                    .iter()
                    .copied()
                    .filter(|b| !b.is_ascii_whitespace())
                    .collect();
                hasher.token(&squeezed);
            }
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        current = sibling.prev_sibling();
    }
    let span = Span {
        bytes: first.start_byte() as u32..node.end_byte() as u32,
        lines: (first.start_position().row as u32 + 1, last),
    };
    match hasher.finish() {
        Some(attributes) => {
            let mut both = Hasher::new();
            both.bytes(&text_hash.to_le_bytes())
                .bytes(&attributes.to_le_bytes());
            (span, both.finish().unwrap_or(text_hash))
        }
        None => (span, text_hash),
    }
}

/// The words of the doc comments, `None` for an item with none.
pub(super) fn doc_hash(docs: &[&str]) -> Option<u64> {
    let mut hasher = Hasher::new();
    for doc in docs {
        for word in doc.split_whitespace() {
            hasher.token(word.trim_start_matches('/').as_bytes());
        }
    }
    hasher.finish()
}
