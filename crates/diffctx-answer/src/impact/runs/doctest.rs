//! The runs a doctest makes: the `>>>` examples of a Python file or document and
//! the fenced examples of a Rust one.

use std::path::Path;

use rustc_hash::FxHashSet;

use diffctx_base::testfiles::Bound;
use diffctx_facts::facts::{Fact, ImportKind, Scope};
use diffctx_snapshot::snapshot::workspace::dir_of;

use super::super::ScoredState;
use super::super::changes::rel;
use super::super::dispatch::base_symbol;
use super::super::removed::read_or_note;
use super::super::rust;
use super::{Run, within_projects};

/// A doctest runs, in the file it documents, each function of that file its
/// examples call (`python -m doctest` and pytest's `--doctest-modules` read the
/// `>>>` examples, `cargo test --doc` the fenced ones): the test is the example's
/// line. A doctest is a reach of the function it calls and no more: the tests that
/// reach the function by their own calls are searched for as well ([`all`] holds the
/// runs that settle it).
pub(in crate::impact) fn doctest_runs(state: &ScoredState) -> Vec<Run> {
    let defined: FxHashSet<(&str, &str)> = state
        .all_fragments
        .iter()
        .filter(|f| f.kind.is_definition_kind())
        .filter_map(|f| f.symbol_name.as_deref().map(|n| (f.path(), base_symbol(n))))
        .collect();
    let mut runs = Vec::new();
    let mut rust_read: FxHashSet<&str> = FxHashSet::default();
    let mut python_read: FxHashSet<&str> = FxHashSet::default();
    for f in state.run.scan(&state.all_fragments) {
        let path = f.path();
        if diffctx_base::testfiles::is_test_path(Path::new(&rel(state, path))) {
            continue;
        }
        let shown = rel(state, path);
        if rust::is_rust(path) {
            if !rust_read.insert(path) {
                continue;
            }
            if let Some(text) = state.run.source().read_to_string(Path::new(path)) {
                let calls = diffctx_base::testfiles::rust_doc_example_calls(&text);
                let lines = calls
                    .into_iter()
                    .map(|(row, names)| (row as u32 + 1, names));
                doctest_runs_of(&mut runs, path, &shown, lines, &defined);
            }
        } else if Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("py"))
            && f.content.contains(">>>")
        {
            let calls = diffctx_base::testfiles::doctest_calls(&f.content);
            let lines = calls
                .into_iter()
                .map(|(row, names)| (f.start_line() + row as u32, names));
            doctest_runs_of(&mut runs, path, &shown, lines, &defined);
            if python_read.insert(path) {
                if let Some(text) = state.run.source().read_to_string(Path::new(path)) {
                    let namespace = module_namespace(&shown, &text);
                    imported_doctest_runs(&mut runs, state, &shown, &text, namespace);
                }
            }
        }
    }
    let documents = read_or_note(state, state.run.source().list_paths(&state.root_dir));
    for document in state.run.bounded(&documents).filter(|d| is_document(d)) {
        if let Some(text) = state
            .run
            .source()
            .read_to_string(&state.root_dir.join(document))
            .filter(|text| text.contains(">>>"))
        {
            imported_doctest_runs(&mut runs, state, document, &text, Vec::new());
        }
    }
    within_projects(state, runs)
}

/// Prose a doctest runner reads (`--doctest-glob`) or a reader runs by hand.
fn is_document(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|ext| {
        ["rst", "md", "markdown", "txt"]
            .iter()
            .any(|document| ext.eq_ignore_ascii_case(document))
    })
}

/// What the module-level imports of a Python file bind: the namespace its doctests
/// run in. A relative import is the package of `shown` moved up `relative - 1`
/// levels, as the resolver reads it; a star import binds no name.
fn module_namespace(shown: &str, text: &str) -> Vec<Bound> {
    let Some(blob) = diffctx_facts::facts::local_facts(shown, text) else {
        return Vec::new();
    };
    let mut bound = Vec::new();
    for fact in &blob.facts {
        let Fact::Import(import) = fact else { continue };
        if import.enclosing != Scope::Module
            || import.kind != ImportKind::Static
            || import.star.is_star()
        {
            continue;
        }
        let module = if import.relative == 0 {
            import.module.as_str().to_string()
        } else {
            let mut package = dir_of(shown);
            for _ in 1..import.relative {
                package = dir_of(package);
            }
            let package = package.replace('/', ".");
            [package.as_str(), import.module.as_str()]
                .iter()
                .filter(|part| !part.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(".")
        };
        if module.is_empty() {
            continue;
        }
        if import.names.is_empty() {
            let (local, module) = match &import.default {
                Some(alias) => (alias.as_str(), module.as_str()),
                None => {
                    let head = module.split('.').next().unwrap_or(&module);
                    (head, head)
                }
            };
            bound.push(Bound {
                local: local.to_string(),
                module: module.to_string(),
                name: None,
            });
        }
        for (name, alias) in &import.names {
            bound.push(Bound {
                local: alias.as_ref().unwrap_or(name).to_string(),
                module: module.clone(),
                name: Some(name.to_string()),
            });
        }
    }
    bound
}

/// The run each `>>>` example of `shown` makes of a function another file defines,
/// the example's own imports saying which file.
fn imported_doctest_runs(
    runs: &mut Vec<Run>,
    state: &ScoredState,
    shown: &str,
    text: &str,
    namespace: Vec<Bound>,
) {
    for (row, module, name) in diffctx_base::testfiles::imported_doctest_calls(text, namespace) {
        let module_path = module.replace('.', "/");
        let places = [
            format!("{module_path}.py"),
            format!("{module_path}/__init__.py"),
        ];
        for f in state.all_fragments.iter().filter(|f| {
            f.kind.is_definition_kind()
                && f.symbol_name.as_deref().map(base_symbol) == Some(name.as_str())
        }) {
            let defined_in = rel(state, f.path());
            if defined_in != shown
                && places
                    .iter()
                    .any(|place| defined_in == *place || defined_in.ends_with(&format!("/{place}")))
            {
                runs.push(Run {
                    file: f.path().to_string(),
                    symbol: Some(name.clone()),
                    tests: vec![(shown.to_string(), row as u32 + 1)],
                    shallow: None,
                });
            }
        }
    }
}

/// The run each called name of `file` that the file defines makes of it.
fn doctest_runs_of<'t>(
    runs: &mut Vec<Run>,
    file: &str,
    shown: &str,
    calls: impl Iterator<Item = (u32, Vec<&'t str>)>,
    defined: &FxHashSet<(&str, &str)>,
) {
    for (line, names) in calls {
        for name in names.into_iter().filter(|n| defined.contains(&(file, *n))) {
            runs.push(Run {
                file: file.to_string(),
                symbol: Some(name.to_string()),
                tests: vec![(shown.to_string(), line)],
                shallow: None,
            });
        }
    }
}
