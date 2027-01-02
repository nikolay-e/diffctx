use std::io::Read as _;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use diffctx_base::changed_lines::HunkText;
use diffctx_graph::fragmentation::changed_text;
use diffctx_snapshot::resource::{RunContext, looks_binary};
use diffctx_snapshot::source::Source;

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

/// Line count for an untracked file, or `None` when it is binary — the same
/// NUL test the fragment reader applies, so a Latin-1 source file counts
/// (and is later decoded lossily, with disclosure) exactly as it does once
/// committed, while a real binary stays excluded.
///
/// Untracked files are scanned before any size filter applies
/// (`max_changed_file_size` is enforced later, in fragmentation); the reader
/// refuses a blob past its read cap, so a dirty tree holding one multi-GB log
/// is not allocated here. A file it refuses or cannot read is a change of no
/// known line, unless its first bytes say it is binary.
///
/// The count matches `str::lines` (both split on `\n` and neither counts a
/// trailing newline as a line).
pub(super) fn count_text_lines(source: &Source, path: &Path) -> Option<u32> {
    const CHUNK: usize = 64 * 1024;

    let Some(bytes) = source.read_bytes(path) else {
        // A pipe is no file, and opening one waits for its writer.
        let file = path.is_file().then(|| std::fs::File::open(path))?;
        let mut head = Vec::new();
        let unread = file.and_then(|f| f.take(CHUNK as u64).read_to_end(&mut head));
        let binary = unread.is_ok() && looks_binary(&head);
        return (!binary).then_some(0);
    };
    if looks_binary(&bytes[..bytes.len().min(CHUNK)]) {
        return None;
    }
    let newlines = bytes.iter().filter(|b| **b == b'\n').count() as u32;
    Some(match bytes.last() {
        None => 0,
        Some(b'\n') => newlines,
        Some(_) => newlines.saturating_add(1),
    })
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
