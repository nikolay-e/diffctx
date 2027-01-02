//! What a language allows and its grammar does not read, spelled at the same bytes as what
//! the grammar does read: a parse of it says what the language does.

use tree_sitter::Tree;

/// `tree`; where it has an error, the parse of `source` respelled for the grammar, when that
/// reads the whole file.
pub(crate) fn or_respelled(
    ts_name: &str,
    source: &str,
    tree: Tree,
    parse: impl FnOnce(&str) -> Option<Tree>,
) -> Tree {
    if !tree.root_node().has_error() {
        return tree;
    }
    (respelled(ts_name, source).and_then(|spelled| parse(&spelled)))
        .filter(|clean| !clean.root_node().has_error())
        .unwrap_or(tree)
}

/// `None` when nothing in `source` needs another spelling.
fn respelled(ts_name: &str, source: &str) -> Option<String> {
    let mut out = source.as_bytes().to_vec();
    match ts_name {
        "javascript" | "jsx" | "tsx" | "typescript" => {
            bare_ampersands(source.as_bytes(), &mut out);
            type_star_exports(source, &mut out);
        }
        "bash" => compound_herestrings(source, &mut out),
        _ => {}
    }
    (out != source.as_bytes())
        .then(|| String::from_utf8(out).ok())
        .flatten()
}

/// JSX text may hold a bare `&`, which the grammar reads as a broken character reference
/// (`&amp;`, `&#38;`), and its recovery can misread the element around it (#531). `|` stands
/// where `&` does in text, in code and in a type.
fn bare_ampersands(bytes: &[u8], out: &mut [u8]) {
    let reference = |rest: &[u8]| {
        let body = rest.strip_prefix(b"#").unwrap_or(rest);
        let len = body
            .iter()
            .take(32)
            .position(|b| !b.is_ascii_alphanumeric())
            .unwrap_or(body.len());
        len > 0 && body.get(len) == Some(&b';')
    };
    for (at, &b) in bytes.iter().enumerate() {
        let bare = b == b'&'
            && at.checked_sub(1).is_none_or(|p| bytes[p] != b'&')
            && !matches!(bytes.get(at + 1), Some(b'&' | b'='))
            && !reference(&bytes[at + 1..]);
        if bare {
            out[at] = b'|';
        }
    }
}

/// `export type * from "./x"` names what `export * from "./x"` does (gh#1258).
fn type_star_exports(source: &str, out: &mut [u8]) {
    for (at, word) in source.match_indices("export") {
        let rest = source[at + word.len()..].trim_start();
        let star = (rest.strip_prefix("type")).is_some_and(|r| r.trim_start().starts_with('*'));
        if star {
            let at = source.len() - rest.len();
            out[at..at + "type".len()].fill(b' ');
        }
    }
}

/// `{ …; } <<<"$x"` reads its input as `{ …; } <"$x"` does (gh#1260).
fn compound_herestrings(source: &str, out: &mut [u8]) {
    for (at, _) in source.match_indices("<<<") {
        if source[..at].trim_end().ends_with(['}', ')'])
            || source[..at].trim_end().ends_with("done")
        {
            out[at + 1..at + 3].fill(b' ');
        }
    }
}
