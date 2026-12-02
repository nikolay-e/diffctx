//! Whose a commit is. A call's hook claims the commits its reflog shows by
//! id, and by what they change: a commit the session made, once a rebase, an
//! amend or a wrapper wrote it again under another id, is still the
//! session's, and a push of it is not "a commit this session did not make"
//! (gh#1019).

use std::path::Path;

use rustc_hash::FxHashSet;

use super::{Fnv, SEEN_TTL, Silence, file_safe, git_checked, mark_seen_with, seen_headline};

/// A commit a session's hook took as its line's is no other session's: the
/// marker names the session, so a background line of another one that could
/// have written it does not claim it again (Forgejo #97).
fn claim(oid: &str, session: Option<&str>) {
    let session = file_safe(session);
    if !session.is_empty() {
        mark_seen_with(&format!("claim-{oid}"), &session);
    }
}

pub(super) fn claimed_by_another(oid: &str, session: Option<&str>) -> bool {
    let session = file_safe(session);
    !session.is_empty()
        && seen_headline(&format!("claim-{oid}"), SEEN_TTL)
            .is_some_and(|by| !by.is_empty() && by != session)
}

/// `oids` claimed by id, and their patches claimed, for the session.
pub(super) fn claim_made(root: &Path, oids: &[String], session: Option<&str>) {
    for oid in oids {
        claim(oid, session);
    }
    let session = file_safe(session);
    if session.is_empty() {
        return;
    }
    // A read git refuses leaves the claim by id alone: a rewrite of the
    // commit is then reported as foreign, which says more, not less.
    if let Ok(keys) = patch_keys(root, oids) {
        for (_, key) in keys {
            mark_seen_with(&patch_marker(key), &session);
        }
    }
}

/// Which of `oids` the session made: claimed by id, or by the patch they
/// change.
pub(super) fn made_by(
    root: &Path,
    oids: &[String],
    session: &str,
) -> Result<FxHashSet<String>, Silence> {
    let owns = |marker: String| seen_headline(&marker, SEEN_TTL).is_some_and(|by| by == session);
    let (by_id, rest): (Vec<&String>, Vec<&String>) =
        oids.iter().partition(|oid| owns(format!("claim-{oid}")));
    let mut made: FxHashSet<String> = by_id.into_iter().cloned().collect();
    let rest: Vec<String> = rest.into_iter().cloned().collect();
    for (oid, key) in patch_keys(root, &rest)? {
        if owns(patch_marker(key)) {
            made.insert(oid);
        }
    }
    Ok(made)
}

fn patch_marker(key: u64) -> String {
    format!("claim-patch-{key:016x}")
}

/// A key per commit of `oids` that changes something: the lines it adds and
/// removes and the files it names, without whitespace and without the
/// positions a rebase moves.
fn patch_keys(root: &Path, oids: &[String]) -> Result<Vec<(String, u64)>, Silence> {
    if oids.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec![
        "log",
        "--no-walk=unsorted",
        "--format=%x00%H",
        "-p",
        "-U0",
        "--no-ext-diff",
        "--no-color",
    ];
    args.extend(oids.iter().map(String::as_str));
    args.push("--");
    let Some(text) = git_checked(root, &args)? else {
        return Ok(Vec::new());
    };
    Ok(text
        .split('\0')
        .filter_map(|chunk| {
            let (oid, patch) = chunk.split_once('\n')?;
            let mut key = Fnv::new();
            let mut changes = false;
            for line in patch.lines() {
                let body = line.starts_with('+') || line.starts_with('-');
                let header = line.starts_with("+++") || line.starts_with("---");
                if line.starts_with("diff --git") || (body && !header) {
                    changes |= body;
                    let squeezed: String = line.split_whitespace().collect();
                    key.feed(squeezed.as_bytes());
                }
            }
            changes.then(|| (oid.trim().to_string(), key.0))
        })
        .collect())
}
