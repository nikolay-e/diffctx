//! The definitions a run lays over the fragments (the overlay): names a file defines
//! that a pattern over its lines does not see. What a use reaches is the cells'
//! (`decide.rs`), never read from here.

mod css;
mod helm;
mod javascript;
mod prometheus;
mod python;
mod shell;
mod sql;

use std::path::Path;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use diffctx_base::types::{Fragment, FragmentId, FragmentKind};
use diffctx_snapshot::snapshot::RunBudget;
use diffctx_snapshot::source::Source;

use crate::facts::{DefKind, Fact, Language, local_facts, on_workers};

/// How many files' texts are held at once while their declarations are read.
const SLICE: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    Python,
    Js,
}

fn reader_of(path: &str) -> Option<Reader> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)?;
    match ext.as_str() {
        "py" | "pyi" | "pyw" => Some(Reader::Python),
        // A page's inline scripts are JavaScript (#420), an Astro page's code TypeScript.
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "html" | "htm" | "astro" => {
            Some(Reader::Js)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeclKind {
    Function,
    Class,
    /// A name an assignment binds or a body states as a member — `TABLE =
    /// …`, `self.x = …`, a field, an interface member: a declaration the
    /// fragmenter does not cut on its own.
    Assignment,
}

#[derive(Debug, Clone)]
struct Declaration {
    name: String,
    kind: DeclKind,
    /// Decorators included.
    lines: (u32, u32),
    /// The class whose body declares it: a method, a field.
    class: Option<String>,
    /// The function it is local to: only that function's lines reach it.
    scope: Option<(u32, u32)>,
}

/// A file's declarations as `(name, lines, kind)`, read from its path and
/// text: a page's code is its inline scripts.
type Declarations = fn(&str, &str) -> Vec<(Option<String>, (u32, u32), FragmentKind)>;

fn declarations_of(path: &str) -> Option<Declarations> {
    match reader_of(path) {
        Some(Reader::Python) => Some(|_, text| python_assignments(text)),
        Some(Reader::Js) => Some(javascript::declarations),
        None if sql::is_sql(path) => Some(|_, text| sql::declarations(text)),
        None if helm::is_template(path) => Some(|_, text| helm::declarations(text)),
        None if prometheus::is_rule_file(path) => Some(|_, text| prometheus::declarations(text)),
        None if css::is_stylesheet(path) => Some(|_, text| css::declarations(text)),
        None if shell::may_be_script(path) => Some(shell::variables),
        None => holds_values(path).then_some(stated_values as Declarations),
    }
}

/// The languages whose fields and constants the fragmenter leaves in the text
/// between the definitions it cuts: one standing between two methods had no name,
/// so it was no definition and no caller's tests were looked for through it (gh#1119).
fn holds_values(path: &str) -> bool {
    use Language::{C, Cpp, Go, Java, Php, Rust, Swift};
    // A fragment's path is absolute, which `RepoPath::new` refuses.
    Language::from_path(&diffctx_snapshot::snapshot::RepoPath::unchecked(
        path.to_string(),
    ))
    .is_some_and(|language| matches!(language, C | Cpp | Go | Java | Php | Rust | Swift))
}

fn stated_values(path: &str, text: &str) -> Vec<(Option<String>, (u32, u32), FragmentKind)> {
    use DefKind::{Constant, Field, Property, Variable};
    let facts = local_facts(path, text).map_or_else(Vec::new, |blob| blob.facts);
    (facts.iter())
        .filter_map(|fact| match fact {
            Fact::Definition(d) if matches!(d.kind, Constant | Field | Property | Variable) => {
                let name = d.local.name.as_str().to_string();
                Some((Some(name), d.span.lines, FragmentKind::Property))
            }
            _ => None,
        })
        .collect()
}

/// Module- and class-level assignments of a Python file, laid over the
/// fragments as definitions (#420, #488).
fn python_assignments(text: &str) -> Vec<(Option<String>, (u32, u32), FragmentKind)> {
    python::facts(text).map_or_else(Vec::new, |facts| {
        facts
            .declarations
            .iter()
            .filter(|d| d.kind == DeclKind::Assignment)
            .map(|d| (Some(d.name.clone()), d.lines, FragmentKind::Property))
            .collect()
    })
}

/// Definitions a model reads that the fragmenter does not cut: Python
/// assignments (#420, #488), JavaScript properties of the global object or
/// of the module's exports (#426), TypeScript interface members and class
/// fields (#488), SQL routines and views (#459), an Astro page's functions, the
/// fields and constants of the languages `holds_values` names (gh#1119).
/// A fragment spanning exactly the definition becomes it, and keeps its kind
/// when it already is a definition's (an arrow assigned to `self.serveShell`).
pub fn overlay_definitions(fragments: &mut Vec<Fragment>, source: &Source) {
    let mut paths: Vec<Arc<str>> = fragments
        .iter()
        .filter(|f| declarations_of(f.path()).is_some())
        .map(|f| Arc::clone(&f.id.path))
        .collect();
    paths.sort();
    paths.dedup();
    let mut at: FxHashMap<FragmentId, usize> = fragments
        .iter()
        .enumerate()
        .map(|(i, f)| (f.id.clone(), i))
        .collect();
    for slice in paths.chunks(SLICE) {
        // Read in path order, as a test that strikes the n-th read counts them.
        let read: Vec<_> = slice
            .iter()
            .filter_map(|path| {
                let declarations = declarations_of(path)?;
                let text = source.read_to_string(Path::new(path.as_ref()))?;
                Some((path, declarations, text))
            })
            .collect();
        let parsed = on_workers(
            &RunBudget::default(),
            &read,
            |(path, declarations, text)| declarations(path, text),
        );
        for ((path, _, text), declared) in read.iter().zip(parsed) {
            let lines: Vec<&str> = text.split('\n').collect();
            for (name, (start, end), kind) in declared {
                let id = FragmentId::new(Arc::clone(path), start, end);
                if let Some(&i) = at.get(&id) {
                    let same = &mut fragments[i];
                    if same.symbol_name.is_none() && name.is_some() {
                        if !same.kind.is_definition_kind() {
                            same.kind = kind;
                        }
                        same.symbol_name = name;
                    }
                    continue;
                }
                let Some(content) = lines
                    .get(start as usize - 1..end as usize)
                    .map(|l| l.join("\n"))
                else {
                    continue;
                };
                at.insert(id.clone(), fragments.len());
                fragments.push(Fragment {
                    id,
                    kind,
                    identifiers: diffctx_base::types::extract_identifiers(
                        &content,
                        diffctx_config::config::tokenization::TOKENIZATION
                            .fragment_min_identifier_length,
                    ),
                    content: Arc::from(content),
                    token_count: 0,
                    symbol_name: name,
                });
            }
        }
    }
}

/// The names a file defines that a pattern over its lines does not see: shell
/// functions, SQL routines and views, a Python module's assignments, a JavaScript
/// module's definitions and the globals it sets. Impact looks for files spelling them.
pub fn declared_names(path: &str, text: &str) -> Vec<String> {
    let reachable = |declared: &[Declaration]| {
        declared
            .iter()
            .filter(|d| {
                d.scope.is_none()
                    && d.class
                        .as_deref()
                        .is_none_or(|c| c == javascript::GLOBAL_OWNER)
            })
            .map(|d| d.name.clone())
            .collect()
    };
    match reader_of(path) {
        Some(Reader::Python) => {
            python::facts(text).map_or_else(Vec::new, |f| reachable(&f.declarations))
        }
        Some(Reader::Js) => {
            javascript::js_facts(path, text).map_or_else(Vec::new, |f| reachable(&f.declarations))
        }
        None if sql::is_sql(path) => sql::declarations(text)
            .into_iter()
            .filter_map(|(n, _, _)| n)
            .collect(),
        None => shell::function_names(path, text),
    }
}

/// Whether a `--symbol` qualifier names the owner a model states for a
/// definition: a SQL schema (`lib.refresh_book`). `None` when the model
/// states none.
pub fn stated_owner(path: &str, line: u32, owner: &str, source: &Source) -> Option<bool> {
    if !sql::is_sql(path) {
        return None;
    }
    let text = source.read_to_string(Path::new(path))?;
    Some(sql::schema_at(&text, line).as_deref() == Some(&owner.to_lowercase()))
}
