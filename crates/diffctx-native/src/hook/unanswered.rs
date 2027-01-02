//! What an answer that did not review says about why (gh#949, fj#233), and
//! whether a range with no code can skip the engine (fj#342).

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use diffctx_snapshot::snapshot as snap;

use super::{Answered, Event, Silence, Trace, some_of, withheld_clause};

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

pub(super) fn not_reviewed(
    event: Event,
    range: &str,
    why: Silence,
    paths: Option<&snap::NamedChanges>,
    trace: &mut Trace,
) -> Answered {
    trace.noted = Some(why);
    trace.review = true;
    let how = match why {
        "timeout" => "the review ran past the hook's deadline",
        "retry-exhausted" => "earlier attempts at this change stopped at a limit",
        "too-wide" => "it changes more files than a hook reviews in its time",
        "error:deadline" => "the engine's deadline passed before it had an answer to give",
        "error:git" => "git refused a read the review needs (exit 3 on the command line)",
        "error:range" => "the range could not be resolved (exit 2 on the command line)",
        _ => "the review failed",
    };
    let how = format!("{how}{}", said());
    let unread = match paths {
        None => " Its changed files could not be listed.".to_string(),
        Some(paths) if paths.named.is_empty() => withheld_clause(paths),
        Some(paths) => format!(
            " It changes {} file(s), none of them reviewed: {}.{}",
            paths.named.len(),
            some_of(&paths.named),
            withheld_clause(paths)
        ),
    };
    // "the pending change" is words, not a range.
    let asked = if range.contains(' ') { "HEAD" } else { range };
    Answered::note(
        event,
        &format!(
            "diffctx did not review {range}: {how}.{unread} Run `diffctx <repo> --diff {asked} --mode impact` in that repository before going on."
        ),
    )
}
