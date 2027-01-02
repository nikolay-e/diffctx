mod config_parser;
mod def_kinds;
pub mod embedded;
mod generic;
pub mod keyword_calls;
mod markdown;
pub(crate) mod python_decls;
pub(crate) mod respell;
pub mod rust_tests;
pub mod scala;
mod tree_sitter_strategy;

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use std::sync::LazyLock;

use diffctx_base::types::{Fragment, FragmentId, FragmentKind, extract_identifiers};
use diffctx_config::config::parsers::PARSERS;
use diffctx_config::config::tokenization::TOKENIZATION;

/// What was read of a blob's bytes, kept for whoever asks next: keyed by their
/// hash and length, emptied whole at `LIMIT` entries. A poisoned lock still
/// guards a whole map, so it is read as it stands.
pub(crate) struct ContentCache<V>(Mutex<FxHashMap<(u64, usize), V>>);

impl<V: Clone> ContentCache<V> {
    const LIMIT: usize = 8192;

    pub(crate) fn new() -> Self {
        Self(Mutex::new(FxHashMap::default()))
    }

    pub(crate) fn get(&self, content: &str) -> Option<V> {
        self.lock().get(&Self::key(content)).cloned()
    }

    pub(crate) fn put(&self, content: &str, value: V) {
        let mut map = self.lock();
        if map.len() >= Self::LIMIT {
            map.clear();
        }
        map.insert(Self::key(content), value);
    }

    fn lock(&self) -> MutexGuard<'_, FxHashMap<(u64, usize), V>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn key(content: &str) -> (u64, usize) {
        let mut h = FxHasher::default();
        content.hash(&mut h);
        (h.finish(), content.len())
    }
}

trait FragmentationStrategy: Send + Sync {
    fn can_handle(&self, path: &str, content: &str) -> bool;
    fn fragment(&self, path: Arc<str>, content: &str) -> Vec<Fragment>;
}

static STRATEGIES: LazyLock<Vec<Box<dyn FragmentationStrategy>>> = LazyLock::new(|| {
    vec![
        Box::new(tree_sitter_strategy::TreeSitterStrategy::new()),
        Box::new(markdown::MarkdownStrategy),
        Box::new(config_parser::ConfigStrategy),
        Box::new(generic::GenericStrategy),
    ]
});

pub use tree_sitter_strategy::{has_grammar, inline_scripts, parse_file, parse_tree};

pub use tree_sitter_strategy::{Declaration, ParseOutcome, code_only, declarations};

/// `content` as code: comments and string literals blanked, interpolations
/// kept, read off the file's grammar (#460, #475). A name inside
/// `"must be refused"` or a comment is not a reference (#345). A file
/// without a grammar is read as written.
pub fn code_text(path: &str, content: &str) -> std::sync::Arc<str> {
    crate::parsers::code_only(path, content).unwrap_or_else(|| content.into())
}

/// Why a code file's definitions were not all read (#454): `no_grammar` when
/// this build has no grammar for its language, `parse_timeout` when the
/// parse ran out of time, `parse_failed` when it broke and no definition came
/// out, `parse_partial` when it broke on some lines and the rest was read.
/// `None` for a clean parse, a definition-free script included, and for
/// prose, config and data, which have no definitions to miss.
pub fn unanalysed_reason(
    path: &str,
    has_definition: bool,
    content: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<(&'static str, Vec<u32>)> {
    let ext = diffctx_base::languages::file_ext(std::path::Path::new(path));
    if !diffctx_config::config::extensions::CODE_EXTENSIONS.contains(ext.as_str()) {
        return None;
    }
    if !has_grammar(path) {
        return Some(("no_grammar", Vec::new()));
    }
    let content = content()?;
    match tree_sitter_strategy::parse_outcome(path, &String::from_utf8_lossy(&content))? {
        ParseOutcome::Clean => None,
        ParseOutcome::TimedOut => Some(("parse_timeout", Vec::new())),
        ParseOutcome::Partial(lines) if has_definition => Some(("parse_partial", lines)),
        ParseOutcome::Partial(lines) => Some(("parse_failed", lines)),
    }
}

/// How a reason of `unanalysed_reason` reads in prose.
pub fn unanalysed_text(reason: &str) -> &'static str {
    match reason {
        "no_grammar" => "no grammar in this build",
        "minified" => "minified, so not read",
        "parse_timeout" => "parse timed out",
        "parse_partial" => "parsed with errors",
        "too_large" => "over the size cap",
        "embedded_code" => "its embedded code is not analysed",
        "unreadable" => "could not be read",
        "content_untraced" => "what reads its content is not traced",
        "not_traced" => "text, not traced as a reference",
        _ => "parse failed",
    }
}

pub fn fragment_file(path: Arc<str>, content: &str) -> Vec<Fragment> {
    for strategy in STRATEGIES.iter() {
        if strategy.can_handle(&path, content) {
            let fragments = strategy.fragment(Arc::clone(&path), content);
            if !fragments.is_empty() {
                return fragments;
            }
        }
    }

    Vec::new()
}

pub(crate) fn file_extension_lower(path: &str) -> String {
    path.rfind('.')
        .map(|dot| path[dot..].to_ascii_lowercase())
        .unwrap_or_default()
}

/// The fragment lines `start..=end` make, `None` when they are blank or not there.
fn fragment_of(
    path: &Arc<str>,
    lines: &[&str],
    (start, end): (u32, u32),
    kind: FragmentKind,
) -> Option<Fragment> {
    let held = lines.get(start.checked_sub(1)? as usize..end as usize)?;
    let mut snippet = held.join("\n");
    if snippet.trim().is_empty() {
        return None;
    }
    if !snippet.ends_with('\n') {
        snippet.push('\n');
    }
    let identifiers = extract_identifiers(&snippet, TOKENIZATION.fragment_min_identifier_length);
    Some(Fragment {
        id: FragmentId::new(Arc::clone(path), start, end),
        kind,
        content: Arc::from(snippet),
        identifiers,
        token_count: 0,
        symbol_name: None,
    })
}

fn trim_blank_lines(lines: &[&str], mut start: u32, mut end: u32) -> (u32, u32) {
    while start <= end
        && lines
            .get((start - 1) as usize)
            .is_none_or(|l| l.trim().is_empty())
    {
        start += 1;
    }
    while end >= start
        && lines
            .get((end - 1) as usize)
            .is_none_or(|l| l.trim().is_empty())
    {
        end -= 1;
    }
    (start, end)
}

/// Splits an over-long uncovered run into bounded chunks, preferring a blank
/// line as the cut point.
///
/// A gap used to become one fragment however long it was, so a file the grammar
/// extracts nothing from — a flat bash script, a `CMakeLists.txt`, any language
/// without a grammar — collapsed into a single whole-file chunk. Nothing
/// narrower could ever be selected, so a one-line diff rendered the entire file
/// as changed (#105, #107) and its unchanged remainder was unavailable as
/// context at any useful granularity.
///
/// Reuses the thresholds that already govern sub-fragmenting large definitions
/// (`sub_fragment_threshold_lines` / `sub_fragment_target_lines`) rather than
/// introducing a second size policy for the same question.
fn split_long_gap(lines: &[&str], start: u32, end: u32) -> Vec<(u32, u32)> {
    let threshold = PARSERS.sub_fragment_threshold_lines;
    let target = PARSERS.sub_fragment_target_lines.max(1);
    if end < start || end - start < threshold {
        return vec![(start, end)];
    }

    let is_blank = |ln: u32| {
        lines
            .get((ln - 1) as usize)
            .is_some_and(|l| l.trim().is_empty())
    };

    let mut out = Vec::new();
    let mut chunk_start = start;
    while chunk_start <= end {
        let ideal_end = (chunk_start + target - 1).min(end);
        // Prefer a blank line near the target so a chunk boundary lands between
        // logical blocks rather than mid-statement. Search a window of up to
        // half the target on either side, then fall back to the hard cut.
        let slack = (target / 2).max(1);
        let mut chunk_end = ideal_end;
        if ideal_end < end {
            let lo = ideal_end.saturating_sub(slack).max(chunk_start);
            let hi = (ideal_end + slack).min(end);
            if let Some(blank) = (lo..=hi).rev().find(|&ln| is_blank(ln)) {
                chunk_end = blank;
            }
        }
        // The remainder is too small to stand alone: fold it into this chunk
        // instead of emitting a stub.
        if end - chunk_end < PARSERS.min_fragment_lines {
            chunk_end = end;
        }
        out.push((chunk_start, chunk_end));
        chunk_start = chunk_end + 1;
    }
    out
}

fn create_code_gap_fragments(
    path: &Arc<str>,
    lines: &[&str],
    covered: &[(u32, u32)],
) -> Vec<Fragment> {
    let covered: FxHashSet<u32> = covered.iter().flat_map(|&(s, e)| s..=e).collect();
    let mut gaps: Vec<(u32, u32)> = Vec::new();
    for ln in (1..=lines.len() as u32).filter(|ln| !covered.contains(ln)) {
        match gaps.last_mut() {
            Some((_, end)) if *end + 1 == ln => *end = ln,
            _ => gaps.push((ln, ln)),
        }
    }
    gaps.into_iter()
        .flat_map(|(start, end)| split_long_gap(lines, start, end))
        .map(|(start, end)| trim_blank_lines(lines, start, end))
        .filter(|(start, end)| end + 1 >= start + PARSERS.min_fragment_lines)
        .filter_map(|span| fragment_of(path, lines, span, FragmentKind::Chunk))
        .collect()
}

/// A file's syntax tree, parsed once and asked where its nodes sit.
pub struct Syntax(tree_sitter::Tree);

impl Syntax {
    pub fn of_file(path: &str, content: &str) -> Option<Self> {
        parse_file(path, content).map(|(tree, _)| Self(tree))
    }

    /// The grammar's parent node kind and field of the node at `start..end`, as
    /// `kind/field`.
    pub fn position(&self, start: usize, end: usize) -> Option<String> {
        let node = self.0.root_node().descendant_for_byte_range(start, end)?;
        let parent = node.parent()?;
        let mut cursor = parent.walk();
        let child = parent
            .children(&mut cursor)
            .position(|c| c.id() == node.id());
        let field = child.and_then(|child| parent.field_name_for_child(child as u32));
        Some(format!("{}/{}", parent.kind(), field.unwrap_or("")))
    }
}
