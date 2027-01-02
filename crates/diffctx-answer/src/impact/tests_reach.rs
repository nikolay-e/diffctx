//! Which tests reach a definition.
//!
//! A test reaches code in two ways. It uses it: the test, or a function it calls
//! (two hops up the uses, [`MAX_TEST_HOPS`]), holds a resolved use of the
//! definition, which a cell of the definition's language answers
//! ([`Cell::users`](crate::decide::cell::Cell::users)); and it runs it: the built binary
//! of a crate, the console script a manifest declares, a script spelled by its
//! path on a command line, the key of a framework's entry. Nothing calls those, so
//! each is a [`Run`] the test makes of one entry (`runs`); so is a string a changed
//! definition holds and a test asserts (the literal channel). A pytest fixture is run by the tests and fixtures that ask for
//! it by name, and a scheduled job by the scheduler: the first is read off the
//! fixture's scope ([`TestsReach::fixture_users`]), the second off a test that names the
//! job to the scheduler.
//!
//! For the files no cell reads, the files of the group that spell a name are the
//! users, held to the same bar as a caller, and a test file's name links it to the
//! source it asks for (`testfiles::naming_links`). Nothing here reads the ranking
//! graph. A claim that a definition has no test link is printed only where `any`
//! says tests are in view and the search above it is closed
//! ([`TestsReach::open_above`]): every definition above it is accounted for.

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use diffctx_facts::facts::EntryKind;

use super::cells::{cell_caller, lifted_caller};
use super::changes::{rel, spelling_files};
use super::dispatch::{base_symbol, enclosing_class, is_constructor};
use super::output::TestLink;
use super::removed::{noted, noted_or_default, read_or_note};
use super::runs::{self, RunIndex, TestFilter, spelled_as_command};
use super::rust;
use super::{Cells, Fragment, FragmentId, FragmentKind, Link, MAX_TEST_HOPS, ScoredState};
use diffctx_base::languages::runtime_of;
use diffctx_base::testfiles::{DeclaredTests, naming_links};
use diffctx_base::types::names_word;
use diffctx_occurrence::tokens::Names;
use diffctx_resolve::vocabulary::family::Group;

/// The words that name a test runner, by extension: a file that spells one and
/// is no test file by any rule may be run as tests by a command the answer does
/// not read (`python3 -m unittest checks`, `node --test`).
const RUNNER_WORDS: &[(&[&str], &[&str])] = &[
    (&["py"], &["unittest", "pytest", "nose", "__test__"]),
    (
        &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts"],
        &["node:test", "tape", "uvu", "jasmine", "mocha", "vitest"],
    ),
];

fn runner_words(path: &str) -> &'static [&'static str] {
    let ext = Path::new(path).extension().map(|e| e.to_string_lossy());
    RUNNER_WORDS
        .iter()
        .find(|(exts, _)| ext.as_deref().is_some_and(|e| exts.contains(&e)))
        .map_or(&[], |&(_, words)| words)
}

/// A runner's own configuration (`vitest.config.ts`) and pytest's `conftest.py`: they
/// name the runner without holding tests.
fn supports_runner(shown: &str) -> bool {
    let name = shown.rsplit('/').next().unwrap_or(shown);
    name == "conftest.py" || name.contains(".config.")
}

/// How a route table's run (`Run::shallow`) counts: for `core`, the definition
/// asked about, only where its route renders `core`, however many hops the table
/// is above it; in full where the table is the definition asked about; with no
/// `core`, not above the table.
#[derive(Clone, Copy)]
enum Listed<'f> {
    Never,
    Of(&'f Fragment),
    Any,
}

/// What a use of a definition leads to one hop up: the fragments that hold it,
/// and the tests of a file whose own code does with no fragment to name them
/// (one per use: the file was not fragmented, so each is a test the hop shows).
#[derive(Default)]
struct Up<'a> {
    fragments: Vec<&'a Fragment>,
    tests: Vec<TestLink>,
}

fn in_run(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii()
}

/// The identifier runs of the test fragments' text, each distinct one once, so
/// a name is looked up in one short buffer instead of in every test. It says
/// where the name can be, never less: the caller confirms it in the text.
#[derive(Default)]
struct Spellings {
    runs: String,
    /// Where each run begins in `runs`, and the fragments that hold it.
    held: Vec<(usize, Vec<u32>)>,
}

impl Spellings {
    fn of<'f>(fragments: impl Iterator<Item = &'f Fragment>) -> Self {
        let mut known: FxHashMap<&str, usize> = FxHashMap::default();
        let mut index = Self::default();
        for (at, fragment) in (0u32..).zip(fragments) {
            let runs = fragment.content.split(|c| !in_run(c));
            for run in runs.filter(|run| !run.is_empty()) {
                let id = *known.entry(run).or_insert_with(|| {
                    index.held.push((index.runs.len(), Vec::new()));
                    index.runs.push_str(run);
                    index.runs.push('\n');
                    index.held.len() - 1
                });
                let holders = &mut index.held[id].1;
                if holders.last() != Some(&at) {
                    holders.push(at);
                }
            }
        }
        index
    }

    /// Which of the `among` fragments may spell `name`: those holding its longest
    /// run. A name without one may be anywhere.
    fn may_spell(&self, name: &str, among: usize) -> Vec<bool> {
        let longest = name.split(|c| !in_run(c)).max_by_key(|run| run.len());
        let run = longest.unwrap_or("");
        let mut may = vec![run.is_empty(); among];
        if !run.is_empty() {
            for found in memchr::memmem::find_iter(self.runs.as_bytes(), run) {
                let id = self.held.partition_point(|&(start, _)| start <= found) - 1;
                for &at in &self.held[id].1 {
                    may[at as usize] = true;
                }
            }
        }
        may
    }
}

pub(super) struct TestsReach<'a> {
    state: &'a ScoredState,
    cells: &'a Cells,
    /// The fragments of each file, by the path the answer prints.
    by_rel: FxHashMap<String, Vec<&'a Fragment>>,
    /// The path the answer prints for each path a fragment spells.
    rel_of: FxHashMap<&'a str, String>,
    /// Every path of the repository, as the answer prints it.
    repo_paths: Vec<String>,
    /// The source files no cell reads whose name a test file's asks for.
    named: FxHashSet<String>,
    test_fragments: Vec<&'a Fragment>,
    spellings: OnceCell<Spellings>,
    test_fragment_files: FxHashSet<&'a str>,
    is_test_by_path: FxHashMap<&'a str, bool>,
    runtime_by_path: FxHashMap<&'a str, String>,
    /// Fragments outside test files that sit in a test scope the framework
    /// itself makes: a Rust `#[test]` in an inline `mod tests` (#528), Vitest's
    /// in-source block, a `unittest.TestCase`, a `TEST_CASE` (the scope that holds
    /// an occurrence decides, never the file's path). A fn declared in a named fn of
    /// the scope is that test's helper, lifted to it (`lifted_caller`), never a test.
    inline_tests: FxHashSet<&'a FragmentId>,
    /// The test scopes themselves, by the path the answer prints: a use inside one
    /// belongs to a test although the fragment that holds it is no test's own (a
    /// `proptest! { .. }` block sits in the fragment of its module).
    test_spans: FxHashMap<String, Vec<(u32, u32)>>,
    /// Test files the size cap kept out.
    unread: Vec<String>,
    /// Entries a test runs: binaries (`CARGO_BIN_EXE_<name>`, `cargo_bin("<name>")`:
    /// #391, #678), console scripts, scripts spelled by their path.
    runs: RunIndex,
    /// The `>>>` and fenced examples that call a function of their own file: a test
    /// of it that does not end the search for the tests that call it.
    doctests: RunIndex,
    /// The strings of a changed definition that a test asserts (the literal channel).
    asserted: RunIndex,
    /// The fragments that hold such a string or use one that does: what a test
    /// of the text can reach.
    text_reach: OnceCell<FxHashSet<FragmentId>>,
    /// The repository holds a test file the walk never reached: tests the
    /// change does not touch and nothing links to are still tests in view
    /// (#123), so an absent link is a finding and not a blank.
    repo_tests: bool,
    /// The run's pathspecs left a test file of the repository unread: it may reach
    /// any definition, so no search above one is closed (fj#240).
    tests_outside_scope: bool,
    /// `tested_by` per fragment: callers repeat across changed symbols, and
    /// each answer walks every test fragment.
    memo: RefCell<FxHashMap<FragmentId, (Vec<TestLink>, bool)>>,
    /// Whether the fragment ends the search above it, per fragment.
    stops: RefCell<FxHashMap<FragmentId, bool>>,
    /// Whether the search above the fragment is open, per fragment.
    above: RefCell<FxHashMap<FragmentId, bool>>,
    /// The files the runners' configurations declare tests, whatever their names.
    declared: TestFilter,
    /// The changed files, by the path the answer prints: a test the change itself
    /// touches is named before the others.
    changed: FxHashSet<String>,
    /// Some file no rule reads as a test spells a runner's word ([`RUNNER_WORDS`]):
    /// a command may run tests there that nothing here can see.
    undetermined: OnceCell<bool>,
}

impl<'a> TestsReach<'a> {
    /// Ends at the run's deadline with what it has read. The run is then tripped
    /// for good, so no caller is searched and no claim about a test rests on this
    /// partial reach.
    pub(super) fn build(
        state: &'a ScoredState,
        cells: &'a Cells,
        diff_range: Option<&str>,
        later: &[String],
    ) -> Self {
        let mut by_rel: FxHashMap<String, Vec<&Fragment>> = FxHashMap::default();
        let mut rel_of: FxHashMap<&str, String> = FxHashMap::default();
        for f in state.run.scan(&state.all_fragments) {
            let shown = rel_of
                .entry(f.path())
                .or_insert_with(|| rel(state, f.path()))
                .clone();
            by_rel.entry(shown).or_default().push(f);
        }
        let read_by_a_cell = |path: &str| cells.of(&rel(state, path)).is_some();
        // The files no cell reads that a test file's name asks for: the naming
        // convention is a rule over paths, whatever the ranking linked.
        let listed: Vec<&str> = {
            let mut seen: FxHashSet<&str> = FxHashSet::default();
            state
                .all_fragments
                .iter()
                .map(Fragment::path)
                .filter(|path| seen.insert(*path))
                .collect()
        };
        let is_test_by_path: FxHashMap<&str, bool> = listed
            .iter()
            .copied()
            .map(|path| (path, in_test_path(state, path)))
            .collect();
        let runtime_by_path: FxHashMap<&str, String> = listed
            .iter()
            .copied()
            .map(|path| (path, runtime_of(path)))
            .collect();
        let named: FxHashSet<String> = naming_links(&state.root_dir, &listed)
            .into_iter()
            .filter(|(test, source)| {
                is_test_by_path.get(test).copied().unwrap_or(false)
                    && !read_by_a_cell(source)
                    && state.run.check()
            })
            .map(|(_, source)| source.to_string())
            .collect();
        let mut tests_at: FxHashMap<&str, Vec<(u32, u32)>> = FxHashMap::default();
        let rust_functions = state
            .all_fragments
            .iter()
            .filter(|f| f.kind == FragmentKind::Function && rust::is_rust(f.path()));
        for f in state.run.bounded(rust_functions) {
            tests_at.entry(f.path()).or_insert_with(|| {
                let text = state.run.source().read_to_string(Path::new(f.path()));
                // A read that failed is a loss of its path on the run.
                text.map_or_else(Vec::new, |t| {
                    diffctx_facts::parsers::rust_tests::test_functions(&t).unwrap_or_else(|e| {
                        tracing::warn!("impact: {} is not read as UTF-8 ({e})", f.path());
                        state
                            .run
                            .note(diffctx_snapshot::resource::LimitReason::ReadFailed);
                        Vec::new()
                    })
                })
            });
        }
        for (&spelled, shown) in state.run.bounded(&rel_of) {
            if !tests_at.contains_key(spelled) {
                let scopes = in_source_scopes(state, cells, spelled, shown);
                if !scopes.is_empty() {
                    tests_at.insert(spelled, scopes);
                }
            }
        }
        // Files the runner's configuration declares tests, whatever their names.
        let repo_paths = read_or_note(state, state.run.source().list_paths(&state.root_dir));
        let declared = DeclaredTests::read(
            &repo_paths.iter().map(String::as_str).collect::<Vec<_>>(),
            |path| {
                state
                    .run
                    .source()
                    .read_to_string(&state.root_dir.join(path))
            },
        );
        let mut loaded_read = 0;
        for (&spelled, shown) in state.run.bounded(&rel_of) {
            if declared.is_test(shown)
                || (declared.is_loaded(shown) && {
                    loaded_read += 1;
                    state
                        .run
                        .source()
                        .read_to_string(Path::new(spelled))
                        .and_then(|text| diffctx_facts::facts::local_facts(shown, &text))
                        .is_some_and(|blob| holds_test_calls(&blob))
                })
            {
                tests_at.entry(spelled).or_default().push((1, u32::MAX));
            }
        }
        diffctx_base::profile::count("impact.tests.loaded_read", loaded_read);
        let declared = TestFilter::new(declared);
        let within = |f: &Fragment, (a, b): (u32, u32)| a <= f.start_line() && f.end_line() <= b;
        let in_span = |f: &Fragment| {
            tests_at
                .get(f.path())
                .is_some_and(|spans| spans.iter().any(|&s| within(f, s)))
        };
        let helper = |f: &Fragment| {
            let file = rel_of.get(f.path()).and_then(|shown| by_rel.get(shown));
            file.into_iter().flatten().any(|g| {
                g.kind == FragmentKind::Function
                    && g.symbol_name.is_some()
                    && in_span(g)
                    && g.line_count() > f.line_count()
                    && within(f, (g.start_line(), g.end_line()))
            })
        };
        let inline_tests: FxHashSet<&FragmentId> = (state.all_fragments.iter())
            .filter(|f| in_span(f) && (f.kind != FragmentKind::Function || !helper(f)))
            .map(|f| &f.id)
            .collect();
        let test_spans: FxHashMap<String, Vec<(u32, u32)>> = tests_at
            .iter()
            .filter_map(|(spelled, spans)| Some((rel_of.get(spelled)?.clone(), spans.clone())))
            .collect();
        let test_fragments: Vec<&Fragment> = (state.all_fragments.iter())
            .filter(|f| {
                is_test_by_path.get(f.path()) == Some(&true) || inline_tests.contains(&f.id)
            })
            .collect();
        let test_fragment_files: FxHashSet<&str> =
            test_fragments.iter().map(|t| t.path()).collect();
        let unread: Vec<String> = state
            .run
            .limited_files()
            .into_iter()
            .filter(|f| {
                f.reason == diffctx_snapshot::resource::LimitReason::FileTooLarge
                    && declared.runs(&f.path)
            })
            .map(|f| f.path)
            .collect();
        let spelled: FxHashMap<&str, &str> = rel_of
            .iter()
            .map(|(path, shown)| (shown.as_str(), *path))
            .collect();
        let (runs, asserted) =
            runs::all(state, cells, diff_range, &spelled, declared.inner(), later);
        let runs = RunIndex::new(runs);
        let doctests = RunIndex::new(runs::doctest_runs(state));
        let asserted = RunIndex::new(asserted);
        let repo_tests = test_fragments.is_empty()
            && named.is_empty()
            && runs.is_empty()
            && doctests.is_empty()
            && asserted.is_empty()
            && repo_holds_test_file(state, &declared, |_| true);
        let tests_outside_scope = !state.scope.is_empty()
            && repo_holds_test_file(state, &declared, |path| {
                !diffctx_snapshot::source::in_scope(&state.root_dir, path, &state.scope)
            });
        Self {
            state,
            cells,
            by_rel,
            rel_of,
            repo_paths,
            named,
            test_fragments,
            spellings: OnceCell::new(),
            test_fragment_files,
            is_test_by_path,
            runtime_by_path,
            inline_tests,
            test_spans,
            unread,
            runs,
            doctests,
            asserted,
            text_reach: OnceCell::new(),
            repo_tests,
            tests_outside_scope,
            memo: RefCell::default(),
            stops: RefCell::default(),
            above: RefCell::default(),
            declared,
            changed: super::changes::changed_rels(state).collect(),
            undetermined: OnceCell::new(),
        }
    }

    /// Whether a file of the repository outside the test scopes spells a word of
    /// its language's runners, a file with no fragment too (`__test__ = {...}`):
    /// the tests it may hold are neither in view nor absent.
    fn undetermined(&self) -> bool {
        *self.undetermined.get_or_init(|| {
            self.state.run.bounded(&self.repo_paths).any(|shown| {
                let words = runner_words(shown);
                !words.is_empty()
                    && !self.is_test_file(shown)
                    && !self.test_spans.contains_key(shown.as_str())
                    && !supports_runner(shown)
                    && self
                        .state
                        .run
                        .source()
                        .read_to_string(&self.state.root_dir.join(shown))
                        .is_some_and(|text| words.iter().any(|word| names_word(&text, word, &[])))
            })
        })
    }

    pub(super) fn any(&self) -> bool {
        self.undetermined()
            || !self.test_fragments.is_empty()
            || !self.named.is_empty()
            || !self.runs.is_empty()
            || !self.doctests.is_empty()
            || !self.asserted.is_empty()
            || self.repo_tests
    }

    /// A test file the size cap kept out that spells the caller's name, among the
    /// files of the caller's own group.
    pub(super) fn unread_naming(&self, caller: &Fragment, own: &str) -> Option<String> {
        let name = caller.symbol_name.as_deref().map(base_symbol)?;
        let group = Group::of_name(own)?;
        let tokens = noted(self.state, self.cells.group_tokens(self.state, group))?;
        let names = Names::new([name]);
        self.unread
            .iter()
            .find(|path| {
                group.has_path(path)
                    && tokens.spells(path, &names) == Some(true)
                    && !self.cells.of(path).is_some_and(|cell| cell.is_bound(path))
            })
            .cloned()
    }

    /// A test file by its name or by a runner's configuration, as the answer prints it.
    pub(super) fn is_test_file(&self, shown: &str) -> bool {
        self.declared.runs(shown)
    }

    fn in_test_span(&self, shown: &str, line: u32) -> bool {
        self.test_spans
            .get(shown)
            .is_some_and(|spans| spans.iter().any(|&(a, b)| a <= line && line <= b))
    }

    /// Whether `f` stands among tests, a test itself or a helper: no API, and no gap.
    pub(super) fn among_tests(&self, f: &Fragment) -> bool {
        self.inline_tests.contains(&f.id)
            || (self.is_test_by_path.get(f.path()).copied())
                .unwrap_or_else(|| in_test_path(self.state, f.path()))
    }

    pub(super) fn is_test(&self, f: &Fragment) -> bool {
        self.among_tests(f) && (self.inline_tests.contains(&f.id) || !self.tests_nothing(f))
    }

    /// Whether `f` stands in a test file and tests nothing: a data file, or a helper
    /// nothing calls (fj#598).
    fn tests_nothing(&self, f: &Fragment) -> bool {
        holds_data(f.path()) || self.helper_used(f) == Some(false)
    }

    /// Of a function no runner takes by its name or its mark, whether something uses it.
    fn helper_used(&self, f: &Fragment) -> Option<bool> {
        let name = f.symbol_name.as_deref().map_or("", base_symbol);
        let lower = name.to_ascii_lowercase();
        let run = f.content.trim_start().starts_with(['@', '#'])
            || RUN_BY_NAME.split(' ').any(|run| lower.starts_with(run));
        let (cell, shown) = self.cell_of(f).filter(|_| !run)?;
        cell.function_used(shown, name, (f.start_line(), f.end_line()))
    }

    /// Whether `f` is a step to a test and not one: a helper something in the tests calls (fj#622).
    fn is_step(&self, f: &Fragment) -> bool {
        self.is_test(f) && !self.inline_tests.contains(&f.id) && self.helper_used(f) == Some(true)
    }

    fn runtime_of(&self, path: &str) -> Cow<'_, str> {
        self.runtime_by_path.get(path).map_or_else(
            || Cow::Owned(runtime_of(path)),
            |tag| Cow::Borrowed(tag.as_str()),
        )
    }

    /// The cell that reads the file of `f`, with the path the answer prints.
    fn cell_of(&self, f: &Fragment) -> Option<(&'a crate::decide::cell::Cell, &str)> {
        let shown = self.rel_of.get(f.path())?;
        Some((self.cells.of(shown)?, shown.as_str()))
    }

    /// The tests that guard a caller: each names the caller's symbol in code and
    /// reaches the caller's module — the same bar a caller has to clear. A
    /// bare name match (`render` in a Rust test, `render()` in a Python
    /// script) attributed guards to tests that never import the file (#312),
    /// and a test edge to the file proves the file is tested, not the caller.
    /// A test function names itself; a run of an entry names the file only.
    fn direct(&self, caller: &Fragment, link: &Link, listed: Listed<'_>) -> Vec<TestLink> {
        if self.is_test(caller) {
            return vec![named_test(caller)];
        }
        // A chunk inside a long function is named `main[88]`; the test
        // names `main`.
        let name = caller.symbol_name.as_deref().map(base_symbol);
        let mut found: Vec<TestLink> = self
            .entered_by(&self.runs, caller, listed)
            .chain(self.entered_by(&self.asserted, caller, listed))
            .collect();
        // A test that does not spell the name cannot link to it.
        if let Some(name) = name.filter(|s| s.len() >= 3) {
            let caller_rt = self.runtime_of(caller.path());
            let spelled = memchr::memmem::Finder::new(name);
            let tests = self.test_fragments.iter().copied();
            let spellings = self
                .spellings
                .get_or_init(|| Spellings::of(self.state.run.scan(tests.clone())));
            found.extend(
                tests
                    .clone()
                    .zip(spellings.may_spell(name, self.test_fragments.len()))
                    .filter_map(|(t, may)| may.then_some(t))
                    .filter(|t| {
                        let rt = self.runtime_of(t.path());
                        (caller_rt.is_empty() || rt.is_empty() || rt == caller_rt)
                            && spelled.find(t.content.as_bytes()).is_some()
                            && link(t, caller)
                            && self.is_test(t)
                            && !self.is_step(t)
                    })
                    .map(named_test),
            );
        }
        found
    }

    /// The tests of the runs that enter `caller`.
    fn entered_by<'r>(
        &'r self,
        runs: &'r RunIndex,
        caller: &'r Fragment,
        listed: Listed<'r>,
    ) -> impl Iterator<Item = TestLink> + 'r {
        runs.entering(caller)
            .filter(move |run| match (&run.shallow, listed) {
                (None, _) | (_, Listed::Any) => true,
                (Some(places), Listed::Of(core)) => places.iter().any(|(file, symbol)| {
                    file == core.path()
                        && core.symbol_name.as_deref().map(base_symbol) == Some(symbol.as_str())
                }),
                (Some(_), Listed::Never) => false,
            })
            .flat_map(|run| &run.tests)
            .map(|(path, line)| {
                let name = self
                    .cells
                    .of(path)
                    .and_then(|cell| cell.function_at(path, *line))
                    .map(str::to_string);
                test_at(path.clone(), name)
            })
    }

    /// Every test that reaches the caller at the fewest hops, the ones the change
    /// touches first, then in path then name order, and the function in between when the test calls something that
    /// calls it — a public tool over a helper is how most code is tested
    /// (#348). Up to [`MAX_TEST_HOPS`] hops up the uses; none: no test.
    pub(super) fn tested_by(
        &self,
        caller: &'a Fragment,
        core: Option<&Fragment>,
        state: &ScoredState,
        by_id: &FxHashMap<&FragmentId, &'a Fragment>,
        link: &Link,
    ) -> Vec<TestLink> {
        self.reach(caller, core, state, by_id, link).0
    }

    /// Whether the tests of `caller` are the nearest only: a user above the
    /// level the walk stopped at was left unwalked, or a use on the walked path is
    /// hedged (a dispatch, an operator or a protocol call no use names).
    pub(super) fn nearest_only(
        &self,
        caller: &'a Fragment,
        core: Option<&Fragment>,
        state: &ScoredState,
        by_id: &FxHashMap<&FragmentId, &'a Fragment>,
        link: &Link,
    ) -> bool {
        self.reach(caller, core, state, by_id, link).1
    }

    fn reach(
        &self,
        caller: &'a Fragment,
        core: Option<&Fragment>,
        state: &ScoredState,
        by_id: &FxHashMap<&FragmentId, &'a Fragment>,
        link: &Link,
    ) -> (Vec<TestLink>, bool) {
        // Which tables' runs count depends on `core`: an answer for it is not the caller's.
        let memoed = core.is_none() || !self.runs.listed;
        if let Some(known) = memoed
            .then(|| self.memo.borrow().get(&caller.id).cloned())
            .flatten()
        {
            return known;
        }
        let (mut answer, nearest) = self.walk_up(caller, core, state, by_id, link);
        for test in &mut answer {
            test.path = rel(state, &test.path);
        }
        answer.sort_by(|a, b| {
            let untouched = |t: &TestLink| !self.changed.contains(&t.path);
            untouched(a).cmp(&untouched(b)).then_with(|| a.cmp(b))
        });
        answer.dedup();
        let known = (answer, nearest || state.run.tripped());
        if memoed {
            self.memo
                .borrow_mut()
                .insert(caller.id.clone(), known.clone());
        }
        known
    }

    /// The definition whose users are the users of `f`: the class, for the
    /// constructor its language builds classes by; else `f`.
    fn stood_for(&self, f: &'a Fragment, shown: &str) -> &'a Fragment {
        f.symbol_name
            .as_deref()
            .is_some_and(|name| is_constructor(shown, name))
            .then(|| {
                self.by_rel
                    .get(shown)
                    .and_then(|file| enclosing_class(f, file))
            })
            .flatten()
            .unwrap_or(f)
    }

    /// One hop up the uses of `f`: a cell's resolved uses where a cell reads the
    /// file, the ranking graph's semantic edges, held to `link`, where none does.
    fn up(&self, f: &'a Fragment, state: &ScoredState, link: &Link) -> Up<'a> {
        let mut up = Up::default();
        if let Some((cell, shown)) = self.cell_of(f) {
            let Some(name) = f.symbol_name.as_deref().map(base_symbol) else {
                return up;
            };
            let used = self.stood_for(f, shown);
            let used_name = used.symbol_name.as_deref().map_or(name, base_symbol);
            for (file, line) in cell.users(shown, used_name, (used.start_line(), used.end_line())) {
                // A use in a local variable or an arrow is the function's: it is
                // the function a test calls.
                let user = self.by_rel.get(&file).and_then(|fragments| {
                    cell_caller(fragments, line).map(|user| lifted_caller(fragments, user, self))
                });
                let scoped =
                    user.is_none_or(|user| !self.is_test(user)) && self.in_test_span(&file, line);
                match user {
                    Some(user) if !scoped => up.fragments.push(user),
                    _ if scoped || (self.is_test_file(&file) && !holds_data(&file)) => {
                        let name = self
                            .cells
                            .of(&file)
                            .and_then(|cell| cell.function_at(&file, line))
                            .map(str::to_string);
                        up.tests.push(test_at(file, name));
                    }
                    _ => {}
                }
            }
            if super::entry::is_pytest_fixture(f) {
                self.fixture_users(cell, shown, f, name, &mut up);
            }
            return up;
        }
        let Some(name) = f.symbol_name.as_deref().map(base_symbol) else {
            return up;
        };
        let Some(shown) = self.rel_of.get(f.path()) else {
            return up;
        };
        // The files of the group that spell the name, for the files no cell reads:
        // the text level's users, held to `link`.
        for path in spelling_files(state, self.cells, shown, &[name.to_string()]) {
            for user in self.by_rel.get(&path).into_iter().flatten().copied() {
                if user.id != f.id && !user.kind.is_signature() && link(user, f) {
                    up.fragments.push(user);
                }
            }
        }
        up
    }

    /// The fixture's name as its users ask for it, and the functions of its scope
    /// that could: the fixture's file, or beneath the directory of a
    /// `conftest.py` unless a nearer fixture of the same name overrides it.
    fn fixture_scope(
        &self,
        cell: Option<&crate::decide::cell::Cell>,
        shown: &str,
        fixture: &'a Fragment,
        name: &str,
    ) -> (String, Vec<&'a Fragment>) {
        let asked = cell
            .map_or_else(Vec::new, |cell| {
                noted_or_default(
                    self.state,
                    cell.framework_entries_at(
                        shown,
                        name,
                        (fixture.start_line(), fixture.end_line()),
                    ),
                )
            })
            .into_iter()
            .find(|(kind, _)| *kind == EntryKind::Fixture)
            .and_then(|(_, framework)| framework.label)
            .unwrap_or_else(|| name.to_string());
        let own = Path::new(fixture.path());
        let conftest = own.file_name().and_then(|n| n.to_str()) == Some("conftest.py");
        let scope = own.parent().filter(|_| conftest);
        let in_scope = |path: &str| match scope {
            Some(dir) => Path::new(path).starts_with(dir),
            None => path == fixture.path(),
        };
        let members: Vec<&'a Fragment> = self
            .state
            .all_fragments
            .iter()
            .filter(|f| f.id != fixture.id && in_scope(f.path()))
            .collect();
        let overriding: Vec<String> = members
            .iter()
            .filter(|f| {
                f.symbol_name.as_deref().map(base_symbol) == Some(asked.as_str())
                    && super::entry::is_pytest_fixture(f)
            })
            .map(|f| f.path().to_string())
            .collect();
        let overridden = |path: &str| {
            overriding.iter().any(|own| {
                let own = Path::new(own);
                let beneath = own
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| *n == "conftest.py")
                    .and_then(|_| own.parent());
                beneath.map_or_else(
                    || Path::new(path) == own,
                    |dir| Path::new(path).starts_with(dir),
                )
            })
        };
        let members = members
            .into_iter()
            .filter(|f| !overridden(f.path()))
            .collect();
        (asked, members)
    }

    /// The functions that ask for a pytest fixture, which no call names: by a
    /// parameter (the line of the `def`) or by `usefixtures` (the line the
    /// function starts at).
    pub(super) fn fixture_askers(
        &self,
        cell: Option<&crate::decide::cell::Cell>,
        shown: &str,
        fixture: &'a Fragment,
        name: &str,
    ) -> Vec<(&'a Fragment, u32)> {
        let (asked, members) = self.fixture_scope(cell, shown, fixture, name);
        members
            .into_iter()
            .filter_map(|f| asks_for(f, &asked).map(|line| (f, line)))
            .collect()
    }

    /// What a fixture leads to one hop up: the functions that ask for it, and for
    /// an autouse fixture a test of its scope.
    fn fixture_users(
        &self,
        cell: &crate::decide::cell::Cell,
        shown: &str,
        fixture: &'a Fragment,
        name: &str,
        up: &mut Up<'a>,
    ) {
        let (asked, members) = self.fixture_scope(Some(cell), shown, fixture, name);
        if is_autouse(fixture) && up.tests.is_empty() {
            up.tests.extend(
                members
                    .iter()
                    .filter(|f| self.is_test(f))
                    .map(|f| f.path())
                    .min()
                    .map(|path| test_at(path.to_string(), None)),
            );
        }
        up.fragments.extend(
            members
                .into_iter()
                .filter(|f| asks_for(f, &asked).is_some()),
        );
    }

    fn walk_up(
        &self,
        caller: &'a Fragment,
        core: Option<&Fragment>,
        state: &ScoredState,
        by_id: &FxHashMap<&FragmentId, &'a Fragment>,
        link: &Link,
    ) -> (Vec<TestLink>, bool) {
        // A user the walk leaves unwalked: one that is no test, or a test the list
        // does not name.
        let leaves = |f: &'a Fragment, found: &[TestLink]| -> bool {
            let up = self.up(f, state, link);
            let named = |path: &str, name: Option<&str>| {
                found
                    .iter()
                    .any(|t| t.path == path && t.name.as_deref() == name)
            };
            up.fragments.iter().any(|u| {
                !self.is_test(u) || !named(u.path(), u.symbol_name.as_deref().map(base_symbol))
            }) || up.tests.iter().any(|t| !named(&t.path, t.name.as_deref()))
        };
        let mut doctests: Vec<_> = (self.entered_by(&self.doctests, caller, Listed::Any)).collect();
        let mut found = self.direct(caller, link, core.map_or(Listed::Any, Listed::Of));
        // The helpers on the way, named when no test above them is in view.
        let mut steps = Vec::new();
        if self.is_step(caller) {
            steps.append(&mut found);
        }
        if !found.is_empty() {
            // A caller that is itself the test it found has no tests above it to miss.
            let itself = found.iter().any(|t| {
                t.path == caller.path()
                    && t.name.as_deref() == caller.symbol_name.as_deref().map(base_symbol)
            });
            let nearest = !itself && (self.hedged(caller) || leaves(caller, &found));
            found.extend(doctests);
            return (found, nearest);
        }
        // A chunk of a long definition (`Output[35]`) is reached by what
        // reaches the definition: the graph's edges end at the whole.
        let name = caller.symbol_name.as_deref().map(base_symbol);
        let whole = (caller.symbol_name.as_deref() != name)
            .then(|| {
                by_id.values().copied().filter(|f| {
                    f.symbol_name.as_deref() == name
                        && f.path() == caller.path()
                        && f.start_line() <= caller.start_line()
                        && f.end_line() >= caller.end_line()
                })
            })
            .into_iter()
            .flatten()
            .max_by_key(|f| f.line_count());
        let mut frontier: Vec<&Fragment> = std::iter::once(caller).chain(whole).collect();
        let mut seen: FxHashSet<&FragmentId> = frontier.iter().map(|f| &f.id).collect();
        for _ in 0..MAX_TEST_HOPS {
            let mut next = Vec::new();
            let mut found = Vec::new();
            for &f in &frontier {
                let up = self.up(f, state, link);
                found.extend(up.tests);
                next.extend(up.fragments.into_iter().filter(|u| seen.insert(&u.id)));
            }
            for up in &next {
                if self.is_test(up) {
                    let into = if self.is_step(up) {
                        &mut steps
                    } else {
                        &mut found
                    };
                    into.extend(self.direct(up, link, Listed::Never));
                } else {
                    let through = |test| TestLink {
                        via: up.symbol_name.clone(),
                        ..test
                    };
                    let listed = core.map_or(Listed::Never, Listed::Of);
                    found.extend(self.direct(up, link, listed).into_iter().map(through));
                    let entered = self.entered_by(&self.doctests, up, Listed::Any);
                    doctests.extend(entered.map(through));
                }
            }
            if !found.is_empty() {
                let nearest = frontier.iter().any(|f| self.hedged(f))
                    || next
                        .iter()
                        .any(|u| !self.is_test(u) && (self.hedged(u) || leaves(u, &found)));
                found.extend(doctests);
                return (found, nearest);
            }
            frontier = next;
        }
        steps.extend(doctests);
        (steps, !frontier.is_empty())
    }

    /// Whether the search for a test of `caller`, a caller of `core`, is open: the
    /// search above it is, or a test asserts text `core` renders (a string it holds
    /// or one a definition it uses holds) and may reach the caller by a path nothing
    /// here traces, a page that renders it.
    pub(super) fn caller_open(&self, caller: &'a Fragment, core: &Fragment, link: &Link) -> bool {
        self.open_above(caller, link, true) || self.asserts_text_of(core, link)
    }

    fn asserts_text_of(&self, f: &Fragment, link: &Link) -> bool {
        let state: &'a ScoredState = self.state;
        self.text_reach
            .get_or_init(|| {
                let mut reached = FxHashSet::default();
                let mut frontier: Vec<&'a Fragment> = state
                    .run
                    .bounded(&state.all_fragments)
                    .filter(|held| self.asserted.entering(held).next().is_some())
                    .collect();
                for _ in 0..=MAX_TEST_HOPS {
                    frontier = state
                        .run
                        .bounded(frontier)
                        .filter(|held| reached.insert(held.id.clone()))
                        .flat_map(|held| self.up(held, state, link).fragments)
                        .collect();
                }
                diffctx_base::profile::count("impact.tests.asserted", reached.len() as u64);
                reached
            })
            .contains(&f.id)
            || state.run.tripped()
    }

    /// Ends the search above it: a test, one that names it, or a definition whose
    /// occurrence account holds a hedge (a file no cell reads has none).
    /// A route table's run names the table, not what it lists: it ends nothing above.
    fn stops(&self, f: &Fragment, link: &Link) -> bool {
        if let Some(&known) = self.stops.borrow().get(&f.id) {
            return known;
        }
        let stops = self.is_test(f)
            || !self.direct(f, link, Listed::Never).is_empty()
            || self
                .entered_by(&self.doctests, f, Listed::Any)
                .next()
                .is_some()
            || self.hedged(f);
        self.stops.borrow_mut().insert(f.id.clone(), stops);
        stops
    }

    /// Whether the occurrence account of `f` holds a hedge: some use of it is
    /// unresolved, a dispatch, or an operator or protocol call nothing names.
    fn hedged(&self, f: &Fragment) -> bool {
        let name = f.symbol_name.as_deref().map(base_symbol);
        (self.cell_of(f).zip(name)).is_some_and(|((cell, shown), name)| {
            cell.define(shown, name, (f.start_line(), f.end_line()))
                .iter()
                .any(|changed| cell.hedged(changed))
        })
    }

    /// Whether a test could reach `f` unnamed: the uses above it hold a test past
    /// the hop bound or a use that stops the search (`f` too when `own`: a caller
    /// no test names), a test asserts a string of `f` too many files spell to name
    /// it, or the run stopped. An absence needs a closed search.
    pub(super) fn open_above(&self, f: &'a Fragment, link: &Link, own: bool) -> bool {
        self.tests_outside_scope
            || self.undetermined()
            || (own && self.stops(f, link))
            || self.asserted.entering(f).any(|run| run.tests.is_empty())
            || self.reaches_open(f, link)
    }

    /// The search above `f`, once per fragment: a closed search closes everything it
    /// visited, an open one the path to its find.
    fn reaches_open(&self, f: &'a Fragment, link: &Link) -> bool {
        if let Some(&open) = self.above.borrow().get(&f.id) {
            return open || !self.state.run.check();
        }
        let mut parent = FxHashMap::from_iter([(&f.id, &f.id)]);
        let mut todo = vec![f];
        let mut found = None;
        'walk: while let Some(at) = todo.pop() {
            let up = self.up(at, self.state, link);
            if !self.state.run.check() || !up.tests.is_empty() {
                found = Some(at);
                break;
            }
            for user in up.fragments {
                let known = self.above.borrow().get(&user.id).copied();
                if self.stops(user, link) || known == Some(true) {
                    found = Some(at);
                    break 'walk;
                }
                if known.is_none() && !parent.contains_key(&user.id) {
                    parent.insert(&user.id, &at.id);
                    todo.push(user);
                }
            }
        }
        let mut above = self.above.borrow_mut();
        let Some(mut at) = found.map(|at| &at.id) else {
            above.extend(parent.keys().map(|&id| (id.clone(), false)));
            return false;
        };
        while above.insert(at.clone(), true).is_none() {
            at = parent[at];
        }
        true
    }

    pub(super) fn file_tested(
        &self,
        caller: &Fragment,
        reaches_file: &dyn Fn(&Fragment, &Fragment) -> bool,
    ) -> bool {
        if let Some((cell, shown)) = self.cell_of(caller) {
            return cell.reached_from(shown).any(|user| self.is_test_file(user))
                || self.test_fragment_files.contains(caller.path());
        }
        self.named.contains(caller.path())
            || self.test_fragments.iter().any(|t| reaches_file(t, caller))
    }
}

/// What a runner's own rule starts the name of a function it calls with.
const RUN_BY_NAME: &str = "test bench fuzz example pytest_ setup teardown load_tests";

fn in_test_path(state: &ScoredState, path: &str) -> bool {
    diffctx_base::testfiles::is_test_path(Path::new(&rel(state, path)))
}

fn holds_data(path: &str) -> bool {
    let data = [".json", ".jsonl", ".ndjson", ".csv", ".tsv"];
    data.iter().any(|ext| path.ends_with(ext))
}

/// A test function as a link names it: its file and its name.
const fn test_at(path: String, name: Option<String>) -> TestLink {
    TestLink {
        path,
        name,
        via: None,
    }
}

fn named_test(test: &Fragment) -> TestLink {
    let name = test.symbol_name.as_deref().map(base_symbol);
    test_at(test.path().to_string(), name.map(str::to_string))
}

/// The line spans of `spelled` (as the answer prints it, `shown`) that the
/// framework's rule makes test scopes although the file is no test file by name.
/// The token index says which files could hold one before any is read.
fn in_source_scopes(
    state: &ScoredState,
    cells: &Cells,
    spelled: &str,
    shown: &str,
) -> Vec<(u32, u32)> {
    let path = Path::new(shown);
    let markers = diffctx_base::testfiles::in_source_markers(path);
    if markers.is_empty() || diffctx_base::testfiles::is_test_path(path) {
        return Vec::new();
    }
    let names = Names::new(markers.iter().copied());
    let spells = Group::of_name(shown)
        .and_then(|group| noted(state, cells.group_tokens(state, group)))
        .and_then(|tokens| tokens.spells(shown, &names));
    if spells != Some(true) {
        return Vec::new();
    }
    state
        .run
        .source()
        .read_to_string(Path::new(spelled))
        .map_or_else(Vec::new, |text| {
            diffctx_base::testfiles::in_source_test_scopes(path, &text)
        })
}

/// The lines of `f` before its own `def`: its decorators, however they wrap.
fn declaration(f: &Fragment) -> impl Iterator<Item = &str> {
    f.content.lines().take_while(|line| {
        let line = line.trim_start();
        !(line.starts_with("def ") || line.starts_with("async def "))
    })
}

/// `@pytest.fixture(autouse=True)`: every test of the fixture's scope asks for it.
fn is_autouse(fixture: &Fragment) -> bool {
    declaration(fixture).any(|line| line.replace(' ', "").contains("autouse=True"))
}

/// The line at which `f` asks for the fixture `name`: its `def` when a parameter
/// is the name, the function's first line for `@pytest.mark.usefixtures("name")`.
fn asks_for(f: &Fragment, name: &str) -> Option<u32> {
    super::entry::names_parameter(f, name).or_else(|| {
        declaration(f)
            .any(|line| line.contains("usefixtures") && spelled_as_command(line, name))
            .then(|| f.start_line())
    })
}

/// Whether the tree the run reads holds any test file, linked or not.
fn repo_holds_test_file(
    state: &ScoredState,
    declared: &TestFilter,
    wanted: impl Fn(&Path) -> bool,
) -> bool {
    let listing = noted(
        state,
        state.run.source().list().map_err(anyhow::Error::from),
    );
    listing.is_some_and(|listing| {
        state
            .run
            .bounded(&listing.blobs)
            .any(|b| wanted(&b.path) && declared.runs(&rel(state, &b.path.to_string_lossy())))
    })
}

/// Whether a script's facts hold a call of a test registrar: `describe(`, `it(`,
/// `test(` or a member call on one (`describe.each(..)`, `it.only(..)`). A file a
/// runner loads beside the code it tests is a test only when it does; `re.test(s)`
/// is a call of `test` on something else, and so is a name the file binds itself (a
/// definition, an import, a parameter or a local called `it`): the runner's global
/// is not what the call reaches.
fn holds_test_calls(blob: &diffctx_facts::facts::BlobFacts) -> bool {
    use diffctx_facts::facts::{Fact, Receiver, UseKind};
    const REGISTRARS: [&str; 3] = ["describe", "it", "test"];
    let binds = |name: &str| {
        blob.facts.iter().any(|fact| match fact {
            Fact::Definition(def) => def.local.name.as_str() == name,
            Fact::LocalBinding(local) => local.name.as_str() == name,
            Fact::Import(import) => {
                import.default.as_ref().is_some_and(|d| d.as_str() == name)
                    || import.star.alias().is_some_and(|a| a.as_str() == name)
                    || import
                        .names
                        .iter()
                        .any(|(n, alias)| alias.as_ref().unwrap_or(n).as_str() == name)
            }
            _ => false,
        })
    };
    blob.facts.iter().any(|fact| match fact {
        Fact::Reference(r) if r.use_kind == UseKind::Call => {
            let registrar = match r.qualifier.first() {
                None if r.receiver == Receiver::None => Some(&r.name),
                None => None,
                Some(root) => Some(root),
            };
            registrar
                .is_some_and(|name| REGISTRARS.contains(&name.as_str()) && !binds(name.as_str()))
        }
        _ => false,
    })
}
