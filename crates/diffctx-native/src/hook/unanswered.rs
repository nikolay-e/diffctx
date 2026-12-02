//! What an answer that did not review says about why: the failure in its own
//! words, the git call and its exit status or the path (gh#949, fj#233).

use std::sync::Mutex;

use diffctx_snapshot::snapshot as snap;

/// The engine runs on a worker thread and its reason travels as a static
/// string, so the words wait here for the answer that names the reason.
static FAILED: Mutex<Option<String>> = Mutex::new(None);

/// Keeps what failed: git's own line with the call it came from, the path an
/// error names, and git's exit status.
pub(super) fn keep(error: &anyhow::Error) {
    let status = error
        .downcast_ref::<snap::SnapshotError>()
        .and_then(snap::SnapshotError::git_status)
        .map_or_else(String::new, |code| format!(" (git exit {code})"));
    if let Ok(mut failed) = FAILED.lock() {
        *failed = Some(format!("{error:#}{status}"));
    }
}

/// `: what failed` once, for the failure kept last; nothing when none was.
pub(super) fn said() -> String {
    FAILED
        .lock()
        .ok()
        .and_then(|mut failed| failed.take())
        .map_or_else(String::new, |cause| format!(": {cause}"))
}
