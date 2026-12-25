//! What an answer that did not review says about why (gh#949, fj#233), and
//! whether a range with no code can skip the engine (fj#342).

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use diffctx_snapshot::snapshot as snap;

use super::Silence;

const MAX_NAMES: usize = 12;

/// The engine's thread hands up a static reason; the words wait here.
static FAILED: Mutex<Option<String>> = Mutex::new(None);

/// Keeps the failure: git's line with its subcommand, the path, the exit status.
pub(super) fn keep(error: &anyhow::Error) {
    let status = error
        .downcast_ref::<snap::SnapshotError>()
        .and_then(snap::SnapshotError::git_status)
        .map_or_else(String::new, |code| format!(" (git exit {code})"));
    *FAILED.lock().unwrap_or_else(PoisonError::into_inner) = Some(format!("{error:#}{status}"));
}

/// A read of the hook's own that failed, kept for the answer: `error:deadline`
/// when it ran out of time, `error:git` otherwise.
pub(super) fn git(error: impl Into<anyhow::Error>) -> Silence {
    match super::failure_reason(&error.into()) {
        stopped @ "error:deadline" => stopped,
        _ => "error:git",
    }
}

/// `: what failed` once, for the failure kept last; nothing when none was.
pub(super) fn said() -> String {
    FAILED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .map_or_else(String::new, |cause| format!(": {cause}"))
}

/// Whether a file outside the change spells a changed file's name, so that a
/// path reference the engine lists may exist. `true` when git cannot say, and
/// past `MAX_NAMES` files (each is a `git grep`).
pub(super) fn named_elsewhere(root: &Path, changed: &[String]) -> bool {
    changed.len() > MAX_NAMES
        || changed.iter().any(|path| {
            let name = path.rsplit('/').next().unwrap_or(path);
            !snap::files_with_word_any_case(root, name, &[])
                .is_ok_and(|files| files.iter().all(|f| changed.contains(f)))
        })
}
