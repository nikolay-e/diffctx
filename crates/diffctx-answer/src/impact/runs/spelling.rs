//! The runs a test may not have: those of a project it declares no dependency on.

use super::super::ScoredState;
use super::super::changes::rel;
use super::Run;

/// The runs whose tests may reference the file they run: a test of one project
/// never runs a definition of another that it declares no dependency on, however
/// a channel found it (a string both spell, a route, a script's name). A run that
/// named tests and keeps none is gone; one that named none stays, as it was.
/// A test that spells the script's path runs it from any project: `script_runs`
/// keeps those and asks only for a bare name.
pub(in crate::impact) fn within_projects(state: &ScoredState, runs: Vec<Run>) -> Vec<Run> {
    let source = state.run.source();
    runs.into_iter()
        .filter_map(|mut run| {
            if run.tests.is_empty() {
                return Some(run);
            }
            let file = rel(state, &run.file);
            run.tests
                .retain(|(test, _)| source.may_reference(test, &file));
            (!run.tests.is_empty()).then_some(run)
        })
        .collect()
}
