//! What a config line spells that a reader of the config may spell back, as text:
//! the words and the values a diff of a config touched, found the same way on the
//! changed side and on the reader's. The reader side is the token index's
//! (`Cells::spelled_lines`); this is the vocabulary both sides agree on.

use std::path::Path;

pub(super) mod changed;

use super::ScoredState;
use super::carried::{Strings, names_in_carried_code};
use super::changes::{ByWord, OwnSpans, PatternOf, covers, opening_words, patterns};
use super::removed::noted_or_default;
use crate::decide::cells::Cells;
use diffctx_base::types::{names_word, whole_word_at};
use diffctx_facts::facts::HeldAs;
use diffctx_facts::facts::config::commands::{Command, commands};
use diffctx_snapshot::snapshot::alternation;

/// The terms of one line of a config: its key-shaped words and its value phrases.
pub(super) fn terms(line: &str) -> Vec<String> {
    changed_words(line).chain(value_phrases(line)).collect()
}

/// A value that spells more than a word: a selector, a path, an address, an
/// image. It is searched whole, so it has to be long enough, carry letters
/// and a structure of its own, and start as a value does — `{"retries": 5}`
/// is the file's own syntax, `Hello world` is prose.
pub(super) fn phrase_like(token: &str) -> bool {
    scoped_package(token)
        || token.chars().count() >= 8
            && token
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '_'))
            && token.chars().filter(|c| c.is_alphabetic()).count() >= 4
            && token.chars().any(|c| {
                matches!(
                    c,
                    '{' | '}' | '[' | ']' | '(' | ')' | '=' | '/' | ':' | '@' | '"' | '\''
                )
            })
}

/// `@scope/name`: neither half is a name a reader spells it by.
fn scoped_package(token: &str) -> bool {
    (token.strip_prefix('@').and_then(|t| t.split_once('/'))).is_some_and(|(scope, name)| {
        ![scope, name].contains(&"")
            && scope
                .chars()
                .chain(name.chars())
                .all(|c| word_char(c) || c == '-' || c == '.')
    })
}

/// Whether a search term is a value phrase and not a key word.
pub(super) fn is_phrase(term: &str) -> bool {
    term.chars()
        .any(|c| !(c.is_alphanumeric() || c == '_' || c == '-'))
}

/// The pieces of a line, split at whitespace and at a comma except where they
/// belong to the piece: inside a quoted string, and inside the brackets of
/// a selector or a call (`up{job="a", pod="b"}`) — a bracket after a word
/// character. A bracket after whitespace or another bracket is the file's own
/// flow syntax and splits like any other text. A quote opens where a value
/// starts, and a quoted key ends at its colon: `{"a":"b c"}` splits as
/// `{"a": "b c"}` does.
fn split_tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;
    let mut quote: Option<char> = None;
    let mut closed = false;
    let mut escaped = false;
    let mut brackets: Vec<bool> = Vec::new();
    let mut attached = 0usize;
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        let free = quote.is_none() && attached == 0;
        let key_colon = free && closed && c == ':';
        closed = false;
        if free && (c.is_whitespace() || c == ',' || key_colon) {
            let end = if key_colon { i + 1 } else { i };
            if let Some(s) = start.take() {
                tokens.push(&text[s..end]);
            }
            prev = None;
            continue;
        }
        start.get_or_insert(i);
        match quote {
            Some(q) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                    closed = true;
                }
            }
            None if matches!(c, '"' | '\'') && prev.is_none_or(value_starts_after) => {
                quote = Some(c);
            }
            None => match c {
                '{' | '[' | '(' => {
                    let on_word = prev.is_some_and(|p| p.is_alphanumeric() || p == '_');
                    brackets.push(on_word);
                    if on_word {
                        attached += 1;
                    }
                }
                '}' | ']' | ')' if brackets.pop() == Some(true) => {
                    attached = attached.saturating_sub(1);
                }
                _ => {}
            },
        }
        prev = Some(c);
    }
    if let Some(s) = start {
        tokens.push(&text[s..]);
    }
    tokens
}

/// Whether a quote after `prev` opens a value: after whitespace, flow syntax or
/// the separator of a key, never inside a word (`don't`).
fn value_starts_after(prev: char) -> bool {
    prev.is_whitespace() || matches!(prev, '[' | '{' | '(' | ',' | ':' | '=')
}

/// Where the quote `q` opened just before `text` closes; an escaped quote stays inside.
fn closing_quote(text: &str, q: char) -> Option<usize> {
    let mut escaped = false;
    text.char_indices().find_map(|(i, c)| {
        let end = c == q && !escaped;
        escaped = c == '\\' && !escaped;
        end.then_some(i)
    })
}

/// What `token` quotes when the quote spans it whole: `"a b"` gives `a b`,
/// `"a","b"` is two strings and gives none.
fn quoted(token: &str) -> Option<&str> {
    let q = token.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let close = 1 + closing_quote(&token[1..], q)?;
    (close == token.len() - 1).then(|| &token[1..close])
}

/// `token` without the flow syntax around it: the brackets of an enclosing
/// list or mapping, the comma after it, the colon of a key.
fn trim_flow(token: &str) -> &str {
    let mut t = token.trim_start_matches(['[', '{']);
    loop {
        let cut = t.trim_end_matches([',', ';']);
        let opens = cut.chars().filter(|c| matches!(c, '{' | '[' | '(')).count();
        let closes = cut.chars().filter(|c| matches!(c, '}' | ']' | ')')).count();
        if closes > opens && cut.ends_with(['}', ']', ')']) {
            t = &cut[..cut.len() - 1];
        } else {
            return cut.strip_suffix(':').unwrap_or(cut);
        }
    }
}

/// `key=value` or `key:"value"` with a key-shaped head. A colon before an
/// unquoted value is no separator: `app:2.14.1` is one value.
fn assignment(token: &str) -> Option<(&str, &str)> {
    let at = token.find(['=', ':'])?;
    let (head, value) = (&token[..at], &token[at + 1..]);
    let key = !head.is_empty()
        && head
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
        && (token[at..].starts_with('=') || value.starts_with(['"', '\'']));
    key.then_some((head, value))
}

/// The values a config line spells that are worth searching whole, found the
/// same way on the changed side and on the reader's: `expr: 'up{job="a"} == 0'`
/// gives `up{job="a"}`, `url=http://db:5432/app` gives `http://db:5432/app`.
pub(super) fn value_phrases(line: &str) -> Vec<String> {
    fn collect(text: &str, depth: usize, out: &mut Vec<String>) {
        let mut piped = false;
        for raw in split_tokens(text) {
            let token = trim_flow(raw);
            // `enable | default(true)`: a template's filter is its vocabulary (gh#748).
            let filter = std::mem::replace(&mut piped, raw == "|")
                && token
                    .split_once('(')
                    .is_some_and(|(name, _)| name.chars().all(word_char));
            if filter {
                continue;
            }
            let inner = quoted(token).or_else(|| assignment(token).map(|(_, value)| value));
            match inner {
                Some(inner) if depth < 2 => collect(inner, depth + 1, out),
                Some(_) => {}
                None if phrase_like(token) => out.push(token.to_string()),
                None => {}
            }
        }
    }
    let mut out = Vec::new();
    collect(line.trim().trim_start_matches("- "), 0, &mut out);
    out
}

/// Every word of a line a reader spells: the needle is what is narrow.
pub(super) fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .map(|w| w.trim_matches('-'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
}

pub(super) fn key_words(text: &str) -> impl Iterator<Item = String> + '_ {
    words(text).filter(|w| key_like(w))
}

/// The key-shaped words a changed line offers to search. A value that is
/// spelled whole (an image, a path, an address: `phrase_like`) is searched whole
/// and gives no words of its own, as `1-debian13` of `app:2.14.1-debian13` is no
/// key (#707); a quoted sentence is prose and gives none either (#700). A reader's
/// line is read for every word (`words`): it is the needle that is narrow.
fn changed_words(text: &str) -> std::vec::IntoIter<String> {
    spelled_words(text, |word| key_words(word).collect())
}

/// The words a line took out of a config that no line kept (`removed` the lines
/// it lost, `added` the lines the file now has): a renamed key or value of any length,
/// `pgdb`, `web`, `pgdb5`. The change dropped the name, so what still spells it
/// is stale; a name short or plain enough to be everyone's is searched all the
/// same, and the search gives it up when too many files spell it.
pub(super) fn dropped_words<'a>(
    removed: impl Iterator<Item = &'a str>,
    added: impl Iterator<Item = &'a str>,
) -> Vec<String> {
    let kept: rustc_hash::FxHashSet<String> = added
        .flat_map(|line| spelled_words(&without_sentences(line), plain_words))
        .collect();
    let mut dropped: Vec<String> = removed
        .flat_map(|line| spelled_words(&without_sentences(line), plain_words))
        .filter(|w| !kept.contains(w))
        .collect();
    dropped.sort();
    dropped.dedup();
    dropped
}

/// Every word of `text` an identifier-shaped reader may spell back: three
/// characters or more, a letter among them, no stopword.
fn plain_words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .map(|w| w.trim_matches('-'))
        .filter(|w| {
            w.chars().count() >= 3
                && w.chars().any(|c| c.is_ascii_alphabetic())
                && !diffctx_config::stopwords::CODE_STOPWORDS.contains(&w.to_lowercase())
        })
        .map(str::to_string)
        .collect()
}

/// The words of a config line outside its sentences and its whole-value phrases,
/// `words` choosing which of a token's words count.
fn spelled_words(text: &str, words: fn(&str) -> Vec<String>) -> std::vec::IntoIter<String> {
    fn collect(text: &str, depth: usize, out: &mut Vec<String>, words: fn(&str) -> Vec<String>) {
        for raw in split_tokens(text) {
            let token = trim_flow(raw);
            match (quoted(token), assignment(token)) {
                (Some(inner), _) => {
                    if depth < 2 {
                        collect(inner, depth + 1, out, words);
                    }
                }
                (None, Some((head, value))) if depth < 2 => {
                    out.extend(words(head));
                    collect(value, depth + 1, out, words);
                }
                _ if phrase_like(token) => {}
                _ => out.extend(words(token)),
            }
        }
    }
    let mut out = Vec::new();
    collect(&without_sentences(text), 0, &mut out, words);
    out.into_iter()
}

/// `line` with each string that is a sentence blanked out: a quoted one, and a
/// mapping's whole plain value no command key opens (fj#270).
fn without_sentences(line: &str) -> String {
    if let Some(key) = changed::key_of_a_sentence(line) {
        return format!("{key}:");
    }
    let mut out = String::with_capacity(line.len());
    let mut chars = line.char_indices();
    let mut prev = ' ';
    while let Some((at, c)) = chars.next() {
        if matches!(c, '"' | '\'') && value_starts_after(prev) {
            if let Some(close) = closing_quote(&line[at + 1..], c).map(|i| at + 1 + i) {
                if super::mentions::is_sentence(&line[at + 1..close]) {
                    while chars.next().is_some_and(|(i, _)| i < close) {}
                    out.push(' ');
                    prev = ' ';
                    continue;
                }
            }
        }
        out.push(c);
        prev = c;
    }
    out
}

/// Shaped like a key a reader spells back: joined words, a constant's
/// capitals or one long word. `Hello` and `retries` are not.
fn key_like(word: &str) -> bool {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 4
        || !chars.iter().any(|c| c.is_ascii_alphabetic())
        || diffctx_config::stopwords::CODE_STOPWORDS.contains(&word.to_lowercase())
    {
        return false;
    }
    let joined = (word.contains('_') || word.contains('-')) && chars.len() >= 6;
    let camel = chars
        .windows(2)
        .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
    let constant = chars
        .iter()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_');
    let long = chars.len() >= 8 && chars.iter().all(char::is_ascii_lowercase);
    joined || camel || constant || long
}

/// Where a changed name is spelled as a literal: a string a program resolves
/// by name (`getattr(m, "compute")`, `"pkg.core:entry"`, `@MethodSource("A#m")`,
/// `init-method="init"`), a value of a config or a flag (`controller: A::show`,
/// `--target stage`, `TF_VAR_name`), a member call of a template, a name inside
/// a query string, or the head of a name a program completes at run time
/// (`"cmd_$1"`). A plain word is no key, and a plain word as a literal is the
/// whole string or the tail of a qualified one, never a word of a sentence.
/// What it finds is a candidate to name, never a binding.
#[derive(Default)]
pub(super) struct LiteralNames {
    rows: rustc_hash::FxHashMap<String, Vec<(String, u32)>>,
    /// The (name, file) rows only a PHP string that is the bare name, held where a
    /// callable is, makes: it names a function, never a member, which PHP names
    /// `Class::method` or beside its object (`[$obj, 'method']`).
    bare: rustc_hash::FxHashSet<(String, String)>,
}

pub(super) const MIN_LITERAL_NAME: usize = 4;
const MIN_CALL_NAME: usize = 2;
const SQL_VERBS: &[&str] = &[
    "select", "insert", "update", "delete", "with", "call", "merge", "refresh", "truncate",
    "grant", "revoke", "drop", "alter", "create", "copy", "vacuum", "analyze", "reindex",
    "comment", "lock", "explain",
];
/// The words after which a shell reads a command, besides a separator.
const COMMAND_WORDS: &[&str] = &["then", "do", "else", "-c"];
/// The files whose markup an inline handler (`onclick="fn(this)"`) sits in
/// although the language of the file is read without its markup.
const HANDLER_EXTENSIONS: &str = "php phtml jinja j2 jinja2 md mdx markdown";
/// The calls and commands that only write their argument out: a name they are
/// handed is printed for a reader, never resolved by the program.
const PRINTERS: &[&str] = &[
    "print", "println", "printf", "fprintf", "puts", "echo", "write", "writeln", "log", "debug",
    "info", "warn", "warning", "error", "fatal", "trace", "eprint", "eprintln", "print_r",
    "var_dump",
];
/// The calls whose string argument titles a test or a suite, or is one piece of a
/// path: a name it spells is what the title is about or a file's name, never
/// something the program resolves.
const TITLES: &[&str] = &[
    "describe", "it", "test", "suite", "context", "specify", "join",
];
/// A fixed prefix an environment variable spells a name with.
pub(super) const NAME_PREFIXES: &[&str] = &["TF_VAR_"];
const TEMPLATE_GLOBS: &[&str] = &[
    ":(glob,icase)**/*.html",
    ":(glob,icase)**/*.htm",
    ":(glob,icase)**/*.xhtml",
    ":(glob,icase)**/*.jsp",
    ":(glob,icase)**/*.ftl",
    ":(glob,icase)**/*.vm",
    ":(glob,icase)**/*.twig",
    ":(glob,icase)**/*.erb",
    ":(glob,icase)**/*.haml",
    ":(glob,icase)**/*.slim",
    ":(glob,icase)**/*.mustache",
    ":(glob,icase)**/*.hbs",
];

pub(super) fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn qualifier(c: char) -> bool {
    matches!(c, '.' | ':' | '#' | '/' | '\\')
}

fn literal_name(name: &str) -> bool {
    let letters = name.chars().count();
    // A constant in capitals (`RED`) is written in strings and configs as often as a longer name.
    (letters >= MIN_LITERAL_NAME
        || (letters == MIN_LITERAL_NAME - 1 && name.chars().all(|c| c.is_ascii_uppercase())))
        && name.chars().all(|c| word_char(c) || matches!(c, '-' | '.'))
}

/// What a search reads a name as.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// `name(` in a file no reader parses.
    Call,
    /// A name spelled as a literal in code or config.
    Literal,
    /// A name too short for the literal forms, handed as a string to a
    /// reflective accessor or used as an index key in code.
    Argument,
    /// A shell function's name in command position in a file that is no shell script.
    Command,
    /// A name an inline handler attribute of a template or a page calls, or a
    /// `>>>` doctest line of a document or a docstring uses: one search for both.
    Handler,
}

/// What opens a doctest line: its text is code a reader runs.
const DOCTEST_PROMPTS: &[&str] = &[">>>"];

/// Whether a hit's line is no reading of a name: a document (unless a handler
/// page), a path list, a comment, a lockfile or a data dump.
fn set_aside(path: &str, text: &str, documents_read: bool) -> bool {
    (super::callers::is_document(path) && !documents_read)
        || super::mentions::selects_paths(path)
        || (super::mentions::commented_in(path, text)
            && !Reading::of(path).is_some_and(|r| r.php && text.contains("@dataProvider")))
        || diffctx_base::paths::is_lockfile_path(std::path::Path::new(path))
        || matches!(
            super::callers::extension(path).as_str(),
            "lock" | "tex" | "bib" | "csv" | "tsv" | "log"
        )
}

/// Module-qualified spellings of a definition's name, from its file's path:
/// `pkg/core.py` defines `run` as `core.run`, `core:run`, `pkg.core.run` and
/// `pkg.core:run` (a package's `__init__` is the package). Never a bare name.
fn qualified_spellings(file: &str, name: &str) -> Vec<String> {
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let mut modules: Vec<&str> = stem.split('/').collect();
    if modules.last() == Some(&"__init__") {
        modules.pop();
    }
    (0..modules.len())
        .rev()
        .take_while(|&from| {
            modules[from..]
                .iter()
                .all(|m| !m.is_empty() && m.chars().all(word_char))
        })
        .flat_map(|from| {
            let module = modules[from..].join(".");
            [format!("{module}.{name}"), format!("{module}:{name}")]
        })
        .collect()
}

/// The qualified spellings of the (file, name) definitions, each with its definition:
/// what the run searches for beside a known caller, announced with the other needles.
pub(super) fn qualified_spellings_of<'a>(
    defs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<(String, (&'a str, &'a str))> {
    defs.into_iter()
        .filter(|(_, name)| name.chars().all(word_char))
        .flat_map(|(file, name)| {
            qualified_spellings(file, name)
                .into_iter()
                .map(move |s| (s, (file, name)))
        })
        .collect()
}

/// Whether `text` holds `spelling` as a whole qualified path where a program
/// reads one: inside a quoted token, or anywhere in a config or a plain file. A
/// string that goes on with `(` is a call written out as text, no path.
fn spells_qualified(text: &str, spelling: &str, path: &str) -> bool {
    let reads_values = Reading::of(path).map_or(!super::callers::is_code_file(path), |r| r.values);
    let spans = quoted_spans(text);
    whole_word_at(text, spelling, &[]).any(|at| {
        let end = at + spelling.len();
        reads_values
            || spans.iter().any(|&(from, to)| {
                from <= at
                    && end <= to
                    && !text[end..to].contains(char::is_whitespace)
                    && !text[end..to].starts_with('(')
                    && !text[from..at]
                        .rsplit('=')
                        .next()
                        .is_some_and(|head| head.contains(char::is_whitespace))
            })
    })
}

/// The lines that quote one of `names` whole.
fn quoted_pattern(names: &[&str]) -> String {
    let all = alternation(names.iter().copied());
    format!(r#"["'`]({all})["'`]"#)
}

/// A name a call in an unread file can carry: `name(` is selective enough to
/// spare the length floor of the other searches.
fn call_name(name: &str) -> bool {
    name.chars().count() >= MIN_CALL_NAME && name.chars().all(word_char)
}

/// The calls whose string argument names a member, per language: where a name
/// too short to search plain is read as one.
fn accessors(language: &str) -> &'static [&'static str] {
    match language {
        "python" => &[
            "getattr",
            "hasattr",
            "setattr",
            "delattr",
            "attrgetter",
            "methodcaller",
        ],
        "go" => &["MethodByName", "FieldByName"],
        "ruby" => &["send", "public_send", "__send__", "method", "respond_to?"],
        "javascript" | "jsx" | "typescript" | "tsx" => {
            &["Reflect.get", "Reflect.apply", "Reflect.has"]
        }
        "java" | "kotlin" => &[
            "getMethod",
            "getDeclaredMethod",
            "getField",
            "getDeclaredField",
        ],
        "php" => &[
            "call_user_func",
            "call_user_func_array",
            "method_exists",
            "property_exists",
        ],
        _ => &[],
    }
}

/// Whether the quoted string opening at `from` is the key of an indexed call:
/// `obj["name"](`.
fn indexed_call(text: &str, from: usize, to: usize) -> bool {
    text[..from - 1].trim_end().ends_with('[')
        && text[to + 1..]
            .trim_start()
            .strip_prefix(']')
            .is_some_and(|rest| rest.trim_start().starts_with('('))
}

/// Whether `before` ends inside the open parenthesis of a call to `accessor`.
fn inside_call(before: &str, accessor: &str) -> bool {
    whole_word_at(before, accessor, &[]).any(|at| {
        let rest = before[at + accessor.len()..].trim_start();
        rest.strip_prefix('(').is_some_and(|args| {
            let mut depth = 0i32;
            args.chars().all(|c| {
                depth += i32::from(c == '(') - i32::from(c == ')');
                depth >= 0
            })
        })
    })
}

/// Whether `text`, a line of code in `language`, hands `name` as a string to a
/// reflective accessor or indexes a call by it.
fn reflects(text: &str, name: &str, language: &str) -> bool {
    quoted_spans(text).into_iter().any(|(from, to)| {
        &text[from..to] == name
            && (indexed_call(text, from, to)
                || accessors(language)
                    .iter()
                    .any(|accessor| inside_call(&text[..from - 1], accessor)))
    })
}

/// The heads of `name` a program can complete: each `_` from half its words on.
fn dynamic_heads(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('_')
        .skip(name.matches('_').count() / 2)
        .map(|(at, _)| &name[..=at])
        .filter(move |head| head.len() >= MIN_LITERAL_NAME && head.len() < name.len())
}

/// `[start, end)` of the quoted strings of a line, quotes excluded.
pub(super) fn quoted_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open: Option<(char, usize)> = None;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        match open {
            Some((q, from)) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == q {
                    spans.push((from, i));
                    open = None;
                }
            }
            None if matches!(c, '"' | '\'' | '`') => open = Some((c, i + 1)),
            None => {}
        }
    }
    spans
}

/// What a file's strings and values are read as: source code reads a string as
/// a callee only as an argument (`getattr(m, "f")`, `@MethodSource("A#m")`) or
/// as a qualified path in a list.
#[derive(Clone, Copy)]
struct Reading {
    /// A config or a command file: its values and flags name what they run.
    values: bool,
    /// PHP: an array value, a constant or an assignment holds a callable string,
    /// and `Class@method` is a route action.
    php: bool,
    /// Go: a `const`, a `var` or a `:=` holds a callable string, and a lookup's argument is one.
    go: bool,
    /// A JSON file: its values name what a JVM program binds them to (a Jackson
    /// or Gson enum constant), and no other language's definition.
    json: bool,
    /// A web server's config: a `/name` in it is a segment of a URL path, which
    /// reaches a program over HTTP through a route and never by a function's name.
    served: bool,
}

impl Reading {
    fn of(path: &str) -> Option<Self> {
        let code = super::callers::is_code_file(path);
        let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
        let values = matches!(
            super::callers::extension(path).as_str(),
            "yaml"
                | "yml"
                | "toml"
                | "ini"
                | "cfg"
                | "properties"
                | "conf"
                | "env"
                | "xml"
                | "mk"
                | "html"
                | "htm"
                | "svg"
                | "xhtml"
                | "jsp"
                | "ftl"
                | "vm"
                | "twig"
                | "erb"
                | "haml"
                | "slim"
        ) || !name.contains('.')
            || name.starts_with("dockerfile");
        let extension = super::callers::extension(path);
        let php = matches!(extension.as_str(), "php" | "phtml" | "inc");
        let go = extension == "go";
        let json = diffctx_graph::keytable::is_json(path);
        let served = extension == "conf"
            || ["nginx", "caddyfile", "haproxy", "httpd", "apache"]
                .iter()
                .any(|server| name.contains(server));
        (code || values || json).then_some(Self {
            values,
            php,
            go,
            json,
            served,
        })
    }
}

/// Whether the text before a string is `#define NAME`: the string is the macro's value.
fn macro_value(before: &str) -> bool {
    let mut words = before.split_whitespace();
    words.next() == Some("#define") && words.next().is_some() && words.next().is_none()
}

/// Whether the text ahead of a string ends in a call that only prints it, titles a
/// test with it or joins it into a path: `print(`, `console.log(`, `echo -n `,
/// `describe(`, `path.join(dir, `.
fn printed(before: &str) -> bool {
    let inert = |callee: &str| {
        let callee = callee
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(callee)
            .to_lowercase();
        PRINTERS.contains(&callee.as_str()) || TITLES.contains(&callee.as_str())
    };
    let before = before.trim_end();
    let opened = before.strip_suffix('(').unwrap_or(before).trim_end();
    opened
        .split_whitespace()
        .rev()
        .find(|token| !token.starts_with('-'))
        .is_some_and(inert)
        || open_call(before).is_some_and(inert)
}

/// The callee of the call still open at the end of `before`: `path.join` in
/// `path.join(os.tmpdir(), `.
fn open_call(before: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, c) in before.char_indices().rev() {
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' => {
                let head = &before[..at];
                let start = head
                    .char_indices()
                    .rev()
                    .find(|(_, c)| !(word_char(*c) || matches!(c, '.' | ':')))
                    .map_or(0, |(i, c)| i + c.len_utf8());
                return Some(&head[start..]).filter(|callee| !callee.is_empty());
            }
            '[' | '{' => return None,
            _ => {}
        }
    }
    None
}

/// Whether `before`, the text ahead of a string, ends in an argument's label
/// (`(module: `, `, type: `, `(name=`), not an assignment or a mapping key.
fn labeled(before: &str) -> bool {
    let rest = before
        .trim_end()
        .trim_end_matches([':', '='])
        .trim_end()
        .trim_end_matches(word_char)
        .trim_end();
    rest.ends_with(['(', ','])
}

/// Whether `text`, a docblock line, names `name` as a `PHPUnit` data provider:
/// `@dataProvider provide`, `@dataProvider Calc::cases`.
fn data_provider_named(text: &str, name: &str) -> bool {
    text.split_once("@dataProvider")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .is_some_and(|provider| provider.rsplit("::").next() == Some(name))
}

/// Whether the file is a Makefile or a justfile, whose recipe lines are shell
/// commands no tree reads.
fn recipe_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    matches!(name.as_str(), "makefile" | "gnumakefile" | "justfile")
        || matches!(super::callers::extension(path).as_str(), "mk" | "just")
}

fn last_word(text: &str) -> &str {
    text.rsplit(char::is_whitespace).next().unwrap_or("")
}

/// Whether `command`, the text a shell is handed, runs `name`: a word of its
/// own in command position, at the head of a line or after a separator.
fn runs_command(command: &str, name: &str) -> bool {
    command.lines().any(|line| {
        line.match_indices(name).any(|(at, _)| {
            let end = at + name.len();
            let before = line[..at].chars().next_back();
            let after = line[end..].chars().next();
            if before.is_some_and(|c| word_char(c) || matches!(c, '-' | '.' | '/' | '$' | ':'))
                || after.is_some_and(|c| {
                    !(c.is_whitespace() || matches!(c, ';' | '|' | '&' | ')' | '`' | '"' | '\''))
                })
            {
                return false;
            }
            let lead = line[..at].trim_end();
            let lead = lead
                .strip_suffix(['"', '\''])
                .map(|code| code.trim_end_matches('\\').trim_end())
                .filter(|code| last_word(code) == "-c")
                .unwrap_or(lead);
            lead.is_empty()
                || lead.ends_with([';', '|', '&', '(', '{', '`'])
                || COMMAND_WORDS.contains(&last_word(lead))
        })
    })
}

/// The shell commands the file `path` holds on `line`: a string of code in any
/// language may be handed to a shell, so each one is read as a command and only
/// ever disclosed. In a language whose tree records its strings it is the whole
/// literal that spans the line, in any layout; in one no tree reads, the quoted
/// spans of the line. A config's command values and a Dockerfile's instructions
/// come from their tree, parsed once into `parsed`; a Makefile or justfile recipe
/// is the line itself.
fn commands_at<'p>(
    state: &ScoredState,
    cells: &Cells,
    parsed: &mut rustc_hash::FxHashMap<&'p str, Vec<Command>>,
    path: &'p str,
    line: u32,
    text: &str,
) -> Vec<String> {
    if recipe_file(path) {
        return vec![text.to_string()];
    }
    if super::callers::is_code_file(path) {
        return match Strings::of(state, cells, path) {
            Some(strings) => strings.at(line),
            None => quoted_spans(text)
                .into_iter()
                .map(|(from, to)| text[from..to].to_string())
                .collect(),
        };
    }
    let held = parsed.entry(path).or_insert_with(|| {
        let source = state.run.source();
        source
            .read_to_string(&state.root_dir.join(path))
            .map_or_else(Vec::new, |source| {
                commands(path, &source, &read_budget(state))
            })
    });
    held.iter()
        .filter(|command| (command.lines.0..=command.lines.1).contains(&line))
        .map(|command| command.text.clone())
        .collect()
}

/// Whether `text` has an inline handler attribute that calls `name`:
/// `onclick="name(this)"`, `onClick={() => name(1)}`.
fn handler_calls(text: &str, name: &str) -> bool {
    text.match_indices('=').any(|(at, _)| {
        let attribute = text[..at]
            .trim_end()
            .rsplit(|c: char| !c.is_ascii_alphabetic())
            .next()
            .unwrap_or("");
        let value = text[at + 1..].trim_start();
        let close = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => quote,
            Some('{') => '}',
            _ => return false,
        };
        attribute.len() > 2
            && attribute[..2].eq_ignore_ascii_case("on")
            && value[1..]
                .split(close)
                .next()
                .is_some_and(|body| called(body, name))
    })
}

/// Whether `text` spells `name` as a literal in a file read as `reading`.
fn spells_literally(text: &str, name: &str, reading: Reading, held: &[(HeldAs, String)]) -> bool {
    let spans = quoted_spans(text);
    let sql = name.chars().any(|c| c == '_' || c.is_ascii_digit());
    text.match_indices(name).any(|(at, _)| {
        let end = at + name.len();
        let before = text[..at].chars().next_back();
        let after = text[end..].chars().next();
        let prefixed = NAME_PREFIXES.iter().any(|p| text[..at].ends_with(p));
        if reading.served && before == Some('/') {
            return false;
        }
        if (before.is_some_and(word_char) && !prefixed) || after.is_some_and(word_char) {
            return false;
        }
        if prefixed {
            return true;
        }
        if let Some(&(from, to)) = spans.iter().find(|(f, t)| *f <= at && end <= *t) {
            let inside = &text[from..to];
            // An entry point is `key = module:target`: the target is what it names.
            let head = text[from..at]
                .split_once('=')
                .filter(|(key, _)| {
                    !key.trim().is_empty() && !key.trim().contains(char::is_whitespace)
                })
                .map_or(&text[from..at], |(_, target)| target.trim_start());
            let tail = &text[end..to];
            let qualified = !head.is_empty();
            let lead = text[..from - 1].trim_end().chars().next_back();
            // A qualified path with nothing after it is a value: a list entry on
            // a line of its own, a mapping's, an assignment's. `"a.f(x)"` is prose.
            let value =
                qualified && tail.is_empty() && matches!(lead, None | Some('{' | ':' | '='));
            // A held JVM string is a bare name; `Pricing.total(items)` in one is prose.
            let held_placed = held.iter().any(|(how, held)| {
                held == inside
                    && match how {
                        HeldAs::Callable => reading.php || reading.go || !qualified,
                        HeldAs::Relation => true,
                    }
            });
            let indexed = !qualified && indexed_call(text, from, to);
            let placed = (reading.values
                || indexed
                || matches!(lead, Some('(' | ','))
                || (matches!(lead, Some(':' | '=')) && labeled(&text[..from - 1]))
                || (qualified && lead == Some('['))
                || macro_value(&text[..from - 1])
                || value
                || held_placed)
                && !printed(&text[..from - 1]);
            // `pkg.cli.main:run` names the module `main`: what follows a dotted
            // path and a single colon is its member, never the path's last element.
            let module = head.ends_with('.') && tail.starts_with(':') && !tail.starts_with("::");
            let reference = placed
                && !module
                && !head.contains(char::is_whitespace)
                && !tail.contains(char::is_whitespace)
                && (!qualified
                    || head.ends_with(qualifier)
                    || (reading.php && head.ends_with('@')))
                && (tail.is_empty() || tail.starts_with(['(', '=', ':', '[']));
            let query = sql
                && inside
                    .split_whitespace()
                    .next()
                    .is_some_and(|w| SQL_VERBS.contains(&w.to_lowercase().as_str()));
            // `"{.name}".format(user)` reads the attribute of its argument.
            let formatted = head.contains('{')
                && head.ends_with('.')
                && tail.starts_with(['}', '!', ':', '.', '['])
                && text[to + 1..].starts_with(".format(");
            // `@PreAuthorize("hasRole('A') and @authz.canView(#id)")`: the tree
            // holds the name the expression calls, whatever else the string says.
            let expression = before == Some('.')
                && after == Some('(')
                && held
                    .iter()
                    .any(|(how, held)| *how == HeldAs::Callable && held == name);
            return reference || query || formatted || expression;
        }
        if !reading.values {
            return sql
                && held
                    .iter()
                    .any(|(how, held)| *how == HeldAs::Relation && held == name);
        }
        if before == Some('.') && after == Some('(') {
            return true;
        }
        // A value of a config or the argument of a flag: the tail of the token
        // that follows `key:`, `key=` or `--flag`.
        let token_start = text[..at].rfind(char::is_whitespace).map_or(0, |i| i + 1);
        let token_head = &text[token_start..at];
        let before_token = text[..token_start].trim_end();
        let key_value = token_head.rsplit_once('=').map_or(token_head, |(_, v)| v);
        let qualified = key_value.is_empty() || key_value.ends_with(qualifier);
        let value = before_token.ends_with([':', '='])
            || before_token
                .rsplit(char::is_whitespace)
                .next()
                .is_some_and(|w| w.starts_with('-') && w.len() > 1)
            || token_head.contains('=');
        qualified
            && value
            && after.is_none_or(|c| c.is_whitespace() || matches!(c, ',' | ';' | '\'' | '"' | '='))
    }) || dynamic_heads(name).any(|head| {
        whole_word_at(text, head, &[]).any(|at| {
            let rest = &text[at + head.len()..];
            ["$", "%s", "#{", "{"].iter().any(|m| rest.starts_with(m))
                || rest
                    .strip_prefix(['"', '\'', '`'])
                    .is_some_and(|after| after.trim_start().starts_with('+'))
        })
    })
}

/// The grep selecting the lines that can hold `names` as a literal, over the
/// forms `spells_literally` reads back.
fn literal_pattern(names: &[&str]) -> String {
    let all = alternation(names.iter().copied());
    let query = alternation(
        names
            .iter()
            .copied()
            .filter(|n| n.contains(|c: char| c == '_' || c.is_ascii_digit())),
    );
    let heads = alternation(names.iter().flat_map(|n| dynamic_heads(n)));
    let verbs: String = SQL_VERBS
        .iter()
        .map(|v| {
            v.chars()
                .map(|c| format!("[{}{}]", c, c.to_ascii_uppercase()))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("|");
    let mut forms = vec![
        format!(
            r#"["'`]([^"'`[:space:]=]+[[:space:]]*=[[:space:]]*)?([^"'`[:space:]]*[.:#/\\@])?({all})["'`(=:\\[}}]"#
        ),
        format!(r"@dataProvider[[:space:]]+([^[:space:]]*::)?({all})([[:space:]*]|$)"),
        format!(r#"[:=][[:space:]]*([^[:space:]"']*[.:#/\\])?({all})([[:space:],;'"]|$)"#),
        format!(r#"(^|[[:space:]])--?[[:alnum:]-]+[ =]['"]?({all})(['"=[:space:]]|$)"#),
    ];
    // An expression an annotation evaluates calls the name inside a longer string.
    forms.push(format!(r"@[[:alnum:]_.]+[(].*[.]({all})[(]"));
    if !query.is_empty() {
        forms.push(format!(
            r#"["'`][[:space:]]*({verbs})[[:space:]]([^"'`]*[^[:alnum:]_])?({query})[^[:alnum:]_]"#
        ));
        for prefix in NAME_PREFIXES {
            forms.push(format!("{prefix}({query})"));
        }
    }
    if !heads.is_empty() {
        forms.push(format!(r#"({heads})(\$|%s|#\{{|\{{|["'`][[:space:]]*\+)"#));
    }
    forms.join("|")
}

/// The lines where one of `names` stands as a word a shell may run.
fn command_pattern(names: &[&str]) -> String {
    let all = alternation(names.iter().copied());
    format!(r#"(^|[[:space:];&|(`{{"'])({all})([[:space:];&|)`}}"']|$)"#)
}

/// The lines with an inline handler attribute that calls one of `names`, and the
/// lines of a doctest that spell one.
fn handler_pattern(names: &[&str]) -> String {
    let prompts = alternation(DOCTEST_PROMPTS.iter().copied());
    let all = alternation(names.iter().copied());
    format!(
        r#"[Oo][Nn][[:alpha:]]+[[:space:]]*=[[:space:]]*["'{{][^"'{{}}]*({all})[[:space:]]*[(]|({prompts}).*(^|[^[:alnum:]_])({all})([^[:alnum:]_]|$)"#
    )
}

/// The template lines that call one of `names` as a member.
fn template_pattern(names: &[&str]) -> String {
    format!(r"[.]({})[(]", alternation(names.iter().copied()))
}

/// Whether `text` is a doctest line that uses `name` as a whole word.
fn doctested(text: &str, name: &str) -> bool {
    let line = text.trim_start();
    DOCTEST_PROMPTS
        .iter()
        .find_map(|prompt| line.strip_prefix(prompt))
        .is_some_and(|code| names_word(code, name, &[]))
}

/// The lines that call one of `names` — `name(` — where a program of any
/// language would: the search leaves out the extensions a reader parses.
fn call_pattern(names: &[&str]) -> String {
    let all = alternation(names.iter().copied());
    format!(r"(^|[^[:alnum:]_$])({all})[[:space:]]*[(]")
}

/// Whether `text` calls `name`: the name as a whole word, then `(`.
pub(super) fn called(text: &str, name: &str) -> bool {
    whole_word_at(text, name, &['$'])
        .any(|at| text[at + name.len()..].trim_start().starts_with('('))
}

/// A file no reader parses: its name names no language, it is no data, and an
/// extensionless one has no shebang. What it spells as a call is a use the
/// engine cannot read.
fn unread_file(state: &ScoredState, path: &str) -> bool {
    diffctx_base::languages::get_language_for_file(path).is_none()
        && !super::mentions::has_data_extension(path)
        && (Path::new(path).extension().is_some()
            || state
                .run
                .source()
                .read_to_string(&state.root_dir.join(path))
                .is_none_or(|text| diffctx_base::languages::sniff_language(path, &text).is_none()))
}

/// Whether the file is a shell script, by its name or its shebang.
pub(super) fn runs_as_shell(state: &ScoredState, path: &str) -> bool {
    match diffctx_base::languages::get_language_for_file(path) {
        Some(language) => language == "bash",
        None if Path::new(path).extension().is_some() => false,
        None => state
            .run
            .source()
            .read_to_string(&state.root_dir.join(path))
            .is_some_and(|text| {
                diffctx_base::languages::sniff_language(path, &text) == Some("bash")
            }),
    }
}

/// A definition's own lines: (file, literal name, lines). A literal inside its
/// own span is the definition's text, never a use of it.
pub(super) type OwnSpan = (String, String, (u32, u32));

/// Whether a changed definition named `name` is Java's or Kotlin's.
fn defined_on_the_jvm(own: &OwnSpans<'_>, name: &str) -> bool {
    own.get(name).is_some_and(|files| {
        files.keys().any(|file| {
            matches!(
                super::callers::extension(file).as_str(),
                "java" | "kt" | "kts"
            )
        })
    })
}

impl LiteralNames {
    /// The lines of the tree at the range's head that spell one of `names` as a
    /// literal, in any file — one the change edits and the definition's own
    /// included — outside the definitions' own spans, and as a call in a file
    /// no reader parses.
    pub(super) fn build(
        state: &ScoredState,
        cells: &Cells,
        diff_range: Option<&str>,
        names: &[&str],
        own: &OwnSpans<'_>,
    ) -> Self {
        let mut wanted: Vec<&str> = names
            .iter()
            .copied()
            .filter(|n| literal_name(n) || call_name(n))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        if wanted.is_empty() && own.is_empty() {
            return Self::default();
        }
        let shell_functions: rustc_hash::FxHashSet<&str> = own
            .iter()
            .filter(|(_, files)| files.keys().any(|file| runs_as_shell(state, file)))
            .map(|(&name, _)| name)
            .collect();
        let head = super::changes::head_of(diff_range);
        let source = state.run.source();
        let mapped = diffctx_base::languages::EXTENSION_TO_LANGUAGE
            .keys()
            .map(|ext| format!(":(exclude,glob,icase)**/*{ext}"))
            .collect::<Vec<_>>();
        let unmapped = mapped.iter().map(String::as_str).collect::<Vec<_>>();
        let mut rows: rustc_hash::FxHashMap<String, Vec<(String, u32)>> =
            rustc_hash::FxHashMap::default();
        let mut bare: rustc_hash::FxHashSet<(String, String)> = rustc_hash::FxHashSet::default();
        let (long, short): (Vec<&str>, Vec<&str>) =
            wanted.iter().copied().partition(|n| literal_name(n));
        let callable: Vec<&str> = wanted.iter().copied().filter(|n| call_name(n)).collect();
        let commands: Vec<&str> = (callable.iter().copied())
            .filter(|n| shell_functions.contains(n))
            .collect();
        let searches: [(Shape, &[&str], PatternOf, &[&str]); 6] = [
            (Shape::Call, &callable, call_pattern, &unmapped),
            (Shape::Handler, &callable, handler_pattern, &[]),
            (Shape::Command, &commands, command_pattern, &[]),
            (Shape::Literal, &long, literal_pattern, &[]),
            (Shape::Literal, &long, template_pattern, TEMPLATE_GLOBS),
            (Shape::Argument, &short, quoted_pattern, &[]),
        ];
        let by_word = ByWord::of(wanted.iter().flat_map(|&name| {
            (std::iter::once(name).chain(dynamic_heads(name))).map(move |spelled| (spelled, name))
        }));
        let mut asked: Vec<(String, Vec<&str>)> = Vec::new();
        let of_shape = searches.map(|(shape, searched, pattern_of, pathspec)| {
            let before = asked.len();
            let batches = patterns(searched, pattern_of).into_iter();
            asked.extend(batches.map(|pattern| (pattern, pathspec.to_vec())));
            (shape, asked.len() - before)
        });
        let mut answered = diffctx_snapshot::grep::grep_lines_matching_each(
            &state.root_dir,
            &source,
            &asked,
            head.as_deref(),
            &|| state.run.check(),
        )
        .into_iter();
        for (shape, batches) in of_shape {
            // Every batch is read before any row, so the batching never orders the rows.
            let mut selected = Vec::new();
            for grepped in answered.by_ref().take(batches) {
                let grepped = super::removed::read_or_note(state, grepped);
                state.run.note_withheld(grepped.withheld);
                selected.extend(grepped.rows);
            }
            selected.sort_unstable();
            selected.dedup();
            let mut parsed = rustc_hash::FxHashMap::default();
            let mut sniffed: rustc_hash::FxHashMap<&str, bool> = rustc_hash::FxHashMap::default();
            let lines = state.run.bounded(&selected);
            let mut admitted = lines.filter_map(|(path, line, text)| {
                if set_aside(path, text, shape == Shape::Handler)
                    || super::unanalysed::platform_words(state, path, *line, text)
                {
                    return None;
                }
                let reading = Reading::of(path);
                let language = diffctx_base::languages::get_language_for_file(path);
                let eligible = match shape {
                    Shape::Call => *sniffed
                        .entry(path)
                        .or_insert_with(|| unread_file(state, path)),
                    Shape::Literal => reading.is_some(),
                    Shape::Argument => {
                        reading.is_some_and(|r| !r.values && !r.json) && language.is_some()
                    }
                    Shape::Command => !*sniffed
                        .entry(path)
                        .or_insert_with(|| runs_as_shell(state, path)),
                    Shape::Handler => true,
                };
                eligible.then_some((path, line, text, reading, language))
            });
            // A literal's lines are all admitted before one is read, so their files parse together.
            let ahead: Vec<_> = match shape {
                Shape::Literal => admitted.by_ref().collect(),
                _ => Vec::new(),
            };
            let holding: Vec<&str> = (ahead.iter())
                .filter(|(.., reading, _)| reading.is_some_and(|r| !r.values))
                .map(|(path, ..)| path.as_str())
                .collect();
            cells.prefetch_held_strings(&holding);
            for (path, line, text, reading, language) in ahead.into_iter().chain(admitted) {
                let handler_file = HANDLER_EXTENSIONS
                    .split(' ')
                    .any(|e| e == super::callers::extension(path));
                let inside = |name: &str| covers(own, path, name, *line);
                let held = match reading {
                    Some(r) if !r.values && shape == Shape::Literal => {
                        noted_or_default(state, cells.held_strings_at(path, *line))
                    }
                    _ => Vec::new(),
                };
                let commands = if shape == Shape::Command {
                    commands_at(state, cells, &mut parsed, path, *line, text)
                } else {
                    Vec::new()
                };
                let hit = |name: &str, held: &[(HeldAs, String)]| match (shape, reading, language) {
                    (Shape::Call, ..) => call_name(name) && called(text, name),
                    (Shape::Literal, Some(reading), _) => {
                        let Some(reading) = (if reading.json {
                            defined_on_the_jvm(own, name).then_some(Reading {
                                values: true,
                                ..reading
                            })
                        } else {
                            Some(reading)
                        }) else {
                            return false;
                        };
                        literal_name(name)
                            && (spells_literally(text, name, reading, held)
                                || (reading.php && data_provider_named(text, name)))
                    }
                    (Shape::Argument, _, Some(language)) => {
                        !literal_name(name) && reflects(text, name, language)
                    }
                    (Shape::Command, ..) => {
                        commands.iter().any(|command| runs_command(command, name))
                    }
                    (Shape::Handler, ..) => {
                        (handler_file && handler_calls(text, name))
                            || (call_name(name) && doctested(text, name))
                    }
                    _ => false,
                };
                // A shell's command can run past the line that was found.
                let opened = match shape {
                    Shape::Command => {
                        by_word.opened_by(commands.iter().flat_map(|c| opening_words(c)))
                    }
                    _ => by_word.opened_by(opening_words(text)),
                };
                for name in opened.into_iter().filter(|n| !inside(n) && hit(n, &held)) {
                    let as_callable =
                        |(how, held): &(HeldAs, String)| *how == HeldAs::Callable && held == name;
                    let alone = reading.is_some_and(|r| r.php)
                        && held.iter().any(as_callable)
                        && !hit(
                            name,
                            &held
                                .iter()
                                .filter(|&h| !as_callable(h))
                                .cloned()
                                .collect::<Vec<_>>(),
                        );
                    let key = (name.to_string(), path.clone());
                    let named = rows.entry(name.to_string()).or_default();
                    match named.iter_mut().find(|(p, _)| p == path) {
                        None => {
                            named.push((path.clone(), *line));
                            if alone {
                                bare.insert(key);
                            }
                        }
                        Some(row) if !alone && bare.remove(&key) => row.1 = *line,
                        Some(_) => {}
                    }
                }
            }
        }
        let mut spelled = qualified_spellings_of(
            (names.iter().filter_map(|name| own.get_key_value(name)))
                .flat_map(|(&name, files)| files.keys().map(move |&file| (file, name))),
        );
        spelled.sort_unstable();
        spelled.dedup();
        let needles: Vec<String> = spelled
            .iter()
            .map(|(spelling, _)| spelling.clone())
            .collect();
        if !needles.is_empty() {
            let grepped = super::changes::spelled_lines(state, diff_range, &needles);
            state.run.note_withheld(grepped.withheld);
            let consoles = std::cell::OnceCell::new();
            let by_spelling = ByWord::of(
                (spelled.iter().enumerate()).map(|(at, (spelling, _))| (spelling.as_str(), at)),
            );
            for (path, line, text) in state.run.bounded(&grepped.rows) {
                if set_aside(path, text, false) {
                    continue;
                }
                for (_, (file, name)) in (by_spelling.opened_by(opening_words(text)).into_iter())
                    .map(|at| &spelled[at])
                    .filter(|(s, _)| spells_qualified(text, s, path))
                {
                    if path.ends_with("pyproject.toml")
                        && consoles
                            .get_or_init(|| super::runs::console_functions(state))
                            .contains(&((*file).to_string(), (*name).to_string()))
                    {
                        continue;
                    }
                    let inside = covers(own, path, name, *line);
                    let named = rows.entry((*name).to_string()).or_default();
                    if !inside && !named.iter().any(|(p, _)| p == path) {
                        named.push((path.clone(), *line));
                    }
                }
            }
        }
        let callable: Vec<&str> = wanted.iter().copied().filter(|n| call_name(n)).collect();
        for (name, path, line) in names_in_carried_code(state, cells, head.as_deref(), &callable) {
            let inside = covers(own, &path, &name, line);
            let named = rows.entry(name).or_default();
            if !inside && !named.iter().any(|(p, _)| *p == path) {
                named.push((path, line));
            }
        }
        Self { rows, bare }
    }

    /// The files that spell `name` as a literal, one line each; for a `member`,
    /// not those only a bare PHP callable string names.
    pub(super) fn naming(&self, name: &str, member: bool) -> Vec<(String, u32)> {
        let mut named: Vec<(String, u32)> = self
            .rows
            .get(name)
            .into_iter()
            .flatten()
            .filter(|(path, _)| !member || !self.bare.contains(&(name.to_string(), path.clone())))
            .cloned()
            .collect();
        named.sort();
        named
    }
}

/// The names the base version of a config defined (a compose service, a job, a
/// workflow, a tox env, an export subpath, as the key table reads them) that the
/// head no longer does: a reader elsewhere still spells what the change renamed,
/// whatever the name's length or vocabulary.
pub(super) fn dropped_definitions(state: &ScoredState, path: &str) -> Vec<String> {
    let file = state.root_dir.join(path);
    let source = state.run.source();
    let Ok(Some(base)) = source.base().read_lossy(&file) else {
        return Vec::new();
    };
    // A config gone at the head, or unread there (the run notes why), keeps none of
    // the names its base defined.
    let kept = source
        .read_bytes(&file)
        .map_or_else(rustc_hash::FxHashSet::default, |head| {
            diffctx_graph::keytable::defined_names(path, &String::from_utf8_lossy(&head))
        });
    diffctx_graph::keytable::defined_names(path, &base)
        .into_iter()
        .filter(|name| !kept.contains(name))
        .collect()
}

/// The terms of the lines of `path` no hunk of the change wrote.
pub(super) fn untouched_terms(state: &ScoredState, path: &str) -> rustc_hash::FxHashSet<String> {
    let text = state
        .run
        .source()
        .read_to_string(&state.root_dir.join(path));
    let touched: Vec<(u32, u32)> = state
        .hunk_texts
        .iter()
        .filter(|h| h.path == path && h.new_len > 0)
        .map(diffctx_base::changed_lines::HunkText::new_range)
        .collect();
    (1..)
        .zip(text.as_deref().unwrap_or("").lines())
        .filter(|(n, l)| {
            !super::mentions::commented(l) && !touched.iter().any(|&(a, b)| a <= *n && *n <= b)
        })
        .flat_map(|(_, l)| terms(l))
        .collect()
}

/// The run's limits for a read of the snapshot's files.
pub(super) fn read_budget(state: &ScoredState) -> diffctx_snapshot::snapshot::RunBudget {
    let (deadline, cancel) = state.run.io_limits();
    diffctx_snapshot::snapshot::RunBudget {
        deadline,
        cancel: Some(cancel),
        read_fault: None,
    }
}

/// Records beside a new one that are read as one schema at most this many of.
const MAX_SCHEMA_SIBLINGS: usize = 16;

/// The keys every record beside a new one holds at its top level: a directory
/// of records one schema reads (`data/001-alpha.yaml`, `data/003-gamma.yaml`),
/// whose reader names those keys as fields and reads the new record too,
/// whether it spells them or lacks one (gh#743). Two siblings make a
/// collection; one is a pair, whose shared keys say nothing of a schema.
pub(super) fn schema_keys(state: &ScoredState, path: &str, tree: &[String]) -> Vec<String> {
    use diffctx_facts::facts::config::{Dialect, Options, read};
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let Some((_, ext)) = name.rsplit_once('.') else {
        return Vec::new();
    };
    let dialect = match ext {
        "yaml" | "yml" => Dialect::Yaml,
        "json" => Dialect::Json,
        "toml" => Dialect::Toml,
        _ => return Vec::new(),
    };
    let changed: rustc_hash::FxHashSet<String> = super::changes::changed_rels(state).collect();
    let siblings: Vec<&String> = tree
        .iter()
        .filter(|p| {
            let (d, n) = p.rsplit_once('/').unwrap_or(("", p.as_str()));
            d == dir && n.rsplit_once('.').is_some_and(|(_, e)| e == ext) && !changed.contains(*p)
        })
        .take(MAX_SCHEMA_SIBLINGS)
        .collect();
    if siblings.len() < 2 {
        return Vec::new();
    }
    let source = state.run.source();
    let budget = read_budget(state);
    let mut shared: Option<rustc_hash::FxHashSet<String>> = None;
    for sibling in siblings {
        let Some(text) = source.read_to_string(&state.root_dir.join(sibling.as_str())) else {
            return Vec::new();
        };
        let reading = read(dialect, text.as_bytes(), Options::default(), &budget);
        let [document] = reading.documents.as_slice() else {
            return Vec::new();
        };
        let keys: rustc_hash::FxHashSet<String> = document
            .entries()
            .iter()
            .filter(|e| !e.key.templated && key_like(&e.key.text))
            .map(|e| e.key.text.clone())
            .collect();
        shared = Some(match shared {
            Some(before) => before.intersection(&keys).cloned().collect(),
            None => keys,
        });
    }
    let Some(shared) = shared else {
        return Vec::new();
    };
    let mut keys: Vec<String> = shared.into_iter().collect();
    keys.sort();
    keys
}
