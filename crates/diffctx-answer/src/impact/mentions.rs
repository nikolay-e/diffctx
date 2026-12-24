//! Path mentions: text that names a repository path, and the kind of place it
//! sits in.
//!
//! A mention is classified by where it is written, not by what it names:
//!
//! - `code`: a string or an identifier of a source file;
//! - `config`: a value of a structured config (YAML, JSON, TOML, INI, `.env`);
//! - `command`: a line that starts a program: a shell script, a `Dockerfile`, a
//!   `Makefile`, a CI step's `run:`, a `subprocess` call;
//! - `prose`: a document, a patch, a comment, a sentence in a string;
//! - `data`: rows of a table or a log, and files no tool reads by extension;
//! - `ignore_list`: an ignore or attribute file, which selects paths and reads
//!   none of them.
//!
//! The first three read the path (`Class::reads`): the change breaks them. The
//! others only talk about it. The family that reads a file settles a pointer it
//! holds from the file's own directory (`Cell::pointers_to`), and its answer
//! overrules the text's: a line the family resolved elsewhere names nothing here.

pub(super) mod spelling;
mod twin;

use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};
use schemars::JsonSchema;
use serde::Serialize;

use super::callers::{extension, is_code_file, is_document};
use super::changes::{changed_rels, spelled_lines};
use super::output::{PathReference, StaleReference};
use super::removed::{
    MAX_NAMED_BY, MAX_NAMED_BY_PER_TARGET, MAX_STALE_PER_TARGET, MAX_STALE_REFERENCES,
    PROJECT_MANIFESTS, noted, read_or_note,
};
use super::{Cells, ScoredState};
use spelling::{Reader, Spellings};
pub(super) use twin::twin_references;

/// The kind of place a path is mentioned in.
#[derive(Serialize, JsonSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// A string or an identifier of a source file.
    Code,
    /// A value of a structured config.
    Config,
    /// A line that starts a program.
    Command,
    /// A document, a patch, a comment, a sentence.
    Prose,
    /// Rows of data, a log, a file no tool reads.
    Data,
    /// An ignore or attribute file: it selects paths and reads none.
    IgnoreList,
}

impl Class {
    /// Whether a change to the named file breaks the mention.
    pub(super) const fn reads(self) -> bool {
        matches!(self, Self::Code | Self::Config | Self::Command)
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Config => "config",
            Self::Command => "command",
            Self::Prose => "prose",
            Self::Data => "data",
            Self::IgnoreList => "ignore_list",
        }
    }
}

/// The place `text` (a line of `path`, or none: the place alone) sits in. `token`
/// is the mention itself, which tells a sentence about a path from a value that
/// is one.
pub(super) fn class_of(
    root_dir: &Path,
    source: &diffctx_snapshot::source::Source,
    path: &str,
    text: &str,
    token: Option<&str>,
) -> Class {
    if selects_paths(path) {
        Class::IgnoreList
    } else if is_data(root_dir, source, path) {
        Class::Data
    } else if is_document(path)
        || (commented_in(path, text) && comment_syntax_known(path))
        || prints_a_name(text)
        || (!is_code_file(path) && token.is_some_and(|t| is_prose_about(text, t)))
    {
        Class::Prose
    } else if on_a_command_line(path, text) {
        Class::Command
    } else if is_code_file(path) {
        Class::Code
    } else {
        Class::Config
    }
}

/// Whether the file's language, a config or a script says which lines are comments.
/// A source in a language nothing here reads (a `.jsonnet`) has none: its `//` or `#`
/// line may be code, and a path spelled there is named, not set aside.
fn comment_syntax_known(path: &str) -> bool {
    extension(path).is_empty()
        || is_code_file(path)
        || is_config_file(path)
        || diffctx_base::languages::get_language_for_file(path).is_some()
}

/// A line that prints words (`echo lib.sh is mentioned`) names the path to the
/// reader of the output, not to the shell; a redirect or a pipe makes it a use.
fn prints_a_name(text: &str) -> bool {
    let line = text.trim_start();
    (line.starts_with("echo ") || line.starts_with("printf ")) && !line.contains(['>', '|'])
}

/// Words a line that starts a program holds: a line that spells a path without
/// one of them only talks about it.
const RUNNERS: &[&str] = &[
    "run",
    "bash",
    "sh",
    "exec",
    "execa",
    "spawn",
    "subprocess",
    "popen",
    "system",
    "check_output",
    "check_call",
    "call",
    "node",
    "python",
    "python3",
    "ruby",
    "perl",
    "source",
    "invoke",
    "which",
    "execsync",
    "execfilesync",
    "spawnsync",
];

/// The extensions of files a command line starts by their path: a piece that
/// ends in one is a path, not a word of the line (`gen.sh` holds no `sh`).
const SCRIPT_EXTENSIONS: &[&str] = &[
    "sh", "bash", "zsh", "py", "js", "mjs", "cjs", "rb", "pl", "ts",
];

pub(super) fn starts_a_program(text: &str) -> bool {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '/' | '-')))
        .map(str::to_lowercase)
        .any(|piece| {
            if RUNNERS.contains(&piece.as_str()) {
                return true;
            }
            let path_like = piece.contains('/')
                || piece
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| SCRIPT_EXTENSIONS.contains(&ext));
            !path_like && piece.split('.').any(|word| RUNNERS.contains(&word))
        })
}

/// The keys of a config whose value is a command line.
const COMMAND_KEYS: &[&str] = &[
    "run:",
    "script:",
    "command:",
    "commands:",
    "entrypoint:",
    "cmd:",
    "exec:",
];

/// Whether a config's `key` holds a command line.
pub(super) fn takes_a_command(key: &str) -> bool {
    COMMAND_KEYS
        .iter()
        .any(|k| k.strip_suffix(':') == Some(key))
}

fn on_a_command_line(path: &str, text: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let shell_like = matches!(
        extension(path).as_str(),
        "sh" | "bash" | "zsh" | "ksh" | "mk"
    ) || name.starts_with("dockerfile")
        || name.starts_with("containerfile")
        || matches!(name.as_str(), "makefile" | "gnumakefile" | "justfile");
    let line = text.trim_start().trim_start_matches("- ");
    shell_like
        || COMMAND_KEYS.iter().any(|key| line.starts_with(key))
        || (is_code_file(path) && starts_a_program(text))
}

/// How a line can name a path: the strongest first, so a line naming two
/// targets is attributed to the one it names most exactly.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Naming {
    FullPath,
    RelativePath,
    Module,
    UniqueBasename,
    /// The program a script is installed as, run from outside the repository.
    Installed,
}

fn normalize_rel(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn without_extension(path: &str) -> &str {
    match path.rfind('.') {
        Some(dot) if !path[dot..].contains('/') && dot > path.rfind('/').map_or(0, |s| s + 1) => {
            &path[..dot]
        }
        _ => path,
    }
}

/// How `token`, found in `referrer`, names `target` — or `None` when it is a
/// different name that merely shares a basename or a word (#369, #383).
pub(super) fn naming(
    token: &str,
    referrer: &str,
    target: &str,
    unique_basename: bool,
    root: &str,
    tree: &FxHashSet<String>,
) -> Option<Naming> {
    // `chart/ci/../templates/x.yaml` is `chart/templates/x.yaml`.
    let tidied;
    let token = if token.contains("/.") && !token.starts_with(['/', '~', '$']) {
        tidied = spelling::tidy(token);
        tidied.as_str()
    } else {
        token
    };
    let trimmed = token.trim_start_matches("./");
    let dir = referrer.rsplit_once('/').map_or("", |(d, _)| d);
    // A relative path is the file beside the mention when the tree has one
    // (`svc/Dockerfile` copying `.agents/X` reads `svc/.agents/X`); only without
    // it is the path the root's (#673).
    if !dir.is_empty() && !token.starts_with(['/', '~', '$']) && !token.ends_with('/') {
        let joined = normalize_rel(&format!("{dir}/{token}"));
        if tree.contains(&joined) && joined != target && joined != without_extension(target) {
            return None;
        }
    }
    // A file at the root is spelled by its bare name, which names any file
    // of that name: `svc/tests` reading `"AGENTS.md"` reads `svc/AGENTS.md`
    // (#644), and `"/../AGENTS.md"` is a probe string, not the root's.
    // Behind a prefix it is the root's only from the repository's own path
    // or one mount point or variable: `$HOME/other/README.md` and
    // `/home/x/elsewhere/README.md` are other trees' files (#673).
    let anchored = || {
        token
            .strip_suffix(target)
            .and_then(|p| p.strip_suffix('/'))
            .is_some_and(|prefix| {
                prefix == root
                    || if target.contains('/') {
                        // A relative prefix is a directory of the tree: `svc/` +
                        // the target is the file of `svc`, never the root's. The
                        // root's own name is the exception: a Windows path
                        // (`\\?\C:\repo/bin/x.sh`) reaches here cut at its last
                        // backslash, leaving `repo/bin/x.sh`.
                        prefix.starts_with(['/', '~', '$'])
                            || (!prefix.is_empty() && root.rsplit('/').next() == Some(prefix))
                    } else {
                        !prefix.trim_start_matches('/').contains('/')
                            && !matches!(prefix, "~" | "$HOME" | "${HOME}")
                    }
            })
    };
    if (target.contains('/') || unique_basename) && (trimmed == target || anchored()) {
        return Some(Naming::FullPath);
    }
    // A bare file name is first the file beside the mention, as a relative link
    // reads it (#670); a name ending in `/` is a directory and no file (#725).
    let beside = !token.contains('/') && token == target.rsplit('/').next().unwrap_or(target);
    if !token.ends_with('/') && (token.contains('/') || beside) {
        let joined = normalize_rel(&format!("{dir}/{token}"));
        if joined == target || joined == without_extension(target) {
            return Some(Naming::RelativePath);
        }
    }
    // A path spelled from a directory that encloses the referrer's: a chart's
    // `templates/rules.yaml` in its `ci/` script, a package's `src/app.ts` in
    // its docs.
    if token.contains('/') && !token.starts_with(['.', '/', '~', '$']) {
        let mut up = dir;
        while let Some((parent, _)) = up.rsplit_once('/') {
            if target
                .strip_prefix(parent)
                .and_then(|rest| rest.strip_prefix('/'))
                == Some(token)
            {
                return Some(Naming::RelativePath);
            }
            up = parent;
        }
    }
    // A Python relative import: `.probes` is the sibling module, each
    // further dot one package up.
    let dots = token.chars().take_while(|c| *c == '.').count();
    if dots > 0 && !token.contains('/') {
        let rest = &token[dots..];
        let mut base = dir.to_string();
        for _ in 1..dots {
            base = base
                .rsplit_once('/')
                .map_or(String::new(), |(d, _)| d.to_string());
        }
        let module = normalize_rel(&format!("{base}/{}", rest.replace('.', "/")));
        let target_module = without_extension(target);
        if !rest.is_empty()
            && (module == target_module || format!("{module}/__init__") == target_module)
        {
            return Some(Naming::RelativePath);
        }
    }
    // `pkg.probes` / `pkg/probes`: a module path of at least two segments
    // that the target's path ends with.
    let module = without_extension(target);
    let segments: Vec<&str> = module.split('/').collect();
    for take in 2..=segments.len() {
        let tail = &segments[segments.len() - take..];
        let dotted = tail.join(".");
        let slashed = tail.join("/");
        if token == dotted || token.starts_with(&format!("{dotted}.")) || trimmed == slashed {
            return Some(Naming::Module);
        }
    }
    let basename = target.rsplit('/').next().unwrap_or(target);
    (unique_basename && basename.contains('.') && trimmed == basename)
        .then_some(Naming::UniqueBasename)
}

pub(super) fn basename_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// What a search for the paths `targets` takes: the repository root as a
/// token spells it, how many files share each basename, and the needles, each
/// path and its basename, and the tree's paths.
pub(super) fn path_search(
    state: &ScoredState,
    targets: &[String],
) -> (
    String,
    FxHashMap<String, usize>,
    Vec<String>,
    FxHashSet<String>,
) {
    let mut basenames: FxHashMap<String, usize> = FxHashMap::default();
    let tree: FxHashSet<String> =
        read_or_note(state, state.run.source().list_paths(&state.root_dir))
            .into_iter()
            .collect();
    for p in &tree {
        *basenames.entry(basename_of(p)).or_default() += 1;
    }
    let mut needles: Vec<String> = targets
        .iter()
        .flat_map(|t| [t.clone(), basename_of(t)])
        .collect();
    needles.sort();
    needles.dedup();
    (
        state.root_dir.to_string_lossy().replace('\\', "/"),
        basenames,
        needles,
        tree,
    )
}

/// The directories the change emptied: a path that names one (`path: apps/pricing`,
/// `kustomize build apps/pricing`) is as stale as one naming a file of it. A
/// top-level directory is no target: its bare name is a common word.
fn gone_directories(targets: &[(String, String)], tree: &[String]) -> Vec<(String, String)> {
    let mut gone: Vec<(String, String)> = Vec::new();
    let held =
        |dir: &str| (tree.iter()).any(|p| p.strip_prefix(dir).is_some_and(|r| r.starts_with('/')));
    for (old, kind) in targets {
        for (at, _) in old.match_indices('/') {
            let (dir, tail) = old.split_at(at);
            if !dir.contains('/') || gone.iter().any(|(d, _)| d == dir) || held(dir) {
                continue;
            }
            let kind = kind
                .strip_prefix("renamed to ")
                .and_then(|new| new.strip_suffix(tail))
                .map_or_else(|| kind.clone(), |new_dir| format!("renamed to {new_dir}"));
            gone.push((dir.to_string(), kind));
        }
    }
    gone
}

/// What still names a path the change deleted or renamed, in the tree the
/// change leaves behind: the range's head, or the working tree.
pub(super) fn stale_references(
    state: &ScoredState,
    cells: &Cells,
    diff_range: Option<&str>,
) -> (Vec<StaleReference>, usize) {
    let mut targets: Vec<(String, String)> = state
        .deleted_files
        .iter()
        .map(|d| (d.clone(), "deleted".to_string()))
        .collect();
    targets.extend(
        state
            .renamed_files
            .iter()
            .map(|(old, new)| (old.clone(), format!("renamed to {new}"))),
    );
    if targets.is_empty() {
        return (Vec::new(), 0);
    }
    let root = state.root_dir.to_string_lossy().replace('\\', "/");
    let tree = read_or_note(state, state.run.source().list_paths(&state.root_dir));
    let directories = gone_directories(&targets, &tree);
    let directory_names: FxHashSet<String> = directories.iter().map(|(d, _)| d.clone()).collect();
    targets.extend(directories);
    let tree_set: FxHashSet<String> = tree.iter().cloned().collect();
    let surviving: FxHashSet<String> = tree
        .iter()
        .filter_map(|p| p.rsplit('/').next().map(str::to_string))
        .collect();
    let mut sharing: FxHashMap<&str, usize> = FxHashMap::default();
    for (target, _) in &targets {
        *sharing
            .entry(target.rsplit('/').next().unwrap_or(target))
            .or_default() += 1;
    }
    // The files the family's own base bindings land on each target: what its
    // import resolver found there, which no spelling of the module name decides.
    let landed: FxHashMap<&str, FxHashSet<String>> = targets
        .iter()
        .filter_map(|(target, _)| {
            let found = noted(
                state,
                cells.of(target)?.importers_of(target, &state.deleted_files),
            )?;
            Some((target.as_str(), found.into_iter().collect()))
        })
        .collect();
    let mut needles: Vec<String> = Vec::new();
    for (target, _) in &targets {
        needles.push(target.clone());
        if directory_names.contains(target) {
            continue;
        }
        if let Some(name) = Path::new(target).file_name().and_then(|n| n.to_str()) {
            needles.push(name.to_string());
        }
        // A module is named without its extension (`from pkg.probes import`).
        if is_code_file(target) {
            needles.extend(
                Path::new(target)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::to_string),
            );
        }
    }
    let mut spellings = Spellings::of(&state.root_dir, state.run.source());
    let paths: Vec<String> = targets.iter().map(|(t, _)| t.clone()).collect();
    needles.extend(spellings.needles(&paths, Reader::Stale));
    let words: Vec<Vec<String>> = paths.iter().map(|t| spellings.words(t)).collect();
    needles.sort();
    needles.dedup();
    let grepped = spelled_lines(state, diff_range, &needles);
    state.run.note_withheld(grepped.withheld);
    let lines = grepped.rows;
    let source = state.run.source();
    let renamed_to: FxHashSet<&str> = state
        .renamed_files
        .iter()
        .map(|(_, new)| new.as_str())
        .collect();
    let mut found = Vec::new();
    let mut per_target: FxHashMap<&str, usize> = FxHashMap::default();
    let mut omitted = 0;
    // A line this change wrote about the deletion is its author's record of
    // it — a changelog entry, a note, a comment — not a reference it missed;
    // a code line it wrote still is one (#456).
    let written: FxHashSet<(&str, &str)> = state
        .hunk_texts
        .iter()
        .flat_map(|h| h.added.iter().map(move |l| (h.path.as_str(), l.trim())))
        .collect();
    for (path, line, text) in state.run.bounded(&lines) {
        if renamed_to.contains(path.as_str()) {
            continue;
        }
        if written.contains(&(path.as_str(), text.trim()))
            && (!is_code_file(path) || commented(text))
        {
            continue;
        }
        let spelled = spellings.line(path, text);
        let tokens = Spellings::tokens(path, &spelled);
        let spellings = &spellings;
        let surviving = &surviving;
        let tree_set = &tree_set;
        let targets = &targets;
        let words = &words;
        let sharing = &sharing;
        let landed = &landed;
        let directory_names = &directory_names;
        let root = root.as_str();
        // A module name in a file the family binds is that family's: it names the
        // deleted module only where the family's imports landed on it, and
        // `app.config` of an object is no module (#660).
        let bound = cells.of(path).is_some_and(|cell| cell.is_bound(path));
        let best = tokens
            .iter()
            .flat_map(|token| {
                targets
                    .iter()
                    .zip(words)
                    .filter(|((t, _), words)| {
                        t != path && words.iter().any(|word| token.contains(word.as_str()))
                    })
                    .filter_map(move |((t, kind), _)| {
                        let basename = t.rsplit('/').next().unwrap_or(t);
                        // A directory is spelled with its slash too (`COPY apps/pricing/
                        // /dst`, `paths: apps/pricing/**`).
                        let token: &str = if directory_names.contains(t) {
                            token.trim_end_matches('/')
                        } else {
                            token
                        };
                        let unique = !surviving.contains(basename) && sharing[basename] == 1;
                        spellings
                            .naming(token, path, t, unique, root, tree_set, Reader::Stale)
                            .filter(|n| {
                                !(bound && *n == Naming::Module)
                                    || landed.get(t.as_str()).is_some_and(|f| f.contains(path))
                            })
                            .map(|n| (n, std::cmp::Reverse(t.len()), t, kind))
                    })
            })
            .min();
        let Some((_, _, target, kind)) = best else {
            continue;
        };
        let count = per_target.entry(target.as_str()).or_default();
        if *count >= MAX_STALE_PER_TARGET || found.len() >= MAX_STALE_REFERENCES {
            omitted += 1;
            continue;
        }
        *count += 1;
        found.push(StaleReference {
            path: path.clone(),
            line: *line,
            target: target.clone(),
            kind: kind.clone(),
            class: class_of(&state.root_dir, &source, path, text, None),
        });
    }
    (found, omitted)
}

/// An `import`, `from … import` or `export … from` line.
pub(super) fn is_import_line(code: &str) -> bool {
    let head = code.trim_start();
    head.starts_with("import ")
        || head.starts_with("from ")
        || (head.starts_with("export ") && head.contains(" from "))
}

/// Whether the resolver binds a file's imports: a Python or a JavaScript,
/// TypeScript or HTML file.
pub(super) fn reads_imports(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "py" | "pyi"
                    | "js"
                    | "jsx"
                    | "ts"
                    | "tsx"
                    | "mjs"
                    | "cjs"
                    | "mts"
                    | "cts"
                    | "html"
                    | "htm"
            )
        })
}

/// `--flag path` in a shell line and `*p` in C are code, not comments.
pub(super) fn commented(text: &str) -> bool {
    let t = text.trim_start();
    ["#", "//", "/*", "* "].iter().any(|m| t.starts_with(m)) || t == "*"
}

/// `commented`, read as the file's language reads it: a `#` opens a comment in a
/// script or a config, and a directive, an attribute or a macro in C, Rust and
/// Swift (`#define X "name"`, `#[cfg(feature = "x")]`, `#externalMacro`) and an
/// attribute in PHP (`#[DataProvider('Calc::cases')]`); `--` opens one in SQL, Lua
/// and Haskell, `(*` in ML, `<!--` in markup.
pub(super) fn commented_in(path: &str, text: &str) -> bool {
    let hash_is_code = matches!(
        extension(path).as_str(),
        "c" | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "hxx"
            | "m"
            | "mm"
            | "rs"
            | "swift"
            | "cs"
    );
    let t = text.trim_start();
    let attribute =
        matches!(extension(path).as_str(), "php" | "phtml" | "inc") && t.starts_with("#[");
    let opens = match extension(path).as_str() {
        "sql" | "lua" | "hs" | "ada" => Some("--"),
        "ml" | "mli" | "pas" => Some("(*"),
        "html" | "htm" | "xhtml" | "xml" | "svg" | "vue" | "svelte" | "astro" => Some("<!--"),
        _ => None,
    };
    opens.is_some_and(|m| t.starts_with(m))
        || (!((hash_is_code && t.starts_with('#')) || attribute) && commented(text))
}

/// An ignore or attribute file lists paths to include or exclude them; it
/// reads none of their content (#682).
pub(super) fn selects_paths(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    (name.starts_with('.') && name.ends_with("ignore"))
        || name == ".gitattributes"
        || path.ends_with(".diffctx/ignore")
}

/// pip reads `requirements.txt`, `requirements-dev.txt`, `dev-requirements.txt`,
/// `requirements/base.txt` and the `constraints` kin by their names.
fn is_pip_manifest(path: &str) -> bool {
    let lower = path.to_lowercase();
    ["requirements", "constraints"]
        .iter()
        .any(|word| lower.contains(word))
}

/// Rows of data, logs and notes: an extension that says nothing reads them.
/// A `.txt` is one unless a tool reads it by its name: the language table
/// knows `CMakeLists.txt`, and pip's manifests are named by `is_pip_manifest`.
pub(super) fn has_data_extension(path: &str) -> bool {
    match extension(path).as_str() {
        "csv" | "tsv" | "log" | "jsonl" | "ndjson" => true,
        "txt" => {
            let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
            !diffctx_base::languages::FILENAME_TO_LANGUAGE.contains_key(name.as_str())
                && !is_pip_manifest(path)
        }
        _ => false,
    }
}

/// Rows of data and transcripts mention paths; nothing runs them (#673).
/// An extensionless file is data unless its name or shebang says what runs
/// it — as a referrer; a changed one is a config or a manifest with readers
/// until proven otherwise (`Procfile`, `CODEOWNERS`) and goes by extension
/// alone (#123).
pub(super) fn is_data(
    root_dir: &Path,
    source: &diffctx_snapshot::source::Source,
    path: &str,
) -> bool {
    unclassified(root_dir, source, path) || has_data_extension(path)
}

/// An extensionless file no table names and no shebang runs: data as a referrer of
/// a path, but unknown as a reader of a name, which any program may read from it.
pub(super) fn unclassified(
    root_dir: &Path,
    source: &diffctx_snapshot::source::Source,
    path: &str,
) -> bool {
    !path.rsplit('/').next().unwrap_or(path).contains('.')
        && diffctx_base::languages::get_language_for_file(path).is_none()
        && !source
            .read_to_string(&root_dir.join(path))
            .is_some_and(|t| t.starts_with("#!"))
}

/// A structured config: its keys and values are read by a program.
pub(super) fn is_config_file(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "yaml"
            | "yml"
            | "json"
            | "toml"
            | "ini"
            | "env"
            | "properties"
            | "conf"
            | "cfg"
            | "xml"
            | "xsd"
            | "wsdl"
    )
}

/// Code, a config, or a file with no extension (a Dockerfile, a Makefile, a
/// script): where a path is spelled to be used. Anything else that survives
/// the filters (a page, a template) only links to it.
fn reads_paths(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    is_code_file(path) || is_config_file(path) || !name.contains('.')
}

/// Words that join a sentence and never a command or a value.
const FUNCTION_WORDS: &[&str] = &[
    "the", "an", "is", "are", "was", "were", "be", "in", "on", "of", "to", "for", "with", "and",
    "or", "see", "this", "that", "it", "as", "at", "by", "from", "not", "you", "we", "if", "then",
    "but", "also", "please",
];

/// A sentence that spells a path talks about the file; it does not read it:
/// `"setup steps are in README.md"` in a JSON dump or a `description:` value
/// (#673). A command line or a bare value has too few plain words around the
/// path, and one with shell syntax is never prose.
fn is_prose_about(text: &str, token: &str) -> bool {
    let rest = text.replacen(token, " ", 1);
    if rest.contains([';', '|', '&', '$', '<', '>', '`']) || rest.contains(" -") {
        return false;
    }
    is_sentence(&rest)
}

/// Whether `token` is the key of the mapping entry the line writes (`key: value`,
/// `- key: value`).
fn is_mapping_key(line: &str, token: &str) -> bool {
    let entry = line.trim_start().trim_start_matches("- ").trim_start();
    entry
        .strip_prefix(token)
        .is_some_and(|rest| rest.trim_start().starts_with(':'))
}

/// Plain words around a function word: a sentence, which only a reader of
/// prose reads.
pub(super) fn is_sentence(text: &str) -> bool {
    let plain: Vec<String> = text
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| w.len() >= 2 && w.chars().all(|c| c.is_ascii_alphabetic()))
        .collect();
    plain.len() >= 3 && plain.iter().any(|w| FUNCTION_WORDS.contains(&w.as_str()))
}

/// The paths a file says it was generated from in its first lines
/// (`# GENERATED from src/dash.jsonnet - do not edit`), spelled from the
/// repository root and from the file's own directory.
fn generated_from(
    source: &diffctx_snapshot::source::Source,
    root_dir: &Path,
    path: &str,
) -> Vec<String> {
    static MARKER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\bgenerated\s+from\s+([A-Za-z0-9_./@+-]+)").expect("marker regex")
    });
    let Some(text) = source.read_to_string(&root_dir.join(path)) else {
        return Vec::new();
    };
    let head: String = text.lines().take(5).collect::<Vec<_>>().join("\n");
    let Some(from) = MARKER.captures(&head).and_then(|c| c.get(1)) else {
        return Vec::new();
    };
    let from = from.as_str().trim_end_matches('.');
    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
    vec![normalize_rel(from), normalize_rel(&format!("{dir}/{from}"))]
}

/// The changed files [`named_by_path`] looks for. Every build step names a
/// project manifest; that it changed is said where dependencies are.
fn named_targets(state: &ScoredState) -> Vec<String> {
    changed_rels(state)
        .filter(|t| !PROJECT_MANIFESTS.contains(&t.rsplit('/').next().unwrap_or(t)))
        .collect()
}

fn named_search(
    state: &ScoredState,
    targets: &[String],
) -> (
    String,
    FxHashMap<String, usize>,
    Vec<String>,
    Spellings,
    FxHashSet<String>,
) {
    let (root, basenames, mut needles, tree) = path_search(state, targets);
    let spellings = Spellings::of(&state.root_dir, state.run.source());
    needles.extend(spellings.needles(targets, Reader::Content));
    needles.sort();
    needles.dedup();
    (root, basenames, needles, spellings, tree)
}

/// What [`named_by_path`] will search for, for the consumers that plan with it.
pub(super) fn named_by_path_needles(state: &ScoredState) -> Vec<String> {
    let targets = named_targets(state);
    if targets.is_empty() {
        return Vec::new();
    }
    named_search(state, &targets).2
}

/// Lines outside the change that name a changed file by its path, from a
/// file of another runtime or a config: the command line that runs it, the
/// Dockerfile that copies it, the settings entry that runs a script (#393,
/// #523). An import is a caller, which the binding model answers; a
/// document or a comment only mentions the file.
pub(super) fn named_by_path(
    state: &ScoredState,
    cells: &Cells,
    diff_range: Option<&str>,
) -> (Vec<PathReference>, usize) {
    let targets = named_targets(state);
    if targets.is_empty() {
        return (Vec::new(), 0);
    }
    let (root, basenames, needles, mut spellings, tree) = named_search(state, &targets);
    // A file the ignore rules withhold is not searched here; the header's
    // withheld count stays the one the answer's own reads give.
    let grepped = spelled_lines(state, diff_range, &needles);
    // What this change wrote is the diff itself.
    let written: FxHashSet<(&str, &str)> = state
        .hunk_texts
        .iter()
        .flat_map(|h| h.added.iter().map(move |l| (h.path.as_str(), l.trim())))
        .collect();
    let source = state.run.source();
    let endings = spellings.endings(&targets);
    let unique: Vec<bool> = targets
        .iter()
        .map(|t| basenames.get(&basename_of(t)) == Some(&1))
        .collect();
    let mut candidates: Vec<PathReference> = Vec::new();
    for (path, line, text) in state.run.bounded(&grepped.rows) {
        // A document or a patch mentions paths without consuming them. A
        // document importing another (`@AGENTS.md`) does load it, but says
        // so on every edit of it, a constant line that teaches the reader to
        // skip the block (#563, #564).
        if !class_of(&state.root_dir, &source, path, text, None).reads()
            || is_import_line(text)
            || written.contains(&(path.as_str(), text.trim()))
        {
            continue;
        }
        let spelled = spellings.line(path, text);
        let hit = Spellings::tokens(path, &spelled)
            .into_iter()
            .find_map(|token| {
                endings.of(&token).into_iter().find_map(|at| {
                    let t = &targets[at];
                    if t == path {
                        return None;
                    }
                    let named = spellings
                        .naming(&token, path, t, unique[at], &root, &tree, Reader::Content)
                        .filter(|named| *named != Naming::Module)?;
                    Some((t, token.clone(), named))
                })
            });
        let Some((target, token, named)) = hit else {
            continue;
        };
        // A mapping key spelled as a bare filename (`alerts.yaml: |`) labels a
        // value; it points at no file (#658).
        if !token.contains('/') && is_mapping_key(&spelled, &token) {
            continue;
        }
        // A sentence in a config's string (a dump, a description) is not a
        // reader; code is judged by its comments above.
        let class = class_of(
            &state.root_dir,
            &source,
            path,
            &spelled,
            Some(token.as_str()),
        );
        if !class.reads()
            || (class == Class::Config && names_a_file_elsewhere(&token, path, target))
        {
            continue;
        }
        // The family that reads the file settled this very line on another file:
        // `COPY other/run.sh` is no mention of `scripts/run.sh` whatever the
        // basenames say.
        if cells
            .iter()
            .any(|cell| cell.points_elsewhere(path, *line, target))
        {
            continue;
        }
        let by_word = named == Naming::UniqueBasename
            && !states_directory(&source, &state.root_dir, path, target);
        candidates.push(PathReference {
            path: path.clone(),
            line: *line,
            target: target.clone(),
            key: by_word.then_some(token),
            class,
        });
    }
    let mut listed: FxHashSet<(String, u32, String)> = candidates.iter().map(place).collect();
    // What a family's resolver settled on the target by its path, from the
    // directory the pointer is written in, which the text search spells wrong
    // (`../scripts/run.sh`, a Kustomize `resources` entry, a Terraform `source`).
    for target in &targets {
        for (path, line) in cells.iter().flat_map(|cell| cell.pointers_to(target)) {
            let written_here = state.hunk_texts.iter().any(|h| {
                let (first, last) = h.new_range();
                h.path == path && first <= line && line <= last && !h.added.is_empty()
            });
            if path == *target
                || written_here
                || listed.contains(&(path.clone(), line, target.clone()))
            {
                continue;
            }
            let class = class_of(&state.root_dir, &source, &path, "", None);
            if class.reads() {
                let found = PathReference {
                    path,
                    line,
                    target: target.clone(),
                    key: None,
                    class,
                };
                listed.insert(place(&found));
                candidates.push(found);
            }
        }
    }
    // A field that selects files by a pattern names none of them by path.
    for (path, line, target) in selected_by_glob(state, &targets) {
        if listed.contains(&(path.clone(), line, target.clone())) {
            continue;
        }
        let class = class_of(&state.root_dir, &source, &path, "", None);
        if class.reads() {
            let found = PathReference {
                path,
                line,
                target,
                key: None,
                class,
            };
            listed.insert(place(&found));
            candidates.push(found);
        }
    }
    // A build names its Dockerfile by its context (`build: ./svc`,
    // `docker build ./svc`), which no text search for the Dockerfile's path sees.
    for site in
        diffctx_graph::keytable::build_sites(&state.all_fragments, Some(state.root_dir.as_path()))
    {
        if site.path == site.dockerfile
            || !targets.contains(&site.dockerfile)
            || written.contains(&(site.path.as_str(), site.text.as_str()))
            || listed.contains(&(site.path.clone(), site.line as u32, site.dockerfile.clone()))
        {
            continue;
        }
        let class = class_of(&state.root_dir, &source, &site.path, &site.text, None);
        if class.reads() {
            let found = PathReference {
                path: site.path,
                line: site.line as u32,
                target: site.dockerfile,
                key: None,
                class,
            };
            listed.insert(place(&found));
            candidates.push(found);
        }
    }
    // A generated file is its source's output: when the source names the
    // file too, the source is the consumer to open (#110).
    let spelled: FxHashSet<String> = candidates.iter().map(|r| r.path.clone()).collect();
    let source = state.run.source();
    let mut derived: FxHashMap<String, bool> = FxHashMap::default();
    candidates.retain(|r| {
        let folded = *derived.entry(r.path.clone()).or_insert_with(|| {
            generated_from(&source, &state.root_dir, &r.path)
                .iter()
                .any(|from| *from != r.path && spelled.contains(from))
        });
        !folded
    });
    // Code and config consumers come before pages and templates, so the cap
    // drops the latter first (#673).
    candidates.sort_by_key(|r| !reads_paths(&r.path));
    let mut found: Vec<PathReference> = Vec::new();
    let mut per_target: FxHashMap<String, usize> = FxHashMap::default();
    let mut omitted = 0;
    for r in candidates {
        let count = per_target.entry(r.target.clone()).or_default();
        if *count >= MAX_NAMED_BY_PER_TARGET || found.len() >= MAX_NAMED_BY {
            omitted += 1;
            continue;
        }
        *count += 1;
        found.push(r);
    }
    (found, omitted)
}

fn place(r: &PathReference) -> (String, u32, String) {
    (r.path.clone(), r.line, r.target.clone())
}

/// A bare file name in a config's value is the file beside the config (or one
/// a family's resolver settles, which the pointers above carry); a changed
/// file of that name in another directory is not what it names (fj#339).
fn names_a_file_elsewhere(token: &str, referrer: &str, target: &str) -> bool {
    let dir = |p: &str| p.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    !token.contains('/') && token == basename_of(target) && dir(referrer) != dir(target)
}

/// Whether `referrer` spells the directory of `target` (a `cd scripts`, a
/// `working-directory:`, a `COPY scripts/ .`), so that its bare file name is that
/// file's; without it the name alone is a word that may be any file's (fj#379).
fn states_directory(
    source: &diffctx_snapshot::source::Source,
    root: &Path,
    referrer: &str,
    target: &str,
) -> bool {
    let Some((dir, _)) = target.rsplit_once('/') else {
        return true;
    };
    let text = source.read_to_string(&root.join(referrer));
    text.is_some_and(|text| {
        PATH_TOKEN.find_iter(&text).any(|token| {
            let spelled = token.as_str().trim_start_matches(['.', '/']);
            let spelled = spelled.trim_end_matches(['.', '/']);
            !spelled.is_empty()
                && dir
                    .strip_suffix(spelled)
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
        })
    })
}

/// A run of characters a path or a module name is spelled with.
pub(super) static PATH_TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"[A-Za-z0-9_./@~$+-]*[A-Za-z0-9_$][A-Za-z0-9_./@~$+-]*")
        .expect("path token regex")
});

/// `(file, line, target)` for each changed file a glob of another file selects
/// (`include snippets/*.conf;`, ruff's `src = ["*/*/*"]`, #309, #522). A root
/// selects only an entry the change adds: an edit inside a package it already
/// held moves nothing the tool sees.
fn selected_by_glob(state: &ScoredState, targets: &[String]) -> Vec<(String, u32, String)> {
    let source = state.run.source();
    let tree = read_or_note(state, source.list_paths(&state.root_dir));
    let added: FxHashSet<&str> = state
        .hunk_texts
        .iter()
        .filter(|h| h.old_start == 0 && h.old_len == 0)
        .map(|h| h.path.as_str())
        .chain(state.renamed_files.iter().map(|(_, new)| new.as_str()))
        .collect();
    let new_entry = |entry: &str| {
        let under = format!("{entry}/");
        tree.iter()
            .filter(|p| *p == entry || p.starts_with(&under))
            .all(|p| added.contains(p.as_str()))
    };
    let budget = super::keys::read_budget(state);
    let mut found = Vec::new();
    let selectors = tree
        .iter()
        .filter(|p| diffctx_facts::facts::config::may_select(p));
    for path in state.run.bounded(selectors) {
        let Some(text) = source.read_to_string(&state.root_dir.join(path.as_str())) else {
            continue;
        };
        for glob in diffctx_facts::facts::config::globs_of(path, &text, &budget) {
            let Some(pattern) = diffctx_base::testfiles::glob_regex(&glob.pattern) else {
                continue;
            };
            for target in targets.iter().filter(|t| *t != path) {
                let hit = match glob.selects {
                    diffctx_facts::facts::config::Selects::Files => pattern.is_match(target),
                    diffctx_facts::facts::config::Selects::Roots => std::iter::once(0)
                        .chain(target.match_indices('/').map(|(at, _)| at + 1))
                        .any(|start| {
                            let root = target[..start].trim_end_matches('/');
                            let end = target[start..]
                                .find('/')
                                .map_or(target.len(), |n| start + n);
                            (start > 0 || glob.pattern.is_empty())
                                && pattern.is_match(root)
                                && new_entry(&target[..end])
                        }),
                };
                if hit {
                    found.push((path.clone(), glob.line, target.clone()));
                }
            }
        }
    }
    found
}
