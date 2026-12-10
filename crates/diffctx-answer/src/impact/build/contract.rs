//! The public API a changed definition moves.

use diffctx_base::types::{Fragment, FragmentKind};
use diffctx_facts::facts::DefKind;

use super::super::changes::{
    is_public, is_public_by_convention, literal_default_flipped, rel, signature_changed,
    tool_contract_changed, without_decorators,
};
use super::super::dispatch::enclosing_class;
use super::super::output::{Caller, Contract};
use crate::decide::{self};

use super::context::{Findings, Impact};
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
    let kind = match py
        .filter(|c| diffctx_base::languages::get_language_for_file(&c.file) == Some("kotlin"))
    {
        Some(changed) => changed.api.then_some("public_api"),
        // A tool states no visibility: it is published to every agent that
        // lists it, whatever the language spells.
        None if is_tool(core) => {
            tool_contract_changed(state, base_texts, core).then_some("public_api")
        }
        None => {
            let text = without_decorators(&core.content);
            let public = (is_public(core.path(), symbol, text)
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
            let cell_public = py.is_some_and(|def| {
                def.api && diffctx_base::languages::get_language_for_file(&def.file) == Some("java")
            });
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
        kind.filter(|_| query.is_none() && !tests.is_test(core) && symbol != Some(""))
    {
        found.public_api.push((
            callers.is_empty(),
            Contract {
                path: rel(state, core.path()),
                symbol: core.symbol_name.clone(),
                kind,
            },
        ));
    }
}
