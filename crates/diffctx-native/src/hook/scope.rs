//! Which repositories a call is about: the one it started in and every one
//! its recording statements name (`cd X && git commit`, `git -C X push`,
//! `GIT_DIR=X git commit`). A repository is a place the line spells out, not
//! the directory the session happened to start in (gh#1049); a statement that
//! records nothing (a status, a diff, a log) names none (gh#894).

use std::path::Path;

use super::{Before, Silence, intent, payload_cwd, repos_before, resolve_dir, searched, snap};

/// A repository one of the line's recording statements points git at.
enum Named {
    Repo(snap::RepoRoot),
    /// A place only the shell could name (`cd "$d"`), or one git would not
    /// answer for.
    Unread,
}

fn named(cwd: &Path, command: &str) -> Vec<Named> {
    let mut found = Vec::new();
    for place in intent::places(command) {
        found.push(match place {
            intent::Place::Unknown => Named::Unread,
            intent::Place::Dir(dir) => {
                let dir = resolve_dir(cwd, Some(&dir));
                // A directory that is gone (a work tree the line removes)
                // holds nothing to have missed.
                if !dir.is_dir() {
                    continue;
                }
                match snap::open(&dir) {
                    Ok(repo) => Named::Repo(repo),
                    Err(snap::SnapshotError::NotARepo(_)) => continue,
                    Err(_) => Named::Unread,
                }
            }
        });
    }
    found
}

/// Where each repository the line names, and its linked work trees, stand
/// before the call, beyond those `have` already holds.
pub(super) fn named_before(cwd: &Path, command: &str, have: &[Before]) -> Vec<Before> {
    let mut found: Vec<Before> = Vec::new();
    for place in named(cwd, command) {
        let Named::Repo(repo) = place else { continue };
        let known = have
            .iter()
            .chain(&found)
            .any(|b| b.common.as_ref() == Some(&repo.common_dir));
        if known {
            continue;
        }
        let stood: Result<Vec<Before>, Silence> = repos_before(&repo);
        if let Ok(stood) = stood {
            found.extend(stood);
        }
    }
    found
}

/// Said when the line points git at a place the hook could not read, so that
/// silence does not read as a clean review.
pub(super) fn unread_note(payload: &serde_json::Value) -> Option<String> {
    let command = payload["tool_input"]["command"].as_str()?;
    if searched(payload).is_some() {
        return None;
    }
    let cwd = payload_cwd(payload)?;
    named(&cwd, command)
        .iter()
        .any(|n| matches!(n, Named::Unread))
        .then(|| {
            "diffctx did not analyse this command in a repository only the shell could name (a loop variable, a substitution): git's record was read for the repositories the line spells out and the one the call started in. Run `diffctx <repo> --diff --mode impact` in that repository before going on."
                .to_string()
        })
}
