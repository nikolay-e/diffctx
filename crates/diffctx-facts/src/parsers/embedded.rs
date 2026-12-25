//! The program a shell command feeds an interpreter (`python - <<EOF`, `node -e`),
//! off the bash grammar: nothing else reads that code, so a name in it is only
//! found here.

use std::ops::Range;
use std::sync::Arc;

use super::code_text;

/// Whether `text` holds `name` as a whole word; `$` is a word character,
/// as in a JavaScript identifier.
pub fn names_word(text: &str, name: &str) -> bool {
    diffctx_base::types::names_word(text, name, &['$'])
}

fn children_of<'t>(node: tree_sitter::Node<'t>, kind: &str) -> Vec<tree_sitter::Node<'t>> {
    let mut cursor = node.walk();
    (node.named_children(&mut cursor))
        .filter(|child| child.kind() == kind)
        .collect()
}

/// The commands of a script that run `runtime`'s interpreter on code, a heredoc fed to it or its
/// `-c`/`-e` argument: the line and bytes of each, and that code without what only mentions a
/// name. `None` for a runtime no script hands code to, and for a script that did not parse.
pub fn embedded_commands(
    script: &str,
    runtime: &str,
) -> Option<Vec<(u32, Range<u32>, Vec<Arc<str>>)>> {
    let (interpreters, as_file): (&[&str], &str) = match runtime {
        "python" => (&["python", "pypy"], "embedded.py"),
        "js" => (&["node", "deno", "bun"], "embedded.js"),
        _ => return None,
    };
    let tree = crate::parsers::parse_tree("bash", script)?;
    let text = |n: tree_sitter::Node| n.utf8_text(script.as_bytes()).unwrap_or("");
    let mut commands = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
        if node.kind() != "command" {
            continue;
        }
        let mut cursor = node.walk();
        let words: Vec<&str> = node.named_children(&mut cursor).map(text).collect();
        if !words.iter().any(|w| {
            let base = w.rsplit('/').next().unwrap_or(w);
            interpreters.iter().any(|i| base.starts_with(i))
        }) {
            continue;
        }
        // Any `-c`/`-e`: a container runner's own `-e K=V` comes before the
        // interpreter's `-c`.
        let inline = (words.windows(2))
            .filter(|pair| matches!(pair[0], "-c" | "-e"))
            .map(|pair| pair[1].trim_matches(['\'', '"']));
        let fed = (node.parent().into_iter())
            .filter(|p| p.kind() == "redirected_statement")
            .flat_map(|p| children_of(p, "heredoc_redirect"))
            .flat_map(|r| children_of(r, "heredoc_body"))
            .map(text);
        // Only code names it: a comment or a string in the embedded program
        // does not (`# column-aligned`).
        let code: Vec<Arc<str>> = (inline.chain(fed))
            .map(|embedded| code_text(as_file, embedded))
            .collect();
        if !code.is_empty() {
            let at = |offset: usize| u32::try_from(offset).unwrap_or(u32::MAX);
            let bytes = at(node.start_byte())..at(node.end_byte());
            commands.push((at(node.start_position().row + 1), bytes, code));
        }
    }
    Some(commands)
}
