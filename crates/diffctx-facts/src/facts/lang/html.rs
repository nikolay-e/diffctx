//! What a web page's scripts state, read where they stand in the page. A page
//! (`.html`, `.htm`) is read as JavaScript and an Astro component (`.astro`) as
//! TypeScript, by the TypeScript extractor, over a copy of the page in which
//! everything but the code is blanked: the bytes and lines of every fact are
//! the page's own, so a definition inside a `<script>` is reported at its line
//! of the page and a body-only edit of it is the definition's change.
//!
//! What is code: the content of each `<script>` that runs as JavaScript (no
//! `type`, `module`, a JavaScript or TypeScript MIME type) and has no `src`, and
//! an Astro file's frontmatter. A classic `<script src="…">` is a
//! [`ImportKind::SideEffect`] import of the file it names, as `importScripts`
//! is for a worker: the page sees the globals of the scripts it loads and no
//! others. A module script's `src` loads nothing into the page's scope.
//!
//! An Astro file's template expressions (`{…}` between tags) are code too, kept
//! whole as the blocks they are to the parser, which reads their JSX as TSX.
//!
//! So is what the attributes of its tags evaluate (`href={…}`, `{...rest}`), each
//! a statement of its own.
//!
//! Not read: quoted attribute values (`onclick="…"`) and every other part of the
//! markup. A name spelled only there is not found by the cell, except in a
//! comment or a text node without `{` or a stray `<`, which are prose and
//! recorded as comments.

use std::ops::Range;

use super::LineStarts;
use crate::facts::lang::typescript::{Dialect, extract_as, relative_of};
use crate::facts::{
    BlobFacts, Extractor, Fact, Import, ImportKind, Language, Lexical, ModulePath, Scope, Star,
};
use diffctx_snapshot::snapshot::RunBudget;

pub struct HtmlExtractor;
pub struct AstroExtractor;

impl Extractor for HtmlExtractor {
    fn language(&self) -> Language {
        Language::Html
    }

    fn extract(&self, text: &[u8], budget: &RunBudget) -> BlobFacts {
        page(Language::Html, Dialect::JavaScript, text, budget)
    }
}

impl Extractor for AstroExtractor {
    fn language(&self) -> Language {
        Language::Astro
    }

    fn extract(&self, text: &[u8], budget: &RunBudget) -> BlobFacts {
        page(Language::Astro, Dialect::TypeScript, text, budget)
    }
}

fn page(language: Language, dialect: Dialect, text: &[u8], budget: &RunBudget) -> BlobFacts {
    let read = scan(text, language == Language::Astro);
    let mut blob = extract_as(language, dialect, &read.masked, budget);
    let lines = LineStarts::new(text);
    for load in read.loads {
        blob.facts.push(Fact::Import(Import {
            site: lines.span(load.at),
            enclosing: Scope::Module,
            relative: relative_of(&load.src),
            module: ModulePath::from(load.src),
            kind: ImportKind::SideEffect,
            names: Vec::new(),
            star: Star::None,
            default: None,
        }));
    }
    let lexical = |ranges: Vec<Range<usize>>, kind: Lexical| {
        ranges
            .into_iter()
            .map(move |range| (range.start as u32..range.end as u32, kind))
    };
    blob.lexical.extend(lexical(read.prose, Lexical::Comment));
    blob.lexical.extend(lexical(read.quoted, Lexical::String));
    blob.in_source_order();
    blob
}

/// A classic `<script src>`: the tag, and the path as written.
struct Load {
    at: Range<usize>,
    src: String,
}

pub(crate) struct Page {
    /// The page with everything but code blanked, newlines kept.
    pub(crate) masked: Vec<u8>,
    loads: Vec<Load>,
    /// The comments and the text nodes: words a reader reads, not code.
    prose: Vec<Range<usize>>,
    /// The attribute values of the void elements blanked in an Astro expression:
    /// strings, as they stand on any other element there.
    quoted: Vec<Range<usize>>,
}

pub(crate) fn scan(text: &[u8], astro: bool) -> Page {
    let mut masked: Vec<u8> = text
        .iter()
        .map(|byte| if *byte == b'\n' { b'\n' } else { b' ' })
        .collect();
    let mut loads = Vec::new();
    let mut prose = Vec::new();
    let mut quoted = Vec::new();
    let mut at = 0;
    if astro {
        if let Some(code) = frontmatter(text) {
            masked[code.clone()].copy_from_slice(&text[code.clone()]);
            at = code.end;
        }
    }
    let mut text_from = at;
    while at < text.len() {
        if astro && text[at] == b'{' {
            if let Some(end) = expression_end(text, at) {
                masked[at..end].copy_from_slice(&text[at..end]);
                quoted.extend(
                    close_void_tags(&mut masked[at..end])
                        .into_iter()
                        .map(|range| at + range.start..at + range.end),
                );
                at = end;
                text_from = end;
                continue;
            }
        }
        if text[at] != b'<' {
            at += 1;
            continue;
        }
        if text[at..].starts_with(b"<!--") {
            text_node(text, text_from..at, astro, &mut prose);
            let end = find(text, at + 4, b"-->").map_or(text.len(), |end| end + 3);
            prose.push(at..end);
            at = end;
            text_from = at;
            continue;
        }
        let name: &[u8] = if opens(text, at, b"script") {
            b"script"
        } else if opens(text, at, b"style") {
            b"style"
        } else {
            match text.get(at + 1) {
                Some(next) if next.is_ascii_alphabetic() || matches!(next, b'/' | b'!') => {
                    text_node(text, text_from..at, astro, &mut prose);
                    if let Some(tag) = astro.then(|| evaluated(text, at)).flatten() {
                        for range in tag.held {
                            state(text, &mut masked, range);
                        }
                        at = tag.end;
                    } else {
                        at = tag_end(text, at).unwrap_or(at + 1);
                    }
                    text_from = at;
                }
                _ => at += 1,
            }
            continue;
        };
        text_node(text, text_from..at, astro, &mut prose);
        let Some(open_end) = tag_end(text, at) else {
            break;
        };
        let written = &text[at + 1 + name.len()..open_end - 1];
        let empty = written.last() == Some(&b'/');
        let close = if empty {
            open_end
        } else {
            find_close(text, open_end, name)
        };
        if name == b"script" {
            let attributes = attributes(written);
            let attribute = |wanted: &str| {
                attributes
                    .iter()
                    .find(|(name, _)| name == wanted)
                    .map(|(_, value)| value.as_str())
            };
            if let Some(module) = runs_as_code(attribute("type"), astro) {
                match attribute("src") {
                    Some(src) if !module => {
                        if !src.is_empty() && !src.contains("://") && !src.starts_with("//") {
                            loads.push(Load {
                                at: at..open_end,
                                src: src.to_string(),
                            });
                        }
                    }
                    Some(_) => {}
                    None => masked[open_end..close].copy_from_slice(&text[open_end..close]),
                }
            }
        }
        at = if empty {
            open_end
        } else {
            find(text, close, b">").map_or(text.len(), |end| end + 1)
        };
        text_from = at;
    }
    text_node(text, text_from..text.len(), astro, &mut prose);
    Page {
        masked,
        loads,
        prose,
        quoted,
    }
}

/// The elements HTML closes by themselves.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// `<meta name="a" content={b}>` stands unclosed in an Astro expression, which
/// TSX refuses. What its attributes evaluate stays where it stands: as the
/// children `{b}` among markup, as the list `[b,]` where a value is wanted.
/// The quoted values it blanks are returned.
fn close_void_tags(code: &mut [u8]) -> Vec<Range<usize>> {
    let mut quoted = Vec::new();
    let mut at = 0;
    while let Some(open) = find(code, at, b"<") {
        at = open + 1;
        if !VOID_ELEMENTS
            .iter()
            .any(|name| opens(code, open, name.as_bytes()))
        {
            continue;
        }
        let Some(mut tag) = evaluated(code, open).filter(|tag| code[tag.end - 2] != b'/') else {
            continue;
        };
        quoted.append(&mut tag.strings);
        let before = code[..open].trim_ascii_end();
        let value = before.ends_with(b"=>")
            || matches!(
                before.last(),
                Some(b'{' | b'(' | b'[' | b'?' | b':' | b'&' | b'|' | b',')
            );
        for i in open..tag.end {
            if code[i] != b'\n' && !tag.held.iter().any(|range| range.contains(&i)) {
                code[i] = b' ';
            }
        }
        if value {
            (code[open], code[tag.end - 1]) = (b'[', b']');
            for range in tag.held {
                (code[range.start], code[range.end - 1]) = (b' ', b',');
            }
        }
        at = tag.end;
    }
    quoted
}

/// A tag of an Astro file: the index past its `>`, the `{…}` its attributes
/// evaluate, where a `>` or a quote ends nothing, and its quoted values.
struct Tag {
    end: usize,
    held: Vec<Range<usize>>,
    strings: Vec<Range<usize>>,
}

fn evaluated(text: &[u8], at: usize) -> Option<Tag> {
    let (mut held, mut strings) = (Vec::new(), Vec::new());
    let mut end = at + 1;
    while *text.get(end)? != b'>' {
        let from = end;
        end = match text[from] {
            quote @ (b'"' | b'\'' | b'`') => find(text, from + 1, &[quote])? + 1,
            b'{' => expression_end(text, from)?,
            _ => from + 1,
        };
        match text[from] {
            b'{' => held.push(from..end),
            b'"' | b'\'' | b'`' => strings.push(from..end),
            _ => {}
        }
    }
    end += 1;
    Some(Tag { end, held, strings })
}

/// Writes the `{…}` of an attribute into the code as a statement: `;[value]` after
/// its `=`, which an object literal is too, and `;   rest;` for `{...rest}`.
fn state(text: &[u8], masked: &mut [u8], range: Range<usize>) {
    let (open, close) = (range.start, range.end - 1);
    masked[range.clone()].copy_from_slice(&text[range]);
    if text[open + 1..].starts_with(b"...") {
        masked[open..open + 4].copy_from_slice(b";   ");
        masked[close] = b';';
    } else {
        if text[open - 1] == b'=' {
            masked[open - 1] = b';';
        }
        (masked[open], masked[close]) = (b'[', b']');
    }
}

/// The index past the `}` that closes the expression opened at `at`: strings,
/// template literals and nested braces respected; `None` when it never closes.
fn expression_end(text: &[u8], at: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut next = at;
    while next < text.len() {
        let byte = text[next];
        match (quote, byte) {
            (Some(_), b'\\') => next += 1,
            (Some(open), byte) if byte == open => quote = None,
            (None, b'"' | b'\'' | b'`') => quote = Some(byte),
            (None, b'{') => depth += 1,
            (None, b'}') => {
                depth -= 1;
                if depth == 0 {
                    return Some(next + 1);
                }
            }
            _ => {}
        }
        next += 1;
    }
    None
}

/// Records `run`, the text between two tags, as prose unless it may hold an
/// expression a template evaluates (`{{ f() }}`, `{f()}`) or a construct that is
/// no markup (`<%= f() %>`, `<?= f() ?>`): a `<` that opens no tag.
fn text_node(text: &[u8], run: Range<usize>, astro: bool, prose: &mut Vec<Range<usize>>) {
    if run.is_empty()
        || astro
        || text[run.clone()]
            .iter()
            .any(|byte| matches!(byte, b'{' | b'<'))
    {
        return;
    }
    prose.push(run);
}

/// Whether the tag at `at` opens an element called `name`.
fn opens(text: &[u8], at: usize, name: &[u8]) -> bool {
    let rest = &text[at + 1..];
    rest.len() > name.len()
        && rest[..name.len()].eq_ignore_ascii_case(name)
        && matches!(rest[name.len()], b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')
}

fn find(text: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    text.get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| from + at)
}

/// Where `</name` starts at or after `from`, or the end of the text.
fn find_close(text: &[u8], from: usize, name: &[u8]) -> usize {
    let mut at = from;
    while let Some(found) = find(text, at, b"</") {
        let rest = &text[found + 2..];
        if rest.len() >= name.len() && rest[..name.len()].eq_ignore_ascii_case(name) {
            return found;
        }
        at = found + 2;
    }
    text.len()
}

/// The index past the `>` that ends the tag opened at `at`, quotes respected.
fn tag_end(text: &[u8], at: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (offset, byte) in text[at + 1..].iter().enumerate() {
        match (quote, *byte) {
            (Some(open), byte) if byte == open => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(*byte),
            (None, b'>') => return Some(at + 2 + offset),
            (None, _) => {}
        }
    }
    None
}

/// The attributes of a tag as `(lower-cased name, value)`.
fn attributes(written: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < written.len() {
        if written[at].is_ascii_whitespace() || written[at] == b'/' {
            at += 1;
            continue;
        }
        let start = at;
        while at < written.len()
            && !written[at].is_ascii_whitespace()
            && !matches!(written[at], b'=' | b'/')
        {
            at += 1;
        }
        let name = String::from_utf8_lossy(&written[start..at]).to_ascii_lowercase();
        let mut value = String::new();
        if written.get(at) == Some(&b'=') {
            at += 1;
            let begin = at;
            match written.get(at) {
                Some(quote @ (b'"' | b'\'')) => {
                    let quote = *quote;
                    at += 1;
                    let inside = at;
                    while at < written.len() && written[at] != quote {
                        at += 1;
                    }
                    value = String::from_utf8_lossy(&written[inside..at]).into_owned();
                    at += 1;
                }
                _ => {
                    while at < written.len() && !written[at].is_ascii_whitespace() {
                        at += 1;
                    }
                    value = String::from_utf8_lossy(&written[begin..at]).into_owned();
                }
            }
        }
        out.push((name, value));
    }
    out
}

/// Whether a `<script>` of this `type` is code the extractor reads, and if so
/// whether it is a module. A script with no `type` is classic in a page and a
/// module in an Astro file.
fn runs_as_code(written: Option<&str>, astro: bool) -> Option<bool> {
    let written = written.map(|t| t.trim().to_ascii_lowercase());
    match written.as_deref() {
        None | Some("") => Some(astro),
        Some("module") => Some(true),
        Some(
            "text/javascript"
            | "application/javascript"
            | "text/ecmascript"
            | "application/ecmascript"
            | "text/jsx"
            | "text/typescript"
            | "application/typescript",
        ) => Some(false),
        Some(_) => None,
    }
}

/// An Astro file's frontmatter: the lines between its first two `---` lines,
/// when the first line of the file is one.
fn frontmatter(text: &[u8]) -> Option<Range<usize>> {
    let first_end = text.iter().position(|byte| *byte == b'\n')?;
    if text[..first_end].trim_ascii() != b"---" {
        return None;
    }
    let start = first_end + 1;
    let mut line = start;
    while line <= text.len() {
        let end = text[line..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(text.len(), |n| line + n);
        if text[line..end].trim_ascii() == b"---" {
            return Some(start..line);
        }
        if end == text.len() {
            return None;
        }
        line = end + 1;
    }
    None
}
