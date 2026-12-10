use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rustc_hash::FxHashSet;
use tracing::info;

use diffctx_base::types::{Fragment, FragmentId};
use diffctx_config::config::limits::LIMITS;
use diffctx_graph::edges;
use diffctx_graph::fragmentation::process_files_for_fragments;
use diffctx_graph::graph::{self, Graph};
use diffctx_snapshot::candidate_files::collect_candidate_files;

pub(crate) struct ProjectGraph {
    pub fragments: Vec<Fragment>,
    pub graph: Graph,
    pub root_dir: PathBuf,
}

pub(crate) fn build_project_graph(root_dir: &Path) -> Result<ProjectGraph> {
    let resolved_root = dunce::canonicalize(root_dir)
        .with_context(|| format!("failed to canonicalize root_dir '{}'", root_dir.display()))?;

    // The checkout as it is: one snapshot, read through its reader alone.
    let run = diffctx_snapshot::resource::RunContext::unbounded();
    let analysis = diffctx_snapshot::source::Analysis::at_working_tree(&resolved_root, &run)?;
    run.set_source(analysis.head());

    let included_set: FxHashSet<PathBuf> = FxHashSet::default();
    let candidate_files = collect_candidate_files(&resolved_root, &included_set, &[], &run);

    info!(
        "project_graph: found {} candidate files",
        candidate_files.len()
    );

    let mut seen_frag_ids: FxHashSet<FragmentId> = FxHashSet::default();
    let mut all_fragments = process_files_for_fragments(
        &candidate_files,
        &resolved_root,
        &mut seen_frag_ids,
        false,
        &run,
    );

    crate::pipeline::assign_token_counts(&mut all_fragments);

    info!(
        "project_graph: {} fragments from {} files",
        all_fragments.len(),
        candidate_files.len()
    );

    let skip_expensive = all_fragments.len() > LIMITS.skip_expensive_threshold;

    let capped = edges::collect_capped_edges(
        &all_fragments,
        Some(resolved_root.as_path()),
        skip_expensive,
        &run,
    );

    let graph = graph::build_graph_capped(capped);

    Ok(ProjectGraph {
        fragments: all_fragments,
        graph,
        root_dir: resolved_root,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use diffctx_snapshot::snapshot::testing::{commit_all, init_git_repo, write_file};
    use tempfile::TempDir;

    #[test]
    fn build_project_graph_empty_dir_yields_no_fragments() {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        init_git_repo(root);
        write_file(root, ".gitkeep", "");
        commit_all(root, "initial");

        let pg = build_project_graph(root).expect("build_project_graph");
        assert_eq!(pg.fragments.len(), 0);
        assert_eq!(pg.graph.node_count(), 0);
        assert_eq!(pg.graph.edge_count(), 0);
    }
}
