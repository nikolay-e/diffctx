//! What a search pattern is a lookup of.

/// Keywords a definition search spells around the name: `def total`,
/// `fn total`, `class Cart`.
const DECLARATION_WORDS: &str = "def class fn func function struct enum trait impl interface type let const var pub async static export import from new self this return";

fn is_keyword(word: &str) -> bool {
    DECLARATION_WORDS.split(' ').any(|d| d == word)
}

/// The identifiers a search pattern is a search for: one per alternation
/// branch that is that name and nothing else once its regex escapes (`\b`,
/// `\(`, `\w`) and the declaration keywords before it (`def`, `pub fn`) are
/// dropped. A word inside a line of code is no lookup of it (`^from models
/// import`, #646). A qualified chain searches for its last segment —
/// `tests.direct` and `a::direct` for `direct`, not `tests` (#402) — only
/// when code alone would spell it: `AGENTS.md` names a file and
/// `limiter.limit` a call, not the symbols `md` and `limit` (#643). A test
/// module or test function is no definition a caller list answers for. A group of
/// alternatives inside a longer pattern is a shape of text, not a lookup (fj#372).
pub(super) fn pattern_names(pattern: &str) -> Vec<String> {
    if is_group_in_shape(pattern) {
        return Vec::new();
    }
    let mut names: Vec<String> = Vec::new();
    for branch in pattern.split("\\|").flat_map(|b| b.split('|')) {
        let joined = branch.replace("\\.", ".").replace("::", ".");
        let mut cleaned = String::with_capacity(joined.len());
        let mut chars = joined.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                chars.next();
                cleaned.push(' ');
            } else if c.is_alphanumeric() || c == '_' || c == '.' {
                cleaned.push(c);
            } else {
                cleaned.push(' ');
            }
        }
        let mut words = cleaned.split_whitespace().skip_while(|w| is_keyword(w));
        let (Some(chain), None) = (words.next(), words.next()) else {
            continue;
        };
        let segments: Vec<&str> = chain
            .split('.')
            .filter(|s| !s.is_empty())
            .skip_while(|s| is_keyword(s))
            .collect();
        let Some(&w) = segments.last() else {
            continue;
        };
        if (segments.len() > 1 && !diffctx_answer::impact::unanalysed::distinctive(w))
            || w.chars().count() < 2
            || w.starts_with(|c: char| c.is_ascii_digit())
            || is_keyword(w)
            || matches!(w, "test" | "tests")
            || w.starts_with("test_")
            || names.iter().any(|n| n == w)
        {
            continue;
        }
        names.push(w.to_string());
    }
    names.truncate(8);
    names
}

/// Whether the pattern holds a group of alternatives that is not the whole
/// pattern (bar anchors, whitespace and keywords), or one of several groups
/// (`(namespace|ns)[:=] ?[a-z0-9-]+`): a shape of text, none of whose
/// branches is a name. A BRE `\(a\|b\)` reads as the same group.
fn is_group_in_shape(pattern: &str) -> bool {
    let ere = match pattern.contains("\\|") {
        true => pattern
            .replace("\\(", "(")
            .replace("\\)", ")")
            .replace("\\|", "|"),
        false => pattern.to_string(),
    };
    let (mut depth, mut groups, mut escaped) = (0usize, 0, false);
    let (mut inside, mut outside) = (String::new(), String::new());
    for c in ere.chars() {
        match (c, escaped, depth) {
            ('(', false, _) => (depth, groups) = (depth + 1, groups + 1),
            (')', false, _) => depth = depth.saturating_sub(1),
            (_, _, 0) => outside.push(c),
            _ => inside.push(c),
        }
        escaped = c == '\\' && !escaped;
    }
    let bare = ["\\s+", "\\s*", "\\s", "\\b", "\\<", "\\>", "^", "$"]
        .into_iter()
        .fold(outside, |text, token| text.replace(token, " "));
    inside.contains('|') && (groups > 1 || !bare.split_whitespace().all(is_keyword))
}
