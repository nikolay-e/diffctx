//! One answer to "is this a test file".
//!
//! There used to be two: a per-language dispatch in
//! `edges::structural::testing` gating `TestEdge` emission, and a flat suffix
//! list in `utility::needs` gating test-need match strength. They disagreed —
//! a `.kts` file was a test to one and not the other — so the two halves of
//! "this is a test for the changed code" could each hold independently (#182).
//!
//! Both also accepted any stem ending in `test`, because the JVM and Scala
//! conventions carry no separator (`FooTest.java`) and both lowercased the name
//! before comparing, which destroys the CamelCase boundary that makes the
//! convention readable. That matched `latest`, `greatest`, `contest` and
//! `attest`. The rule here is that a `test`/`spec` marker counts only at a
//! **word boundary**: its own segment between separators, or a capitalised
//! `Test`/`Spec` in the original name.
//!
//! Two families are accepted false positives, because no name-based rule
//! separates them: `PodSpec`/`JobSpec` (Kubernetes API types) look exactly like
//! `AuthSpec` (a Scala test), and `ABTest` (an experiment) looks exactly like
//! `FooTest`. Both over-classify — a K8s model contributes test-need strength
//! it should not — and both are preferred to under-classifying the conventions
//! they collide with, which are far more common in the corpora this feeds.

use std::path::Path;

use rustc_hash::FxHashMap;

/// Directory names that mark everything beneath them as test material.
const TEST_DIRS: &[&str] = &["test", "tests", "__tests__", "spec", "specs"];

/// Segment markers, compared case-insensitively against a whole segment.
/// `selftest` is a tool's own suite (`selftest.mjs`, `lib-selftest.mjs`, #428).
const SEGMENT_MARKERS: &[&str] = &["test", "tests", "spec", "specs", "selftest", "selftests"];

/// Cypress's default `specPattern` is `*.cy.*`; a bare `cy` is no marker.
const CYPRESS_SUFFIX: &str = ".cy";

/// CamelCase markers, compared against the original case — the capital letter
/// *is* the word boundary.
const CAMEL_MARKERS: &[&str] = &["Test", "Tests", "Spec", "Specs"];

/// Directory pairs of a production source set: `FooSpec.scala` beneath one is a
/// class of the product (Maven, Gradle), whatever its name says.
const PRODUCTION_SOURCE_SETS: &[[&str; 2]] = &[["src", "main"]];

fn in_production_source_set(path: &Path) -> bool {
    let dirs: Vec<String> = path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    dirs.windows(2).any(|pair| {
        PRODUCTION_SOURCE_SETS
            .iter()
            .any(|set| pair[0] == set[0] && pair[1] == set[1])
    })
}

fn has_test_directory(path: &Path) -> bool {
    path.components().any(|c| {
        let segment = c.as_os_str().to_string_lossy().to_lowercase();
        TEST_DIRS.contains(&segment.as_str())
    })
}

/// True when `stem` carries a test marker as its own `_`/`-`/`.`-delimited
/// segment: `test_auth`, `auth_test`, `widget.spec`, `widget-test`, `tests`.
fn has_marker_segment(stem: &str) -> bool {
    stem.split(['_', '-', '.'])
        .any(|segment| SEGMENT_MARKERS.contains(&segment.to_lowercase().as_str()))
        || stem.ends_with(CYPRESS_SUFFIX)
}

/// True when `stem` carries a capitalised marker at a CamelCase boundary:
/// `FooTest`, `TestFoo`, `AuthSpec`. Deliberately case-sensitive — lowercasing
/// first is what made `latest` look like a test.
fn has_camel_marker(stem: &str) -> bool {
    for marker in CAMEL_MARKERS {
        // A capital `T` *is* the word boundary: in CamelCase an uppercase letter
        // always starts a new word, and these markers are compared case
        // sensitively, so a match cannot be the tail of a longer word.
        // `latest`/`contest`/`attest` carry a lowercase `t` and never reach here.
        //
        // This used to also require the preceding character to be lowercase,
        // which rejected every acronym-prefixed name the JVM conventions are
        // full of — `XMLTest`, `HTTPTest`, `DBTest`, `UITest`, `IOTest` were all
        // classified as ordinary source. The guard prevented no false positive:
        // the only stems it excluded were exactly those acronyms.
        if stem.strip_suffix(marker).is_some() {
            return true;
        }
        if let Some(rest) = stem.strip_prefix(marker) {
            // `TestFoo` — the next character starts a new word. A bare `Test`
            // stem is already covered by the segment rule.
            if rest.starts_with(char::is_uppercase) {
                return true;
            }
        }
    }
    false
}

/// Whether `path` is test material. The path is the repository's own: a checkout that
/// stands under a directory called `spec` is no test.
pub fn is_test_path(path: &Path) -> bool {
    debug_assert!(!path.is_absolute(), "{} is absolute", path.display());
    if has_test_directory(path) {
        return true;
    }
    if in_production_source_set(path) {
        return false;
    }
    // `file_stem` strips one extension, so `widget.test.ts` yields
    // `widget.test` and the marker survives as a segment.
    let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
        return false;
    };
    // `OrderSpec.java` is a specification: Spock, Kotest and ScalaTest are other languages'.
    let stem = match path.extension() {
        Some(ext) if ext == "java" => stem.trim_end_matches("Spec"),
        // `tests_reach.rs` is a module about tests: Cargo takes none by such a name (fj#622).
        Some(ext) if ext == "rs" => stem.trim_start_matches("tests_"),
        _ => &stem,
    };
    has_marker_segment(stem) || has_camel_marker(stem)
}

/// Whether `path` is a test file the way the test-naming convention reads one:
/// `is_test_path`, and a Perl `.t` script.
pub fn is_test_file(path: &Path) -> bool {
    is_test_path(path)
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("t"))
}

/// The stem a test file's name asks for: `test_foo`, `foo_test`, `foo.spec`,
/// `TestFoo`, `FooTests` all name `foo`.
pub fn target_name_of_test(test_name: &str) -> Option<String> {
    let lower = test_name.to_lowercase();
    if let Some(rest) = lower.strip_prefix("test_") {
        return Some(rest.to_string());
    }
    if lower.ends_with("_test") {
        return Some(lower[..lower.len() - 5].to_string());
    }
    if lower.contains(".test") {
        return Some(lower.split(".test").next()?.to_string());
    }
    if lower.contains(".spec") {
        return Some(lower.split(".spec").next()?.to_string());
    }
    if let Some(target) = lower.strip_suffix(CYPRESS_SUFFIX) {
        return Some(target.to_string());
    }
    if test_name.starts_with("Test")
        && test_name.len() > 4
        && test_name.as_bytes()[4].is_ascii_uppercase()
    {
        return Some(test_name[4..].to_lowercase());
    }
    if test_name.ends_with("Tests") && test_name.len() > 5 {
        return Some(test_name[..test_name.len() - 5].to_lowercase());
    }
    // Kotest/Spek `FooSpec`, Maven Failsafe `FooIT`.
    if test_name.ends_with("Spec") && test_name.len() > 4 {
        return Some(test_name[..test_name.len() - 4].to_lowercase());
    }
    if test_name.ends_with("IT")
        && test_name.len() > 2
        && test_name.as_bytes()[test_name.len() - 3].is_ascii_lowercase()
    {
        return Some(test_name[..test_name.len() - 2].to_lowercase());
    }
    if test_name.ends_with("Test") && test_name.len() > 4 {
        return Some(test_name[..test_name.len() - 4].to_lowercase());
    }
    None
}

/// JVM test classes are named after their subject: `FooTest`, `FooTests`,
/// `FooSpec`, `FooIT` (stems lower-cased).
pub const JVM_TEST_SUFFIXES: &[&str] = &["test", "tests", "spec", "it"];
pub const JVM_TEST_SUFFIX_EXTENSIONS: &[&str] = &[".java", ".kt", ".kts", ".scala", ".groovy"];

/// Same ambiguity bar as the c-family and path-reference caps: a stem carried
/// by more files than this cannot name a target.
const MAX_GLOBAL_TARGET_FILES: usize = 8;

/// The (test file, source file) pairs the naming convention links, over the files
/// in view: a test's target name picks the source files of that stem, in the
/// test's own directory first, then anywhere while the stem stays rare enough to
/// identify a file. `config_test` names `config`, but envoy holds 520 files with
/// that stem. Files come in as the run lists them, and pairs go out in that order.
pub fn naming_links<'a>(root: &Path, paths: &[&'a str]) -> Vec<(&'a str, &'a str)> {
    let stem = |path: &str| {
        Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut tests: Vec<&str> = Vec::new();
    let mut by_stem: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    for &path in paths {
        let own = Path::new(path);
        if is_test_file(own.strip_prefix(root).unwrap_or(own)) {
            tests.push(path);
        } else {
            by_stem
                .entry(stem(path).to_lowercase())
                .or_default()
                .push(path);
        }
    }
    let mut links = Vec::new();
    for test in tests {
        let Some(target) = target_name_of_test(&stem(test)) else {
            continue;
        };
        let candidates = by_stem.get(&target).map_or(&[][..], Vec::as_slice);
        let dir = Path::new(test).parent();
        let beside: Vec<&str> = candidates
            .iter()
            .copied()
            .filter(|source| Path::new(source).parent() == dir)
            .collect();
        let chosen = if beside.is_empty() {
            if candidates.len() > MAX_GLOBAL_TARGET_FILES {
                continue;
            }
            candidates.to_vec()
        } else {
            beside
        };
        links.extend(chosen.into_iter().map(|source| (test, source)));
    }
    links
}

/// The attributes a Rust function carries to be a test, by the last segment of
/// the path (`tokio::test`, `sqlx::test` are `test`): the built-in one and the
/// test-framework crates' (`rstest`, `test-case`, `test-strategy`, `quickcheck`,
/// `wasm-bindgen-test`).
pub const RUST_TEST_ATTRIBUTES: &[&str] = &[
    "test",
    "rstest",
    "test_case",
    "proptest",
    "quickcheck",
    "wasm_bindgen_test",
];

/// The macros whose block makes tests of the functions written inside it:
/// `proptest! { #[test] fn .. }`, `quickcheck! { fn .. }`.
pub const RUST_TEST_MACROS: &[&str] = &["proptest", "quickcheck"];

/// The words a source file spells when its language lets a test live beside the
/// code it tests, as the token index asks for them before the file is read; none
/// where the language has no such convention and the path alone decides. The
/// scopes themselves are [`in_source_test_scopes`].
pub fn in_source_markers(path: &Path) -> &'static [&'static str] {
    match path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .as_deref()
    {
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs") => &["vitest"],
        Some("py") => &["TestCase"],
        Some("cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx") => {
            &["TEST_CASE", "TEST_CASE_TEMPLATE", "SCENARIO", "TEST_SUITE"]
        }
        _ => &[],
    }
}

/// The line spans (1-based, inclusive) of `text` that are test scopes by the
/// framework's own rule although the file is no test file by name: Vitest's
/// in-source block (`if (import.meta.vitest) {`), a `unittest.TestCase`
/// subclass, a doctest or Catch2 `TEST_CASE`/`SCENARIO` block. A test context is
/// the scope that holds an occurrence, not the file's path. Rust's inline
/// `#[test]` functions are found by the Rust reader.
pub fn in_source_test_scopes(path: &Path, text: &str) -> Vec<(u32, u32)> {
    let lines: Vec<&str> = text.lines().collect();
    match path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .as_deref()
    {
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs") => {
            braced_scopes(&lines, |line| {
                line.trim_start().starts_with("if") && line.contains("import.meta.vitest")
            })
        }
        Some("py") => indented_scopes(&lines, |line| {
            line.trim_start().starts_with("class ") && line.contains("TestCase")
        }),
        Some("cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx") => braced_scopes(&lines, |line| {
            let line = line.trim_start();
            [
                "TEST_CASE(",
                "TEST_CASE_TEMPLATE(",
                "SCENARIO(",
                "TEST_SUITE(",
            ]
            .iter()
            .any(|opener| line.starts_with(*opener))
        }),
        _ => Vec::new(),
    }
}

/// The spans that start at a line `opens` accepts and end where the brace the
/// block opens is closed again. Braces in strings and comments count, so a block
/// that never balances is no scope: a test is never claimed by guess.
fn braced_scopes(lines: &[&str], opens: impl Fn(&str) -> bool) -> Vec<(u32, u32)> {
    let mut scopes = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if !opens(lines[at]) {
            at += 1;
            continue;
        }
        let mut depth = 0i32;
        let mut opened = false;
        let mut end = None;
        for (offset, line) in lines[at..].iter().enumerate() {
            for byte in line.bytes() {
                match byte {
                    b'{' => {
                        depth += 1;
                        opened = true;
                    }
                    b'}' => depth -= 1,
                    _ => {}
                }
            }
            if opened && depth <= 0 {
                end = Some(at + offset);
                break;
            }
        }
        match end {
            Some(last) => {
                scopes.push((at as u32 + 1, last as u32 + 1));
                at = last + 1;
            }
            None => at += 1,
        }
    }
    scopes
}

/// The spans that start at a line `opens` accepts and last through every later
/// line indented deeper than it (blank lines inside belong to it).
fn indented_scopes(lines: &[&str], opens: impl Fn(&str) -> bool) -> Vec<(u32, u32)> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut scopes = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if !opens(lines[at]) {
            at += 1;
            continue;
        }
        let own = indent(lines[at]);
        let mut last = at;
        for (offset, line) in lines[at + 1..].iter().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if indent(line) <= own {
                break;
            }
            last = at + 1 + offset;
        }
        scopes.push((at as u32 + 1, last as u32 + 1));
        at = last + 1;
    }
    scopes
}

/// The names one line of example code calls: a name after a dot is a method of
/// something else, and is not taken.
fn called_names(example: &str) -> Vec<&str> {
    let bytes = example.as_bytes();
    let mut names = Vec::new();
    for (open, byte) in bytes.iter().enumerate() {
        if *byte != b'(' {
            continue;
        }
        let start = bytes[..open]
            .iter()
            .rposition(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
            .map_or(0, |at| at + 1);
        let name = &example[start..open];
        let after_a_dot = start > 0 && bytes[start - 1] == b'.';
        if !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && !after_a_dot {
            names.push(name);
        }
    }
    names
}

/// The names the `>>>` examples of `text` call, with the 0-based line of each
/// example: a doctest runs what it calls, in the file it documents.
pub fn doctest_calls(text: &str) -> Vec<(usize, Vec<&str>)> {
    text.lines()
        .enumerate()
        .filter_map(|(row, line)| {
            let names = called_names(line.trim_start().strip_prefix(">>>")?);
            (!names.is_empty()).then_some((row, names))
        })
        .collect()
}

/// A name a doctest's namespace binds: `local` is `name` of `module`, or the module
/// itself when there is no `name`.
pub struct Bound {
    pub local: String,
    pub module: String,
    pub name: Option<String>,
}

/// The names `>>>` examples call through an import, as (0-based line, dotted
/// module, name): a document or another module's docstring runs code that lives
/// elsewhere. The examples' own `from m import n [as a]` and `import m [as a]` lines
/// bind beside the `namespace` the examples run in (a module's own imports, read
/// from its facts); the `>>>` lines are text, nothing parses them.
pub fn imported_doctest_calls(text: &str, namespace: Vec<Bound>) -> Vec<(usize, String, String)> {
    static FROM: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^from\s+([A-Za-z_][\w.]*)\s+import\s+\(?([^)#]+)")
            .expect("from import regex")
    });
    static IMPORT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^import\s+([^#]+)").expect("import regex"));
    static QUALIFIED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"([A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*)\.([A-Za-z_]\w*)\s*\(")
            .expect("qualified call regex")
    });
    fn example(line: &str) -> Option<&str> {
        line.trim_start().strip_prefix(">>>").map(str::trim)
    }
    let mut bound = namespace;
    for code in text.lines().filter_map(example) {
        if let Some(caps) = FROM.captures(code) {
            for item in caps[2].split(',') {
                let mut words = item.split_whitespace();
                if let (Some(name), alias) = (words.next(), words.nth(1)) {
                    bound.push(Bound {
                        local: alias.unwrap_or(name).to_string(),
                        module: caps[1].to_string(),
                        name: Some(name.to_string()),
                    });
                }
            }
        } else if let Some(caps) = IMPORT.captures(code) {
            for item in caps[1].split(',') {
                let mut words = item.split_whitespace();
                if let Some(module) = words.next() {
                    bound.push(Bound {
                        local: words.nth(1).unwrap_or(module).to_string(),
                        module: module.to_string(),
                        name: None,
                    });
                }
            }
        }
    }
    let mut found = Vec::new();
    for (row, code) in text
        .lines()
        .enumerate()
        .filter_map(|(row, line)| Some((row, example(line)?)))
    {
        for name in called_names(code) {
            for imported in bound.iter().filter(|b| b.local == name) {
                if let Some(original) = &imported.name {
                    found.push((row, imported.module.clone(), original.clone()));
                }
            }
        }
        for caps in QUALIFIED.captures_iter(code) {
            let module = bound.iter().find(|b| b.local == caps[1]).map_or_else(
                || caps[1].to_string(),
                |b| match &b.name {
                    Some(name) => format!("{}.{name}", b.module),
                    None => b.module.clone(),
                },
            );
            found.push((row, module, caps[2].to_string()));
        }
    }
    found
}

/// A fence's info string says the example runs as a test (`cargo test --doc`):
/// plain, `rust`, `should_panic`, an edition. `ignore`, `no_run`, `compile_fail`
/// and other languages do not run.
fn fence_runs(info: &str) -> bool {
    info.split(',')
        .map(str::trim)
        .all(|word| matches!(word, "" | "rust" | "should_panic") || word.starts_with("edition"))
}

/// The names the fenced examples of a Rust file's `///` and `//!` comments call
/// that `cargo test --doc` runs, with the 0-based line of each.
pub fn rust_doc_example_calls(text: &str) -> Vec<(usize, Vec<&str>)> {
    let mut found = Vec::new();
    let mut fence: Option<bool> = None;
    for (row, line) in text.lines().enumerate() {
        let line = line.trim_start();
        let Some(doc) = line
            .strip_prefix("///")
            .or_else(|| line.strip_prefix("//!"))
        else {
            fence = None;
            continue;
        };
        let doc = doc.trim();
        if let Some(info) = doc.strip_prefix("```") {
            fence = fence.map_or_else(|| Some(fence_runs(info)), |_| None);
        } else if fence == Some(true) {
            let names = called_names(doc);
            if !names.is_empty() {
                found.push((row, names));
            }
        }
    }
    found
}

/// Where a runner's configuration file holds the keys that say which files are
/// tests.
enum Holder {
    /// An INI section (`[pytest]`, `[tool:pytest]`).
    Ini(&'static str),
    /// A TOML table, or the tables of an array of tables (`[tool.pytest.ini_options]`,
    /// Cargo's `[[test]]`).
    Toml(&'static [&'static str]),
    /// A JSON object, the document when the path is empty (`package.json`'s `jest`).
    Json(&'static [&'static str]),
    /// A YAML mapping, the document when the path is empty (`.mocharc.yml`).
    Yaml(&'static [&'static str]),
    /// A script that exports an object: the key and its literals are read off the text.
    Script,
    /// The object a script holds under the key (vitest's `test: { .. }`), read at
    /// its own level: the `include` of a nested `coverage` object is not its own.
    ScriptBlock(&'static str),
    /// The commands of `package.json`'s object under the key: the file arguments after
    /// one of these programs (`tape qa/*.js`, `node --test qa/a.ts`).
    Scripts(&'static [&'static str]),
}

/// How the values of a key name files.
#[derive(Clone, Copy)]
enum Declares {
    /// Glob patterns (`testMatch`, `python_files`); a `!` in front excludes.
    Globs,
    /// Regular expressions over the path (`testRegex`).
    Regex,
    /// Glob patterns of files the runner loads, tests and the code under test alike
    /// (Karma's `files`): a file is a test only when it also holds test calls.
    LoadedGlobs,
    /// Glob patterns of files that are not tests (`exclude`, `testIgnore`).
    Excludes,
    /// Regular expressions any part of the path may match, of files that are not
    /// tests (jest's `testPathIgnorePatterns`).
    RegexExcludes,
    /// The directories the runner collects tests beneath, and nowhere else
    /// (Playwright's `testDir`, jest's `roots`): a file outside them is never run,
    /// whatever its name, as an argument on the command line only filters what was
    /// collected. Pytest's `testpaths` is no such key: `pytest path/x.py` runs a
    /// file outside them.
    Scope,
    /// Directories the runner takes every file beneath as a test (Nightwatch's
    /// `src_folders`).
    Folders,
}

/// What a pattern without a regular expression is matched against.
#[derive(Clone, Copy)]
enum Against {
    /// The path beneath the configuration's directory.
    Path,
    /// The file's name (pytest's `python_files`).
    Name,
    /// Any tail of the path: Playwright puts `**/` before a pattern that does not
    /// start with it.
    Tail,
}

/// A test runner whose configuration decides which files are tests: the
/// configuration files, the keys, the files the patterns judge and what of a path
/// they are matched against. A runner is a row. A configuration file name ending in
/// `.*` stands for any script extension.
struct Runner {
    config_files: &'static [(&'static str, Holder)],
    keys: &'static [(&'static str, Declares)],
    extensions: &'static [&'static str],
    against: Against,
    /// The directory the configuration sits in beneath the one its patterns are
    /// relative to (Jasmine's `spec/support/jasmine.json`).
    beneath_root: &'static str,
}

const SCRIPT_EXTENSIONS: &[&str] = &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts"];

static RUNNERS: &[Runner] = &[
    Runner {
        config_files: &[
            ("pytest.ini", Holder::Ini("pytest")),
            ("tox.ini", Holder::Ini("pytest")),
            ("setup.cfg", Holder::Ini("tool:pytest")),
            (
                "pyproject.toml",
                Holder::Toml(&["tool", "pytest", "ini_options"]),
            ),
        ],
        // `testpaths` is not read: it is only the default directories of a bare run,
        // and a file outside them is still a test (`pytest path/test_x.py`).
        keys: &[("python_files", Declares::Globs)],
        extensions: &["py"],
        against: Against::Name,
        beneath_root: "",
    },
    Runner {
        config_files: &[
            ("package.json", Holder::Json(&["jest"])),
            ("jest.config.json", Holder::Json(&[])),
            ("jest.config.*", Holder::Script),
        ],
        keys: &[
            ("testMatch", Declares::Globs),
            ("testRegex", Declares::Regex),
            ("testPathIgnorePatterns", Declares::RegexExcludes),
            ("roots", Declares::Scope),
        ],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Path,
        beneath_root: "",
    },
    Runner {
        config_files: &[
            ("vitest.config.*", Holder::ScriptBlock("test")),
            ("vite.config.*", Holder::ScriptBlock("test")),
        ],
        keys: &[
            ("include", Declares::Globs),
            ("exclude", Declares::Excludes),
        ],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Path,
        beneath_root: "",
    },
    Runner {
        config_files: &[
            ("package.json", Holder::Json(&["mocha"])),
            (".mocharc.json", Holder::Json(&[])),
            (".mocharc.yml", Holder::Yaml(&[])),
            (".mocharc.yaml", Holder::Yaml(&[])),
            (".mocharc.*", Holder::Script),
        ],
        keys: &[("spec", Declares::Globs)],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Path,
        beneath_root: "",
    },
    Runner {
        config_files: &[("playwright.config.*", Holder::Script)],
        keys: &[
            ("testMatch", Declares::Globs),
            ("testIgnore", Declares::Excludes),
            ("testDir", Declares::Scope),
        ],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Tail,
        beneath_root: "",
    },
    Runner {
        config_files: &[("cypress.config.*", Holder::Script)],
        keys: &[
            ("specPattern", Declares::Globs),
            ("excludeSpecPattern", Declares::Excludes),
        ],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Path,
        beneath_root: "",
    },
    Runner {
        config_files: &[
            ("package.json", Holder::Json(&["ava"])),
            ("ava.config.*", Holder::Script),
        ],
        keys: &[("files", Declares::Globs)],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Path,
        beneath_root: "",
    },
    // `spec_files` are relative to `spec_dir`: the directory scopes the run and the
    // patterns match any tail, as Playwright's do.
    Runner {
        config_files: &[
            ("jasmine.json", Holder::Json(&[])),
            ("jasmine.*", Holder::Script),
        ],
        keys: &[
            ("spec_files", Declares::Globs),
            ("spec_dir", Declares::Scope),
        ],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Tail,
        beneath_root: "spec/support",
    },
    Runner {
        config_files: &[("karma.conf.*", Holder::Script)],
        keys: &[
            ("files", Declares::LoadedGlobs),
            ("exclude", Declares::Excludes),
        ],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Path,
        beneath_root: "",
    },
    Runner {
        config_files: &[
            ("wdio.conf.*", Holder::Script),
            ("nightwatch.conf.*", Holder::Script),
            ("nightwatch.json", Holder::Json(&[])),
            ("intern.json", Holder::Json(&[])),
            ("intern.*", Holder::Script),
        ],
        keys: &[
            ("specs", Declares::Globs),
            ("exclude", Declares::Excludes),
            ("src_folders", Declares::Folders),
            ("suites", Declares::Globs),
        ],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Path,
        beneath_root: "",
    },
    // Only runners that run the files they are given: jest and vitest take a
    // path on the command line as a filter over what they collected.
    Runner {
        config_files: &[(
            "package.json",
            Holder::Scripts(&["tape", "mocha", "uvu", "node --test"]),
        )],
        keys: &[("scripts", Declares::Globs)],
        extensions: SCRIPT_EXTENSIONS,
        against: Against::Path,
        beneath_root: "",
    },
    Runner {
        config_files: &[("Cargo.toml", Holder::Toml(&["test"]))],
        keys: &[("path", Declares::Globs)],
        extensions: &["rs"],
        against: Against::Path,
        beneath_root: "",
    },
];

fn is_config_named(config: &str, name: &str) -> bool {
    match config.strip_suffix(".*") {
        Some(stem) => name
            .strip_prefix(stem)
            .and_then(|rest| rest.strip_prefix('.'))
            .is_some_and(|extension| SCRIPT_EXTENSIONS.contains(&extension)),
        None => config == name,
    }
}

/// One runner's patterns over the files beneath the directory of its configuration.
struct Declared {
    dir: String,
    extensions: &'static [&'static str],
    against: Against,
    include: Vec<regex::Regex>,
    /// Files the runner loads that are tests only where they hold test calls.
    loaded: Vec<regex::Regex>,
    exclude: Vec<regex::Regex>,
    /// The directories beneath `dir` the runner collects from; none: all of `dir`.
    scopes: Vec<String>,
}

/// The test files the repository's runner configurations declare, beyond the
/// naming convention: a file `checks/check_a.py` is a test where `python_files`
/// says `check_*.py`. A configuration that cannot be read declares nothing.
#[derive(Default)]
pub struct DeclaredTests(Vec<Declared>);

impl DeclaredTests {
    /// Reads the configuration files among `paths` (repository-relative) through `read`.
    pub fn read(paths: &[&str], read: impl Fn(&str) -> Option<String>) -> Self {
        let mut declared = Vec::new();
        for path in paths {
            let (config_dir, name) = path.rsplit_once('/').unwrap_or(("", path));
            for runner in RUNNERS {
                let dir = config_dir
                    .strip_suffix(runner.beneath_root)
                    .filter(|root| {
                        !runner.beneath_root.is_empty() && (root.is_empty() || root.ends_with('/'))
                    })
                    .map_or(config_dir, |root| root.trim_end_matches('/'));
                let Some((_, holder)) = runner
                    .config_files
                    .iter()
                    .find(|(config, _)| is_config_named(config, name))
                else {
                    continue;
                };
                let Some(text) = read(path) else { continue };
                let mut rules = Declared {
                    dir: dir.to_string(),
                    extensions: runner.extensions,
                    against: runner.against,
                    include: Vec::new(),
                    loaded: Vec::new(),
                    exclude: Vec::new(),
                    scopes: Vec::new(),
                };
                for &(key, how) in runner.keys {
                    for (value, literal) in values_of(holder, &text, key) {
                        rules.add(&value, literal, how);
                    }
                }
                if !(rules.include.is_empty() && rules.loaded.is_empty()) {
                    declared.push(rules);
                }
            }
        }
        Self(declared)
    }

    pub fn is_test(&self, path: &str) -> bool {
        self.declares(path, |declared| &declared.include)
    }

    /// Whether the runner loads `path` without saying it is a test: a test only
    /// where its facts hold a call of a test registrar (`describe(`, `it(`, `test(`).
    pub fn is_loaded(&self, path: &str) -> bool {
        self.declares(path, |declared| &declared.loaded)
    }

    fn declares(&self, path: &str, patterns: fn(&Declared) -> &Vec<regex::Regex>) -> bool {
        let Some(extension) = Path::new(path).extension().and_then(|e| e.to_str()) else {
            return false;
        };
        self.0.iter().any(|declared| {
            let Some(beneath) = (declared.dir.is_empty())
                .then_some(path)
                .or_else(|| path.strip_prefix(declared.dir.as_str())?.strip_prefix('/'))
            else {
                return false;
            };
            let rooted = format!("/{beneath}");
            let judges =
                |pattern: &regex::Regex| pattern.is_match(beneath) || pattern.is_match(&rooted);
            let name = beneath.rsplit('/').next().unwrap_or(beneath);
            let collected = declared.scopes.is_empty()
                || declared.scopes.iter().any(|scope| {
                    beneath
                        .strip_prefix(scope.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
                });
            declared.extensions.contains(&extension)
                && collected
                && patterns(declared).iter().any(|pattern| {
                    pattern.is_match(match declared.against {
                        Against::Name => name,
                        Against::Path | Against::Tail => beneath,
                    }) || pattern.is_match(&rooted)
                })
                && !declared.exclude.iter().any(judges)
        })
    }

    /// Whether a runner runs `path` (repository-relative) as a test: by the naming
    /// convention, or by a runner's configuration.
    pub fn runs(&self, path: &str) -> bool {
        is_test_path(Path::new(path)) || self.is_test(path)
    }
}

impl Declared {
    fn add(&mut self, value: &str, literal: bool, how: Declares) {
        let tail = matches!(self.against, Against::Tail);
        let pattern = |glob: &str| {
            if literal {
                return regex::Regex::new(glob).ok();
            }
            let glob = glob
                .trim_start_matches("<rootDir>/")
                .trim_start_matches("./");
            if tail && !glob.starts_with("**/") {
                glob_regex(&format!("**/{glob}"))
            } else {
                glob_regex(glob)
            }
        };
        match how {
            Declares::Globs => match value.strip_prefix('!').filter(|_| !literal) {
                Some(excluded) => self.exclude.extend(pattern(excluded)),
                None => self.include.extend(pattern(value)),
            },
            Declares::LoadedGlobs => self.loaded.extend(pattern(value)),
            Declares::Regex => self.include.extend(regex::Regex::new(value).ok()),
            Declares::Excludes => self.exclude.extend(pattern(value)),
            Declares::RegexExcludes => self
                .exclude
                .extend(regex::Regex::new(&value.replace("<rootDir>", "")).ok()),
            Declares::Scope | Declares::Folders => {
                let dir = value
                    .trim_start_matches("<rootDir>")
                    .trim_start_matches("./")
                    .trim_matches('/');
                if !(dir.is_empty() || dir == "." || dir.contains("..")) {
                    if matches!(how, Declares::Folders) {
                        self.include.extend(pattern(&format!("{dir}/**")));
                    } else {
                        self.scopes.push(dir.to_string());
                    }
                }
            }
        }
    }
}

/// The values a runner's configuration gives `key`, each with whether a script
/// wrote it as a regular expression literal: a list of strings or one string (split
/// at whitespace where a glob list is written as words).
fn values_of(holder: &Holder, text: &str, key: &str) -> Vec<(String, bool)> {
    let strings = |values: Vec<String>| values.into_iter().map(|v| (v, false)).collect();
    match holder {
        Holder::Ini(section) => strings(ini_values(text, section, key)),
        Holder::Toml(at) => {
            let parsed = toml::from_str::<toml::Table>(text)
                .ok()
                .and_then(|table| serde_json::to_value(table).ok());
            strings(
                strings_at(parsed, at, key)
                    .iter()
                    .flat_map(|words| words.split_whitespace().map(str::to_string))
                    .collect(),
            )
        }
        Holder::Json(at) => strings(strings_at(serde_json::from_str(text).ok(), at, key)),
        Holder::Yaml(at) => strings(strings_at(crate::yaml::to_value(text).ok(), at, key)),
        Holder::Script => script_values(text, key),
        Holder::ScriptBlock(scope) => script_values(&object_under(text, scope), key),
        Holder::Scripts(programs) => strings(script_arguments(text, key, programs)),
    }
}

/// The file arguments (an extension of a script, or a glob) that follow one of
/// `programs` in the commands under `key`; the word after a flag is its value
/// (`--require setup.js`), not a file to run.
fn script_arguments(text: &str, key: &str, programs: &[&str]) -> Vec<String> {
    let commands = serde_json::from_str::<serde_json::Value>(text).ok();
    let mut files = Vec::new();
    for command in commands
        .iter()
        .filter_map(|root| root.get(key)?.as_object())
        .flat_map(|scripts| scripts.values().filter_map(|c| c.as_str()))
    {
        for part in command.split(['&', '|', ';']) {
            let words: Vec<&str> = part.split_whitespace().collect();
            for program in programs {
                let name: Vec<&str> = program.split_whitespace().collect();
                let Some(at) = words.windows(name.len()).position(|w| w == name) else {
                    continue;
                };
                let rest = &words[at + name.len()..];
                files.extend(rest.iter().enumerate().filter_map(|(i, word)| {
                    let word = word.trim_matches(['"', '\'']);
                    let value_of_flag = i > 0 && rest[i - 1].starts_with('-');
                    let file = word.contains('*')
                        || Path::new(word)
                            .extension()
                            .is_some_and(|e| SCRIPT_EXTENSIONS.iter().any(|x| e == *x));
                    (!word.starts_with('-') && !value_of_flag && file).then(|| word.to_string())
                }));
            }
        }
    }
    files
}

/// The strings `key` holds in the objects beneath `at`: a string, or the strings of
/// a list; an array of tables on the way (`[[test]]`) is every table of it.
fn strings_at(root: Option<serde_json::Value>, at: &[&str], key: &str) -> Vec<String> {
    fn items(value: &serde_json::Value) -> Vec<&serde_json::Value> {
        value
            .as_array()
            .map_or_else(|| vec![value], |list| list.iter().collect())
    }
    let mut nodes: Vec<serde_json::Value> = root.into_iter().collect();
    for segment in at {
        nodes = nodes
            .iter()
            .filter_map(|node| node.get(segment))
            .flat_map(items)
            .cloned()
            .collect();
    }
    nodes
        .iter()
        .filter_map(|node| node.get(key))
        .flat_map(items)
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect()
}

/// `key = a b` of an INI section, with the indented lines that continue it.
fn ini_values(text: &str, section: &str, key: &str) -> Vec<String> {
    let mut in_section = false;
    let mut found = false;
    let mut words = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if found {
            if line.starts_with([' ', '\t']) && !trimmed.is_empty() {
                words.extend(trimmed.split_whitespace().map(str::to_string));
                continue;
            }
            break;
        }
        if let Some(name) = trimmed.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            in_section = name.trim() == section;
        } else if in_section {
            if let Some((name, value)) = trimmed.split_once(['=', ':']) {
                if name.trim() == key {
                    found = true;
                    words.extend(value.split_whitespace().map(str::to_string));
                }
            }
        }
    }
    words
}

/// Whether the word found at `at` in `text` is the tail of a longer one (`latest`).
fn names_a_longer_word(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// What the objects a script writes under `key` hold at their own level: the text
/// inside each `key: { .. }` without the objects nested in it.
fn object_under(text: &str, key: &str) -> String {
    let mut held = String::new();
    for (at, _) in text.match_indices(key) {
        if names_a_longer_word(text, at) {
            continue;
        }
        let Some(body) = text[at + key.len()..]
            .trim_start_matches(['"', '\''])
            .trim_start()
            .strip_prefix(':')
            .and_then(|value| value.trim_start().strip_prefix('{'))
        else {
            continue;
        };
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        let mut escaped = false;
        for c in body.chars() {
            if let Some(open) = quote {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == open {
                    quote = None;
                }
            } else if matches!(c, '"' | '\'' | '`') {
                quote = Some(c);
            } else if c == '{' {
                depth += 1;
            } else if c == '}' {
                match depth.checked_sub(1) {
                    Some(inner) => depth = inner,
                    None => break,
                }
                continue;
            }
            if depth == 0 {
                held.push(c);
            }
        }
        held.push('\n');
    }
    held
}

/// The literals that follow `key:` in a script, up to the end of its list
/// (`testMatch: ["a", 'b']`) or the one literal (`testRegex: "x"`); a `/…/`
/// literal is a regular expression, which the second field of the pair says.
fn script_values(text: &str, key: &str) -> Vec<(String, bool)> {
    let mut values = Vec::new();
    for (at, _) in text.match_indices(key) {
        if names_a_longer_word(text, at) {
            continue;
        }
        let after = text[at + key.len()..]
            .trim_start_matches(['"', '\''])
            .trim_start();
        let Some(value) = after.strip_prefix(':') else {
            continue;
        };
        let value = value.trim_start();
        let (body, many) = match value.strip_prefix('[') {
            Some(list) => (list, true),
            None => (value, false),
        };
        let mut chars = body.chars();
        while let Some(quote) = chars.next() {
            if !matches!(quote, '"' | '\'' | '`' | '/') {
                // Commas and blanks between a list's literals; anything else
                // (a variable, the closing bracket) ends what is read.
                if many && (quote == ',' || quote.is_whitespace()) {
                    continue;
                }
                break;
            }
            let regex = quote == '/';
            let mut literal = String::new();
            let mut escaped = false;
            for c in chars.by_ref() {
                if escaped {
                    let plain = if regex {
                        c == '/'
                    } else {
                        matches!(c, '\\' | '"' | '\'' | '`')
                    };
                    if !plain {
                        literal.push('\\');
                    }
                    literal.push(c);
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == quote {
                    break;
                } else {
                    literal.push(c);
                }
            }
            values.push((literal, regex));
            if !many {
                break;
            }
            if regex {
                chars = chars
                    .as_str()
                    .trim_start_matches(char::is_alphabetic)
                    .chars();
            }
        }
    }
    values
}

/// A glob as an anchored regular expression: `*` and `?` stay within a segment,
/// `**/` spans segments, `[..]` classes, `{a,b}` alternatives and the extglob
/// groups `?(..)`, `*(..)`, `+(..)`, `@(..)`. A negated group `!(..)` is not
/// read: the pattern then declares nothing.
pub fn glob_regex(glob: &str) -> Option<regex::Regex> {
    let chars: Vec<char> = glob.chars().collect();
    let mut out = String::from("^");
    let mut closers: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        match c {
            '*' if next == Some('*') => {
                at += 1;
                if chars.get(at + 1) == Some(&'/') {
                    at += 1;
                    out.push_str("(?:.*/)?");
                } else {
                    out.push_str(".*");
                }
            }
            '*' | '?' | '+' | '@' | '!' if next == Some('(') => {
                if c == '!' {
                    return None;
                }
                at += 1;
                out.push_str("(?:");
                closers.push(match c {
                    '?' => ")?",
                    '*' => ")*",
                    '+' => ")+",
                    _ => ")",
                });
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '{' => {
                out.push_str("(?:");
                closers.push(")");
            }
            '(' => {
                out.push_str("(?:");
                closers.push(")");
            }
            '}' | ')' => out.push_str(closers.pop()?),
            '|' | ',' if !closers.is_empty() => out.push('|'),
            '[' => {
                let close = chars[at..].iter().position(|&c| c == ']')? + at;
                let class: String = chars[at + 1..close].iter().collect();
                out.push('[');
                out.push_str(&class.replacen('!', "^", usize::from(class.starts_with('!'))));
                out.push(']');
                at = close;
            }
            other => out.push_str(&regex::escape(&other.to_string())),
        }
        at += 1;
    }
    if !closers.is_empty() {
        return None;
    }
    out.push('$');
    regex::Regex::new(&out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn is_test(p: &str) -> bool {
        is_test_path(Path::new(p))
    }

    #[test]
    fn every_supported_naming_convention_is_recognised() {
        for path in [
            "tests/test_auth.py",
            "src/auth_test.py",
            "web/handler_test.go",
            "ui/widget.test.ts",
            "ui/widget.spec.tsx",
            "ui/widget-spec.js",
            "src/FooTest.java",
            "src/FooTest.kt",
            "src/AuthSpec.scala",
            "src/TestHelpers.kt",
            // Acronym + marker. Every one of these was misclassified as
            // ordinary source while the camel rule demanded a lowercase
            // character before the marker.
            "src/XMLTest.java",
            "src/HTTPTest.go",
            "src/DBTest.kt",
            "src/UITest.swift",
            "src/IOTest.scala",
            "src/MyXMLTest.java",
            "src/JSONSpec.scala",
            "crates/x/tests/integration.rs",
            "src/tests.rs",
            "app/__tests__/widget.jsx",
            "spec/models/user_spec.rb",
        ] {
            assert!(is_test(path), "not recognised as a test: {path}");
        }
    }

    /// The false positive both old implementations shared: a stem that merely
    /// *ends* in the letters `test`, with no word boundary.
    #[test]
    fn an_ordinary_word_ending_in_test_is_not_a_test_file() {
        for path in [
            "src/latest.rs",
            "src/latest.java",
            "src/latest.kt",
            "src/greatest.scala",
            "src/contest.py",
            "src/attest.go",
            "src/testing.rs",
            "src/tester.py",
            "src/manifest.json",
        ] {
            assert!(!is_test(path), "wrongly classified as a test: {path}");
        }
    }

    /// `conftest.py` is pytest infrastructure rather than a test module, and
    /// both previous implementations classified it as non-test. Corpus cases
    /// depend on that, so it must not change.
    #[test]
    fn conftest_is_not_itself_a_test_file() {
        assert!(!is_test("tests_helpers/conftest.py"));
        assert!(!is_test("src/conftest.py"));
    }

    /// A `tests/` directory anywhere in the path wins regardless of filename —
    /// that is how every ecosystem separates its test tree.
    #[test]
    fn a_test_directory_marks_everything_beneath_it() {
        assert!(is_test("tests/fixtures/data_loader.py"));
        assert!(is_test("crates/x/tests/common/mod.rs"));
        assert!(!is_test("src/testdata/loader.py"));
    }
}
