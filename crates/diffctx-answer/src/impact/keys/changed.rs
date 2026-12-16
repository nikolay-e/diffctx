//! What a diff of a config changed in it: the tokens a replaced line lost or gained,
//! and the rows of a text nobody spells back.

use rustc_hash::FxHashSet;

use super::super::{ScoredState, mentions};
use super::{assignment, quoted, read_budget, split_tokens, terms, trim_flow};
use diffctx_facts::facts::config::{Dialect, Node, Options, Value, read};

/// The terms a replaced line changed: those of the tokens one side spells and the
/// other does not, with the key each sits under. A long value keeps most of its
/// tokens through an edit, and a reader of those reads nothing new (gh#1146).
pub(in crate::impact) fn changed_terms(old: &str, new: &str) -> Vec<String> {
    let (before, after) = (leaves(old), leaves(new));
    let mut fresh: Vec<&str> = before
        .symmetric_difference(&after)
        .flat_map(|&(key, leaf)| [key, leaf])
        .collect();
    if fresh.is_empty() {
        fresh = vec![old, new];
    }
    fresh.into_iter().flat_map(terms).collect()
}

/// The tokens of a line, each with the key it sits under; a quoted list of words is
/// read word by word and a quoted sentence whole.
fn leaves(line: &str) -> FxHashSet<(&str, &str)> {
    fn collect<'a>(
        text: &'a str,
        depth: usize,
        mut key: &'a str,
        out: &mut FxHashSet<(&'a str, &'a str)>,
    ) {
        let mut last = key;
        for raw in split_tokens(text) {
            let token = trim_flow(raw);
            if raw.ends_with(':') {
                key = token;
            } else if raw == "=" {
                key = last;
            }
            last = token;
            let (head, value) = match assignment(token) {
                Some((head, value)) if quoted(value).is_some() => (head, value),
                _ => (key, token),
            };
            match quoted(value) {
                Some(inner) if depth < 2 && !mentions::is_sentence(inner) => {
                    collect(inner, depth + 1, head, out);
                }
                _ => {
                    out.insert((head, value));
                }
            }
        }
    }
    let mut out = FxHashSet::default();
    collect(line.trim().trim_start_matches("- "), 0, "", &mut out);
    out
}

/// The lines, trimmed, of the multi-line texts a YAML file holds as prose: paragraphs
/// of sentences no key or command opens. Nobody spells their words back.
pub(in crate::impact) fn prose_lines(state: &ScoredState, text: &str) -> FxHashSet<String> {
    fn walk(node: &Node, rows: &[&str], out: &mut FxHashSet<String>) {
        match &node.value {
            Value::Map(entries) => entries
                .iter()
                .filter(|e| !mentions::takes_a_command(&e.key.text))
                .for_each(|e| walk(&e.value, rows, out)),
            Value::Null => {}
            Value::Seq(items) => items.iter().for_each(|item| walk(item, rows, out)),
            Value::Scalar(_) => {
                let (first, last) = node.span.lines;
                let held = rows.get(first as usize..last as usize).unwrap_or(&[]);
                for paragraph in held.split(|row| row.trim().is_empty()) {
                    if is_prose(paragraph) {
                        out.extend(paragraph.iter().map(|row| row.trim().to_string()));
                    }
                }
            }
        }
    }
    let rows: Vec<&str> = text.lines().collect();
    let mut out = FxHashSet::default();
    let budget = read_budget(state);
    for document in &read(Dialect::Yaml, text.as_bytes(), Options::default(), &budget).documents {
        walk(document, &rows, &mut out);
    }
    out
}

/// Whether the rows of a text are sentences: no syntax of a program or a mapping, and
/// either a word that joins a sentence or a capital and a full stop around the words.
fn is_prose(rows: &[&str]) -> bool {
    let text = rows.join(" ");
    let text = text.trim();
    let words = text.split_whitespace().count();
    !text.contains(['=', '$', '{', '<', '>', '|', ';', '&'])
        && !rows
            .iter()
            .any(|row| row.trim_end().ends_with(':') || row.contains(": "))
        && (mentions::is_sentence(text)
            || (words >= 3
                && text.starts_with(char::is_uppercase)
                && text.ends_with(['.', '!', '?'])))
}
