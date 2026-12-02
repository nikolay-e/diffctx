//! Commits another session published are not what this call made: those a
//! remote-tracking ref held when the call began, or took from the remote
//! during it by a fetch or a pull. A push is the one move that publishes the
//! call's own (gh#895, fj#381).

use std::path::Path;

use super::{Silence, Tracked, commit_move, git_checked, refs_of, snap, unanswered};

/// The tips of everything upstream held that this call did not publish.
#[derive(Default)]
pub(super) struct Upstream(Vec<String>);

impl Upstream {
    /// `started` is where the repository's remote-tracking refs stood before
    /// the call. Read only when `entries` hold a commit to judge.
    pub(super) fn of(
        repo: &snap::RepoRoot,
        started: &[Tracked],
        entries: &[snap::ReflogEntry],
    ) -> Result<Self, Silence> {
        if !entries.iter().any(|e| commit_move(&e.action).is_some()) {
            return Ok(Self::default());
        }
        let mut tips: Vec<String> = started.iter().map(|t| t.oid.clone()).collect();
        for now in refs_of(repo)?.tracking {
            let from = started
                .iter()
                .find(|t| t.name == now.name)
                .map_or(0, |t| t.log);
            if now.log == from {
                continue;
            }
            let name = snap::RefName(now.name);
            let (moves, _) =
                snap::reflog_since(repo, &name, &snap::Cursor(from)).map_err(unanswered::git)?;
            let taken = moves
                .iter()
                .filter(|m| !m.action.starts_with("update by push") && !m.new.is_zero());
            tips.extend(taken.map(|m| m.new.to_string()));
        }
        tips.sort();
        tips.dedup();
        Ok(Self(tips))
    }

    pub(super) fn holds(&self, root: &Path, oid: &str) -> Result<bool, Silence> {
        if self.0.is_empty() {
            return Ok(false);
        }
        let mut args = vec!["rev-list", "-n", "1", oid, "--not"];
        args.extend(self.0.iter().map(String::as_str));
        args.push("--");
        Ok(git_checked(root, &args)?.is_none())
    }

    /// Where the review of `new`, made on `head`, starts: at `new`'s parent
    /// when upstream holds it, since what lies between was pulled in.
    pub(super) fn base(&self, root: &Path, new: &str, head: &str) -> Result<String, Silence> {
        let parent = git_checked(
            root,
            &["rev-parse", "--verify", "--quiet", &format!("{new}~1")],
        )?;
        match parent {
            Some(parent) if self.holds(root, &parent)? => Ok(parent),
            _ => Ok(head.to_string()),
        }
    }
}
