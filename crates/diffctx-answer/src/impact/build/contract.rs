//! The public API a changed definition moves, and the contracts whose source is elsewhere.

use std::path::{Path, PathBuf};

use regex::Regex;
use rustc_hash::FxHashMap;
use std::sync::LazyLock;

use diffctx_base::changed_lines::HunkText;
use diffctx_base::types::{Fragment, FragmentKind, names_word};
use diffctx_facts::facts::DefKind;

use super::super::callers::is_code_file;
use super::super::changes::{
    is_public, is_public_by_convention, literal_default_flipped, rel, signature_changed,
    spelling_files, tool_contract_changed, without_decorators,
};
use super::super::dispatch::enclosing_class;
use super::super::output::{Caller, Contract};
use super::super::removed::noted_or_default;
use crate::decide::{self};

use super::context::{Findings, Impact, held_name};
use super::definition::Core;

/// Lists the definition as a moved `public_api` contract when its place in the surface changed.
pub(super) fn note_public_api(
    cx: &Impact<'_>,
    c: &Core<'_, '_>,
    callers: &[Caller],
    found: &mut Findings,
) {
    let state = cx.state;
    let query = cx.query;
    let tests = &cx.tests;
    let base_texts = &cx.base_texts;
    let is_tool = |f: &Fragment| cx.is_tool(f);
    let core = c.core;
    let py = c.py;
    let symbol = c.symbol;
    // An export's place in the surface moves when it is added, renamed or
    // moved, or its kind or signature changes: the facts layer says it for
    // its languages (Kotlin's cell also says which are public), the
    // declaration text for the rest. A literal flipped in a public value (a
    // defaults object, a keyword default) moves what every reader sees under
    // an unchanged head: a contract of its own kind, never a body edit's. A
    // definition added only by convention has no reader that can break. A Java
    // interface's member states no `public`, and its cell says it is.
    let language = py.and_then(|def| diffctx_base::languages::get_language_for_file(&def.file));
    // What was public at the base is judged by the side that had it; a Python module private
    // by its name alone is known to the text rules only.
    let was_public = py.is_some_and(|def| {
        def.public && (language != Some("python") || def.delta.is_some_and(|d| d.visibility))
    });
    let kind = match py.filter(|_| language == Some("kotlin")) {
        _ if was_public => Some("public_api"),
        Some(changed) => changed.api.then_some("public_api"),
        // A tool states no visibility: it is published to every agent that
        // lists it, whatever the language spells.
        None if is_tool(core) => {
            tool_contract_changed(state, base_texts, core).then_some("public_api")
        }
        None => {
            let text = without_decorators(&core.content);
            // Nothing of the base is known of it but the hunk: the line it was public on.
            let public_line = |h: &&HunkText| {
                let named = |l: &&String| symbol.is_some_and(|s| names_word(l, s, &[]));
                (h.removed.iter().filter(named)).any(|l| is_public(core.path(), symbol, l))
            };
            let public = (is_public(core.path(), symbol, text)
                || py.is_none() && cx.hunks_in(core).iter().any(public_line)
                || (!py.is_some_and(|def| def.local || def.how == decide::changed::How::Added)
                    && {
                        let owner = enclosing_class(core, cx.file_of(core))
                            .map(|class| without_decorators(&class.content));
                        let reexported = callers.iter().any(|c| c.relation == "reexports");
                        is_public_by_convention(
                            &rel(state, core.path()),
                            symbol,
                            text,
                            owner,
                            reexported,
                        )
                    }))
                && super::super::rust::module_is_public(&state.run.source(), core.path());
            let moved =
                || py.map_or_else(|| signature_changed(state, base_texts, core), |def| def.api);
            let holds_value = match py {
                Some(def) => matches!(
                    def.kind,
                    DefKind::Variable | DefKind::Constant | DefKind::Field | DefKind::Property
                ),
                None => matches!(core.kind, FragmentKind::Variable | FragmentKind::Property),
            };
            let cell_public = py.is_some_and(|def| def.api && language == Some("java"));
            if !public && !cell_public {
                None
            } else if cell_public || moved() {
                Some("public_api")
            } else if holds_value && literal_default_flipped(&cx.hunks_in(core)) {
                Some("default_changed")
            } else {
                None
            }
        }
    };
    // A test's declarations are no API: nothing but its runner calls
    // them (#517). A row without a name says nothing a reader could check.
    if let Some(kind) =
        kind.filter(|_| query.is_none() && !tests.among_tests(core) && symbol != Some(""))
    {
        found.public_api.push((
            callers.is_empty(),
            Contract {
                path: rel(state, core.path()),
                symbol: held_name(core, py),
                kind,
                overload: py.and_then(|def| def.overload.clone()),
            },
        ));
    }
}

/// A type a Java generator annotates as its output; Lombok's bare `@Generated` on a
/// member marks hand-written code a coverage tool skips.
static ANNOTATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^@(?:(?:javax|jakarta)\.annotation\.(?:processing\.)?)?Generated\(")
        .expect("a constant pattern is valid")
});

/// The generated code files the change edits or whose types its definitions use: what
/// holds the contract is the source they are generated from, which this tree need not
/// have, so no caller found here says nothing of its other readers (gh#494).
pub(super) fn generated_sources(
    cx: &Impact<'_>,
    changed_files: &[String],
    cores: &[&Fragment],
) -> Vec<Contract> {
    let state = cx.state;
    let generated = |path: &String| {
        is_code_file(path)
            && (state.run.source())
                .read_to_string(&state.root_dir.join(path))
                .is_some_and(|text| {
                    // By what the file says alone: a directory named `codegen` holds
                    // the generator as often as its output.
                    let nowhere = Path::new("");
                    diffctx_graph::fragmentation::is_generated_file(nowhere, nowhere, &text)
                        || ANNOTATED.is_match(&text)
                })
    };
    let (mut found, written): (Vec<&String>, Vec<&String>) =
        changed_files.iter().partition(|path| generated(path));
    let mut texts_in: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    for core in cores {
        let texts = texts_in.entry(rel(state, core.path())).or_default();
        texts.push(&core.content);
    }
    let mut used: Vec<String> = Vec::new();
    for file in state.run.bounded(written) {
        let Some(texts) = texts_in.get(file) else {
            continue;
        };
        for import in noted_or_default(state, cx.cells.imports_at(file)) {
            let module = module_path(import.module.as_str(), file);
            for (name, alias) in &import.names {
                let local = alias.as_ref().unwrap_or(name).as_str();
                if !texts.iter().any(|text| names_word(text, local, &[])) {
                    continue;
                }
                let member = module.join(name.as_str());
                let names = [name.as_str().to_string()];
                used.extend(
                    spelling_files(state, cx.cells, file, &names)
                        .into_iter()
                        .filter(|path| {
                            let stem = Path::new(path).with_extension("");
                            stem.ends_with(&member)
                                || (module != Path::new("") && stem.ends_with(&module))
                        })
                        .filter(generated),
                );
            }
        }
    }
    found.extend(&used);
    found.sort_unstable();
    found.dedup();
    found
        .into_iter()
        .map(|path| Contract {
            path: path.clone(),
            symbol: None,
            kind: "generated_source",
            overload: None,
        })
        .collect()
}

/// What an import's module reads as in a file's path: `com.shop.api` and `./api/` are
/// directories or a file under them, and an empty module is the importer's own directory.
fn module_path(module: &str, importer: &str) -> PathBuf {
    let trimmed = module.trim_start_matches(['.', '/']);
    if trimmed.is_empty() {
        Path::new(importer)
            .parent()
            .map_or_else(PathBuf::new, Path::to_path_buf)
    } else if trimmed.contains('/') {
        Path::new(trimmed).with_extension("")
    } else {
        PathBuf::from(trimmed.replace("::", "/").replace(['.', '\\'], "/"))
    }
}
