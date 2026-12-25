use std::path::{Path, PathBuf};

use rayon::prelude::*;

use diffctx_base::changed_lines::HunkText;
use diffctx_graph::fragmentation::changed_text;
use diffctx_snapshot::resource::RunContext;

/// The diff as it reads once every untracked file is staged: git prints
/// nothing for one, and the change adds it whole.
pub(super) fn with_untracked(
    diff_text: &str,
    untracked: &[PathBuf],
    root_dir: &Path,
    run: &RunContext,
) -> String {
    let source = run.source();
    let mut diff = diff_text.to_string();
    for file in untracked {
        let text = changed_text(file, root_dir, &source).unwrap_or_default();
        let path = diffctx_base::paths::display_rel_or_abs(root_dir, file)
            .replace('\\', r"\\")
            .replace('\t', r"\t")
            .replace('\n', r"\n");
        diff.push_str(&format!("\ndiff \n+++ \"b/{path}\"\n@@ -0,0 +1 @@\n"));
        text.lines().for_each(|l| diff.extend(["+", l, "\n"]));
    }
    diff
}

/// Which runs only a formatter could have written, each changed file read
/// as the fragmenter reads it: in chunks, the reads in order and the parses
/// in parallel. Past the deadline a file is judged by its lines alone.
pub(super) fn settle_layout(root_dir: &Path, hunk_texts: &mut [HunkText], run: &RunContext) {
    let source = run.source();
    let mut files: Vec<&mut [HunkText]> =
        hunk_texts.chunk_by_mut(|a, b| a.path == b.path).collect();
    for chunk in files.chunks_mut(rayon::current_num_threads().max(1)) {
        let texts: Vec<Option<String>> = chunk
            .iter()
            .map(|runs| {
                run.check()
                    .then(|| changed_text(&root_dir.join(&runs[0].path), root_dir, &source))
                    .flatten()
            })
            .collect();
        chunk
            .par_iter_mut()
            .zip(texts.par_iter())
            .for_each(|(runs, text)| {
                diffctx_facts::change_class::settle_layout(runs, text.as_deref(), &|| run.check());
            });
    }
}
