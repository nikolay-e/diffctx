//! What a change did to a definition: its public surface, whether it moved verbatim, a signature that
//! changed, the schema files, and the commits that touched it.

use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::decide::cells::Cells;

use crate::run_provenance::state::ScoredState;

use diffctx_base::languages::runtime_of;

use diffctx_base::types::{Fragment, FragmentId};

use diffctx_occurrence::tokens::Names;

use super::MAX_REMOVED_NAMES_TRACED;
use super::MAX_SIGNATURE_LINES;
use super::dispatch::base_symbol;
use super::removed::{noted, read_or_note};

const SCHEMA_DIRECTORIES: &[&str] = &[
    "migrations",
    "migration",
    "schema",
    "schemas",
    "openapi",
    "swagger",
];

/// Names a data or API description file takes: `schema.json`,
/// `openapi.yaml`, `user.schema.json`. A script named for a schema is code.
const SCHEMA_FILE_STEMS: &[&str] = &["schema", "openapi", "swagger"];

const SCHEMA_DATA_EXTENSIONS: &[&str] = &["json", "yaml", "yml", "graphql", "graphqls", "sql"];

const SCHEMA_FILE_EXTENSIONS: &[&str] = &[
    ".sql",
    ".proto",
    ".graphql",
    ".graphqls",
    ".avsc",
    ".prisma",
];

/// The files of the definition's group that spell one of `names`, by path as the
/// answer prints it: what the token index holds, whatever a builder linked. A file
/// of no group has none; a group the run could not read is noted as a gap.
pub(super) fn spelling_files(
    state: &ScoredState,
    cells: &Cells,
    file: &str,
    names: &[String],
) -> Vec<String> {
    let Some(tokens) = diffctx_resolve::vocabulary::family::Group::of_name(file)
        .and_then(|group| noted(state, cells.group_tokens(state, group)))
    else {
        return Vec::new();
    };
    let wanted = Names::new(names.iter().map(String::as_str));
    tokens
        .spelling(&wanted)
        .into_iter()
        .map(|at| tokens.files()[at as usize].as_str().to_string())
        .collect()
}

/// The names a use of a definition the fragments hold could carry: its own, and the
/// last part of a qualified one (a method is called as `m`, not `A.m`).
pub(super) fn names_of(symbol: &str) -> Vec<String> {
    let name = base_symbol(symbol);
    let last = name.rsplit(['.', ':']).next().unwrap_or(name);
    let mut names = vec![name.to_string()];
    if last != name {
        names.push(last.to_string());
    }
    names
}

/// The definitions' own lines by literal name, then file.
pub(super) type OwnSpans<'a> = FxHashMap<&'a str, FxHashMap<&'a str, Vec<(u32, u32)>>>;

pub(super) fn own_spans(own: &[super::keys::OwnSpan]) -> OwnSpans<'_> {
    let mut spans = OwnSpans::default();
    for (file, name, lines) in own {
        let files = spans.entry(name.as_str()).or_default();
        files.entry(file.as_str()).or_default().push(*lines);
    }
    spans
}

/// Whether `line` of `file` is a definition of `name`'s own.
pub(super) fn covers(own: &OwnSpans<'_>, file: &str, name: &str, line: u32) -> bool {
    own.get(name)
        .and_then(|files| files.get(file))
        .is_some_and(|spans| spans.iter().any(|&(from, to)| (from..=to).contains(&line)))
}

/// Git refuses a pattern of about 31 KB, and a refused search is a lost read.
const PATTERN_BYTES: usize = 16 * 1024;

pub(super) type PatternOf = fn(&[&str]) -> String;

/// The patterns that between them search all of `names`, each of as many names as
/// stay under the bound; one name always forms a batch.
pub(super) fn patterns(mut names: &[&str], pattern_of: PatternOf) -> Vec<String> {
    let mut patterns = Vec::new();
    while !names.is_empty() {
        let (mut take, mut over) = (1_usize, names.len() + 1);
        while take + 1 < over {
            let probe = take.midpoint(over).min(take * 2);
            if pattern_of(&names[..probe]).len() <= PATTERN_BYTES {
                take = probe;
            } else {
                over = probe;
            }
        }
        let (batch, rest) = names.split_at(take);
        patterns.push(pattern_of(batch));
        names = rest;
    }
    patterns
}

/// The words of `text`, and what follows a name prefix inside one.
pub(super) fn opening_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !super::keys::word_char(c))
        .filter(|word| !word.is_empty())
        .flat_map(|word| {
            let suffixes = super::keys::NAME_PREFIXES.iter().flat_map(move |prefix| {
                word.match_indices(prefix)
                    .map(move |(at, _)| &word[at + prefix.len()..])
            });
            std::iter::once(word).chain(suffixes)
        })
}

/// Items keyed by the first word of what spells them, so a line is tested against
/// the items its own words open and never against all of them.
pub(super) struct ByWord<'a, T>(FxHashMap<&'a str, Vec<T>>);

impl<'a, T: Copy + Ord> ByWord<'a, T> {
    pub(super) fn of(spelled: impl IntoIterator<Item = (&'a str, T)>) -> Self {
        let mut keyed: FxHashMap<&str, Vec<T>> = FxHashMap::default();
        for (spelling, item) in spelled {
            let first = opening_words(spelling).next().unwrap_or("");
            keyed.entry(first).or_default().push(item);
        }
        Self(keyed)
    }

    /// The items `words` open, and those spelled with no word, each once, in order.
    pub(super) fn opened_by<'w>(&self, words: impl Iterator<Item = &'w str>) -> Vec<T> {
        let mut opened: Vec<T> = words
            .chain([""])
            .filter_map(|word| self.0.get(word))
            .flatten()
            .copied()
            .collect();
        opened.sort_unstable();
        opened.dedup();
        opened
    }
}

/// No runtime crosses from one to the other: a Kotlin test cannot run a
/// Swift function, and a Python name in a Kotlin file is not a call of it
/// (#458, #487).
pub(super) fn same_runtime(a: &str, b: &str) -> bool {
    let (ra, rb) = (runtime_of(a), runtime_of(b));
    ra.is_empty() || rb.is_empty() || ra == rb
}

pub(super) fn rel(state: &ScoredState, path: &str) -> String {
    diffctx_base::paths::display_rel_or_abs(&state.root_dir, Path::new(path))
}

/// The changed files, by the path the answer prints.
pub(super) fn changed_rels(state: &ScoredState) -> impl Iterator<Item = String> + '_ {
    state
        .changed_files
        .iter()
        .map(|p| rel(state, &p.to_string_lossy()))
}

/// The revision a range ends at, when it names one.
pub(super) fn head_of(range: Option<&str>) -> Option<String> {
    range
        .map(diffctx_snapshot::snapshot::split_diff_range)
        .and_then(|(_, head)| head)
}

/// The lines of the tree at the range's head that spell one of `needles`.
pub(super) fn spelled_lines(
    state: &ScoredState,
    diff_range: Option<&str>,
    needles: &[String],
) -> diffctx_snapshot::grep::Grepped<diffctx_snapshot::snapshot::Row> {
    read_or_note(
        state,
        diffctx_snapshot::grep::grep_lines(
            &state.root_dir,
            &state.run.source(),
            needles,
            head_of(diff_range).as_deref(),
        ),
    )
}

/// A consumer of [`spelled_lines`] in two halves: the needles it will search,
/// known when it plans, and what it makes of their rows. Consumers that plan
/// together announce their needles together, so the run searches them once.
pub(super) struct Search<'a, T> {
    needles: Vec<String>,
    read:
        Box<dyn FnOnce(diffctx_snapshot::grep::Grepped<diffctx_snapshot::snapshot::Row>) -> T + 'a>,
}

impl<'a, T> Search<'a, T> {
    pub(super) fn of(
        needles: Vec<String>,
        read: impl FnOnce(diffctx_snapshot::grep::Grepped<diffctx_snapshot::snapshot::Row>) -> T + 'a,
    ) -> Self {
        Self {
            needles,
            read: Box::new(read),
        }
    }

    /// Nothing to search: `answer` is the whole of it.
    pub(super) fn answered(answer: T) -> Self
    where
        T: 'a,
    {
        Self::of(Vec::new(), move |_| answer)
    }

    pub(super) fn needles(&self) -> &[String] {
        &self.needles
    }

    pub(super) fn read(self, state: &ScoredState, diff_range: Option<&str>) -> T {
        let rows = if self.needles.is_empty() {
            diffctx_snapshot::grep::Grepped::default()
        } else {
            spelled_lines(state, diff_range, &self.needles)
        };
        (self.read)(rows)
    }
}

/// Searches, once, what the consumers that plan now will ask [`spelled_lines`]
/// for: the run keeps the rows, and each consumer's read is answered from them.
pub(super) fn announce<'a>(
    state: &ScoredState,
    diff_range: Option<&str>,
    needles: impl IntoIterator<Item = &'a [String]>,
) {
    let all: Vec<String> = needles.into_iter().flatten().cloned().collect();
    if !all.is_empty() {
        spelled_lines(state, diff_range, &all);
    }
}

/// The files the search for the changed definitions' uses did not read that spell
/// one of their names: those the ignore rules withhold are counted on the run, and
/// the number outside the run's pathspecs is returned. What they say of a caller is
/// unknown, so a definition nothing read calls is not one nothing calls (gh#713,
/// fj#221).
pub(super) fn unread_namers(
    state: &ScoredState,
    diff_range: Option<&str>,
    mut names: Vec<String>,
) -> usize {
    names.sort_unstable();
    names.dedup();
    names.truncate(MAX_REMOVED_NAMES_TRACED);
    let grepped = read_or_note(
        state,
        diffctx_snapshot::grep::grep_code_words(
            &state.root_dir,
            &state.run.source(),
            &names,
            head_of(diff_range).as_deref(),
            1,
        ),
    );
    // A changed file the policy withholds is counted by the change set already.
    state.run.note_withheld(
        grepped
            .withheld
            .into_iter()
            .filter(|path| {
                let at = diffctx_base::paths::repo_join(&state.root_dir, path);
                !state.diffed_files.contains(&at)
            })
            .collect(),
    );
    let outside: FxHashSet<&str> = grepped
        .rows
        .iter()
        .map(|(path, _, _)| path.as_str())
        .filter(|path| {
            !diffctx_snapshot::source::in_scope(
                &state.root_dir,
                &diffctx_base::paths::repo_join(&state.root_dir, path),
                &state.scope,
            )
        })
        .collect();
    outside.len()
}

/// Files whose change no reader sees: a layout edit, and a file git renames byte
/// for byte (#593), whose stale namers are the stale list's.
pub(super) fn layout_files(state: &ScoredState) -> FxHashSet<&str> {
    let edited: FxHashSet<&str> = state.hunk_texts.iter().map(|h| h.path.as_str()).collect();
    state
        .change_classes
        .iter()
        .filter(|(_, class, _)| *class == diffctx_facts::change_class::ChangeClass::Layout)
        .map(|(p, _, _)| p.as_str())
        .chain(
            state
                .renamed_files
                .iter()
                .map(|(_, new)| new.as_str())
                .filter(|new| !edited.contains(new)),
        )
        .collect()
}

pub(super) fn lines_of(id: &FragmentId) -> String {
    format!("{}-{}", id.start_line, id.end_line)
}

/// Visibility the source states: `pub`, `export`, `public`, a Go
/// capitalised name. Python and Ruby state none, so no contract is claimed
/// for them rather than a guessed one.
pub(super) fn is_public(path: &str, symbol: Option<&str>, content: &str) -> bool {
    if path.ends_with(".go") {
        return symbol.is_some_and(|s| s.chars().next().is_some_and(|c| c.is_ascii_uppercase()));
    }
    let head = content.trim_start();
    // `pub(crate)`, `pub(super)` and `pub(in …)` reach no other crate.
    head.starts_with("pub ")
        || head.starts_with("export ")
        || head.starts_with("public ")
        || head.starts_with("module.exports")
        || head.starts_with("exports.")
}

/// Visibility a language states by convention instead of a keyword. `path` is
/// repository-relative; `owner` is the head of the class holding the definition.
/// - Python: no part of the module path and no part of the qualified name starts with
///   `_` (a dunder is public), or the definition is re-exported by a package, which
///   lifts the module's underscore only.
/// - TypeScript and JavaScript: a member of an exported class that is not
///   `private`, `protected` or `#`-named.
pub(super) fn is_public_by_convention(
    path: &str,
    symbol: Option<&str>,
    content: &str,
    owner: Option<&str>,
    reexported: bool,
) -> bool {
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    match ext {
        Some("py" | "pyi") => {
            let private = |part: &str| {
                part.starts_with('_')
                    && !(part.len() > 4 && part.starts_with("__") && part.ends_with("__"))
            };
            let module = Path::new(path).with_extension("");
            let module_public = !module
                .components()
                .any(|c| c.as_os_str().to_str().is_some_and(private));
            symbol.is_some_and(|s| !base_symbol(s).split('.').any(private))
                && (module_public || reexported)
        }
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs") => {
            let member = content.trim_start();
            owner.is_some_and(|head| {
                let head = head.trim_start();
                head.starts_with("export ")
                    && head.lines().next().is_some_and(|l| l.contains("class "))
            }) && !(member.starts_with("private ")
                || member.starts_with("protected ")
                || member.starts_with('#'))
        }
        _ => false,
    }
}

/// A literal a default holds: a boolean, a number or a string.
#[derive(PartialEq, Debug)]
enum Literal {
    Bool(bool),
    Number(f64),
    Text(String),
}

/// A text that fails to parse is a literal of another kind, not a failed read.
fn number(value: &str) -> Option<Literal> {
    if !value.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')) {
        return None;
    }
    match value.replace('_', "").parse::<f64>() {
        Ok(number) => Some(Literal::Number(number)),
        Err(_) => None,
    }
}

fn literal(value: &str) -> Option<Literal> {
    let value = value.trim();
    match value {
        "true" | "True" => return Some(Literal::Bool(true)),
        "false" | "False" => return Some(Literal::Bool(false)),
        _ => {}
    }
    if let Some(number) = number(value) {
        return Some(number);
    }
    let quote = value
        .chars()
        .next()
        .filter(|q| matches!(q, '"' | '\'' | '`'))?;
    let inner = value.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(quote) && !inner.contains('\\')).then(|| Literal::Text(inner.to_string()))
}

/// The `name: literal` and `name = literal` pairs a line spells: keys of an object
/// or dict, keyword arguments, parameter defaults, annotated or plain assignments.
fn literal_bindings(line: &str) -> Vec<(&str, Literal)> {
    let bytes = line.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let mut found = Vec::new();
    for (at, &b) in bytes.iter().enumerate() {
        let single = match b {
            b'=' => {
                at > 0
                    && !b"=!<>+-*/%&|^:".contains(&bytes[at - 1])
                    && !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
            }
            b':' => bytes.get(at + 1) != Some(&b':') && (at == 0 || bytes[at - 1] != b':'),
            _ => false,
        };
        if !single {
            continue;
        }
        let before = line[..at].trim_end().trim_end_matches(['"', '\'']);
        let start = before.len()
            - before
                .chars()
                .rev()
                .take_while(|c| c.is_ascii() && word(*c as u8))
                .count();
        let name = &before[start..];
        if name.is_empty() {
            continue;
        }
        let rest = line[at + 1..].trim_start();
        let end = if rest.starts_with(['"', '\'', '`']) {
            let quote = &rest[..1];
            rest[1..].find(quote).map_or(rest.len(), |i| i + 2)
        } else {
            rest.find([',', ';', ')', '}', ']', '#'])
                .unwrap_or(rest.len())
        };
        let value = rest[..end].split("//").next().unwrap_or("");
        if let Some(literal) = literal(value) {
            found.push((name, literal));
        }
    }
    found
}

/// Whether a run of the hunks changed a literal bound to a name: the same name
/// holds a different boolean, number or string after the edit.
pub(super) fn literal_default_flipped(hunks: &[&diffctx_base::changed_lines::HunkText]) -> bool {
    hunks.iter().any(|h| {
        let after: Vec<_> = h.added.iter().flat_map(|l| literal_bindings(l)).collect();
        h.removed
            .iter()
            .flat_map(|l| literal_bindings(l))
            .any(|(name, old)| {
                after.iter().any(|(n, new)| *n == name && *new != old)
                    && !after.iter().any(|(n, new)| *n == name && *new == old)
            })
    })
}

/// An added run whose lines, blank ones aside, are a run removed elsewhere in
/// the same file: the definition moved, its text and indentation did not.
pub(super) fn moved_verbatim(
    run: &diffctx_base::changed_lines::HunkText,
    hunks: &[diffctx_base::changed_lines::HunkText],
) -> bool {
    // Compared line by line, never collected: a new file is one run, asked about once for each of
    // the definitions in it.
    fn text(lines: &[String]) -> impl Iterator<Item = &str> {
        lines
            .iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.trim_end())
    }
    run.removed.is_empty()
        && text(&run.added).next().is_some()
        && hunks.iter().any(|h| {
            h.added.is_empty() && h.path == run.path && text(&h.removed).eq(text(&run.added))
        })
}

/// Whether a definition's hunks are only a formatter's or a move. The
/// formatter's verdict (`h.layout`) stands whatever the hashes say; a moved
/// line is no verdict on a definition whose own tokens its cell found changed
/// (two decorators swapped, two statements exchanged).
pub(super) fn set_aside_by_hunks(
    hunks: &[&diffctx_base::changed_lines::HunkText],
    texts: &[diffctx_base::changed_lines::HunkText],
    cell: Option<&crate::decide::changed::Changed>,
) -> bool {
    let tokens_changed = cell
        .and_then(|def| def.delta)
        .is_some_and(|d| d.signature || d.body || d.visibility || d.decorators);
    !hunks.is_empty()
        && hunks
            .iter()
            .all(|h| h.layout || (!tokens_changed && moved_verbatim(h, texts)))
}

pub(super) fn is_schema_file(path: &str) -> bool {
    // A test named for the schema it checks is not a schema.
    if diffctx_base::testfiles::is_test_path(Path::new(path)) {
        return false;
    }
    let lower = path.to_lowercase();
    if SCHEMA_FILE_EXTENSIONS
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        return true;
    }
    let p = Path::new(&lower);
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    let in_schema_dir = p.parent().is_some_and(|d| {
        d.components()
            .any(|c| SCHEMA_DIRECTORIES.contains(&c.as_os_str().to_str().unwrap_or("")))
    });
    // A migration is code by extension and a schema by where it lives; so is
    // the Rails schema dump. A bare `versions/` is not one (`.yarn/versions`),
    // alembic's is named whole.
    let in_db = |name: &str| {
        p.parent()
            .and_then(|d| d.file_name())
            .is_some_and(|d| d == name)
    };
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    // Prose and tables beside the migrations (a plan, an inventory) are no
    // schema (#463).
    let prose = matches!(
        ext,
        "md" | "markdown" | "rst" | "txt" | "adoc" | "tsv" | "csv"
    );
    let migration = !prose
        && p.components()
            .any(|c| matches!(c.as_os_str().to_str(), Some("migrations" | "migration")))
        || lower.contains("/alembic/versions/")
        || lower.contains("db/migrate/")
        || (in_db("db") && matches!(stem, "schema" | "structure"));
    if migration {
        return true;
    }
    if !SCHEMA_DATA_EXTENSIONS.contains(&ext) {
        return false;
    }
    let file = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    in_schema_dir
        || file
            .split('.')
            .any(|part| SCHEMA_FILE_STEMS.contains(&part))
}

/// A fragment without its decorators. The decorator belongs to the fragment
/// (Python `@app.route(…, methods={"GET"})`, a TS `@Component({…})`) but not
/// to the declaration: `export` comes after it, and a `{` in it would end the
/// declaration's head before the signature began.
pub(super) fn without_decorators(content: &str) -> &str {
    let mut rest = content;
    while let Some(line) = rest.lines().next() {
        let t = line.trim_start();
        if !(t.is_empty() || t.starts_with('@')) {
            break;
        }
        rest = rest.get(line.len() + 1..).unwrap_or("");
    }
    rest
}

/// The declaration a caller depends on: from the definition's first line
/// through the one that opens its body (`{`, `=>`, a trailing `:`), cut
/// there, so a body on the same line is not part of it.
pub(super) fn declaration_head(content: &str) -> String {
    let mut head = Vec::new();
    for line in without_decorators(content)
        .lines()
        .take(MAX_SIGNATURE_LINES)
    {
        if let Some(at) = line.find("=>") {
            head.push(&line[..at + 2]);
            break;
        }
        if let Some(at) = line.find('{') {
            head.push(&line[..=at]);
            break;
        }
        head.push(line);
        if line.trim_end().ends_with(':') || line.trim_end().ends_with(';') {
            break;
        }
    }
    head.join("\n")
}

/// The base side's text of the files whose public signatures impact compares,
/// read through the analysis' base reader and kept: the check of each public
/// symbol read the same few files again and again. Only a read that succeeded
/// is kept, so a failure is met again as the first one was.
pub(super) struct BaseTexts<'a> {
    root: &'a Path,
    source: diffctx_snapshot::source::Source,
    texts: std::cell::RefCell<FxHashMap<String, std::rc::Rc<str>>>,
}

impl<'a> BaseTexts<'a> {
    pub(super) fn new(root: &'a Path, base: diffctx_snapshot::source::Source) -> Self {
        Self {
            root,
            source: base,
            texts: std::cell::RefCell::default(),
        }
    }

    /// `Ok(None)`: the base has no such file.
    fn read(&self, rel_path: &str) -> diffctx_snapshot::snapshot::Result<Option<std::rc::Rc<str>>> {
        if let Some(text) = self.texts.borrow().get(rel_path) {
            return Ok(Some(text.clone()));
        }
        let Some(text) = self.source.read_lossy(&self.root.join(rel_path))? else {
            return Ok(None);
        };
        let text: std::rc::Rc<str> = text.into();
        self.texts
            .borrow_mut()
            .insert(rel_path.to_string(), text.clone());
        Ok(Some(text))
    }
}

/// Whether an exported symbol's declaration moved: its head is looked for in
/// the file at the base revision, whitespace-insensitively. A body-only edit
/// is what the callers list already says, and a contracts section repeated
/// on every refactor teaches the reader to skip it (#325). A file the base
/// does not have is new, and every export in it is a new contract.
pub(super) fn signature_changed(
    state: &ScoredState,
    base_texts: &BaseTexts,
    core: &Fragment,
) -> bool {
    base_lacks(state, base_texts, core, declaration_head)
}

/// Whether the contract of a tool an agent protocol publishes moved: its
/// declaration, return annotation included, and the docstring the agent reads
/// as its description.
pub(super) fn tool_contract_changed(
    state: &ScoredState,
    base_texts: &BaseTexts,
    core: &Fragment,
) -> bool {
    base_lacks(state, base_texts, core, |content| {
        let body = without_decorators(content);
        let head = declaration_head(body);
        let doc = docstring_after(body, head.lines().count());
        format!("{head}\n{doc}")
    })
}

/// The leading string literal of the body that follows the `skip` lines of a
/// declaration: the whole of a triple-quoted one, the line of any other.
fn docstring_after(content: &str, skip: usize) -> String {
    let mut lines = content
        .lines()
        .skip(skip)
        .skip_while(|l| l.trim().is_empty());
    let Some(first) = lines.next() else {
        return String::new();
    };
    let opened = first
        .trim_start()
        .trim_start_matches(['r', 'u', 'b', 'R', 'U', 'B']);
    let Some(quote) = ["\"\"\"", "'''"]
        .into_iter()
        .find(|q| opened.starts_with(q))
    else {
        return if opened.starts_with(['"', '\'']) {
            first.to_string()
        } else {
            String::new()
        };
    };
    let mut doc = vec![first];
    if !opened[quote.len()..].contains(quote) {
        for line in lines {
            doc.push(line);
            if line.contains(quote) {
                break;
            }
        }
    }
    doc.join("\n")
}

/// Whether `surface` of the definition, read at its head, is absent from the
/// file at the base revision, whitespace-insensitively; a base that cannot be
/// read, or has no such file, says the surface is new.
fn base_lacks(
    state: &ScoredState,
    base_texts: &BaseTexts,
    core: &Fragment,
    surface: impl Fn(&str) -> String,
) -> bool {
    let rel_path = rel(state, core.path());
    let old = match base_texts.read(&rel_path) {
        Ok(Some(old)) => old,
        Ok(None) => return true,
        Err(e) => {
            state.run.note(diffctx_snapshot::resource::reason_for(&e));
            return true;
        }
    };
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let head = squash(&surface(&core.content));
    head.is_empty() || !squash(&old).contains(&head)
}

/// `(base, head)` for blame: a two-sided range as given, a single revision
/// against HEAD (its commits are `rev..HEAD`), nothing for the working tree.
pub(super) fn commit_bounds(diff_range: Option<&str>) -> Option<(String, String)> {
    let range = diff_range?;
    if range == "HEAD" {
        return None;
    }
    match diffctx_snapshot::snapshot::split_diff_range(range) {
        (Some(base), Some(head)) => Some((base, head)),
        (None, None) => Some((range.to_string(), "HEAD".to_string())),
        _ => None,
    }
}

/// Distinct commits of the range that touched the fragment's lines. The
/// line log follows the span back through the range, so a commit whose
/// lines a later one overwrote still counts; blame at the head would not
/// see it.
pub(super) fn commits_touching(
    state: &ScoredState,
    base: &str,
    head: &str,
    frag: &Fragment,
) -> usize {
    let rel_path = rel(state, frag.path());
    let span = format!("{},{}:{}", frag.id.start_line, frag.id.end_line, rel_path);
    let range = format!("{base}..{head}");
    let Ok(out) = diffctx_snapshot::snapshot::run_git(
        &state.root_dir,
        &["log", "--format=%H", "--no-patch", "-L", &span, &range],
    ) else {
        return 0;
    };
    out.lines()
        .map(str::trim)
        .filter(|l| (l.len() == 40 || l.len() == 64) && l.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect::<FxHashSet<_>>()
        .len()
}
