//! What a push published: which refs a call pushed, which commits it sent, and
//! what the session already reviewed of them.

use std::path::{Path, PathBuf};

use diffctx_snapshot::snapshot as snap;

use super::ownership::{claim_made, made_by};
use super::{
    Before, Silence, Trace, Tracked, ancestor_of, commit_move, file_safe, git_checked,
    in_background, intent, is_rebase_step, is_seen, mark_seen, session_key,
};

/// The commits of `range` that this call did not commit (its reflog entries
/// say which it did) and that no earlier call of this session's hook took as
/// its own: what a push over another session's held-back commit publishes
/// unannounced (gh#669). The commits this call made are claimed here, so the
/// next push does not read them as foreign. Nothing when the session is
/// unknown: a warning needs its evidence. A range git cannot list is a
/// refusal, not a push with nothing foreign in it.
pub(super) fn unmade_commits(
    root: &Path,
    range: &str,
    entries: &[snap::ReflogEntry],
    session: Option<&str>,
) -> Result<Vec<String>, Silence> {
    let session = file_safe(session);
    if session.is_empty() {
        return Ok(Vec::new());
    }
    let made: Vec<String> = entries
        .iter()
        .filter(|e| commit_move(&e.action).is_some() || is_rebase_step(&e.action))
        .map(|e| e.new.to_string())
        .collect();
    claim_made(root, &made, Some(session.as_str()));
    let Some(listing) = git_checked(
        root,
        &["log", "-n", "500", "--format=%H %h %s", range, "--"],
    )?
    else {
        return Ok(Vec::new());
    };
    let listed: Vec<(&str, &str)> = listing
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(oid, _)| !made.iter().any(|m| m == *oid))
        .collect();
    let candidates: Vec<String> = listed.iter().map(|(oid, _)| oid.to_string()).collect();
    let own = made_by(root, &candidates, &session)?;
    Ok(listed
        .into_iter()
        .filter(|(oid, _)| !own.contains(*oid))
        .map(|(_, rest)| {
            let (short, subject) = rest.split_once(' ').unwrap_or((rest, ""));
            let subject: String = subject.chars().take(60).collect();
            format!("{short} '{subject}'")
        })
        .collect())
}

/// What a line printed, as its `PostToolUse` carries it: git's report of
/// each ref a push touched, `old..new  from -> to` (no range for a new
/// branch or a rejection). `None` when the payload holds no output — a line
/// still running in the background, or one that printed nothing, which a
/// quiet push does — and the remote-tracking refs' reflogs say instead.
pub(super) struct Output {
    updates: Option<Vec<Update>>,
    /// The remote branches the line's pushes name, in its order; `None` when
    /// its text runs no `git push`, so what it printed is only a claim (fj#373).
    pub(super) named: Option<Vec<String>>,
}

struct Update {
    /// The ref's `old..new`, abbreviated as git prints them.
    range: Option<(String, String)>,
    /// The ref on the remote: a branch (`main`), or for a fetch's report the
    /// tracking ref it updated (`origin/main`).
    to: String,
}

impl Output {
    pub(super) fn none() -> Self {
        Self {
            updates: None,
            named: None,
        }
    }

    pub(super) fn of(payload: &serde_json::Value) -> Self {
        let response = &payload["tool_response"];
        let text = match response {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Object(_) if !in_background(payload) => {
                let parts: Vec<&str> = ["stdout", "stderr"]
                    .iter()
                    .filter_map(|k| response[*k].as_str())
                    .collect();
                (!parts.is_empty()).then(|| parts.join("\n"))
            }
            _ => None,
        };
        Self {
            updates: text
                .filter(|t| !t.trim().is_empty())
                .map(|t| t.lines().filter_map(update_of).collect()),
            named: payload["tool_input"]["command"]
                .as_str()
                .and_then(intent::pushed_refs),
        }
    }
}

/// `   ae8a63af7..d4ce1daad  main -> main`, the forced `+ a...b`, or the
/// `* [new branch]  topic -> topic` that has no range.
fn update_of(line: &str) -> Option<Update> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let arrow = words.iter().position(|w| *w == "->")?;
    let to = words.get(arrow + 1)?.to_string();
    let hex = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit());
    let range = words[..arrow]
        .iter()
        .find_map(|w| w.split_once("...").or_else(|| w.split_once("..")))
        .filter(|(old, new)| hex(old) && hex(new))
        .map(|(old, new)| (old.to_string(), new.to_string()));
    Some(Update { range, to })
}

/// The range a push moved a ref over, named and as the engine opens it.
/// When `old` is not an ancestor of `new` the ref was rewritten, and what
/// the push changed on the remote is the tree delta between the two tips,
/// which a range name would read as `merge-base..new` (gh#596): it is a
/// `Rewritten` value, and its name ends in the new tip's tree.
fn push_range(
    repo: &snap::RepoRoot,
    old: &str,
    new: &str,
) -> Result<(String, snap::RangeSpec), Silence> {
    let (Ok(from), Ok(to)) = (snap::Oid::parse(old), snap::Oid::parse(new)) else {
        return Err("error:git");
    };
    if ancestor_of(repo, old, new)? {
        return Ok((
            format!("{old}..{new}"),
            snap::RangeSpec::Pushed { old: from, new: to },
        ));
    }
    let tree = git_checked(
        &repo.work_tree,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{new}^{{tree}}"),
        ],
    )?
    .ok_or("error:git")?;
    Ok((
        format!("{old}..{tree}"),
        snap::RangeSpec::Rewritten { old: from, new: to },
    ))
}

/// Whether one of `trees` has `branch` checked out. A work tree the line
/// removed has nothing checked out; a detached `HEAD` is git's quiet "no".
fn checked_out_in(trees: &[PathBuf], branch: &str) -> Result<bool, Silence> {
    for tree in trees.iter().filter(|tree| tree.is_dir()) {
        let head = git_checked(tree, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
        if head.as_deref() == Some(branch) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The ranges this line pushed. What git printed for it is exact: no ref
/// that moved meanwhile, no stale tracking ref of a second alias, no peer's
/// push says otherwise. A push line is told from a fetch's by its target
/// being a branch some remote has (`main`), not a tracking ref (`origin/main`).
/// A branch the push created has no range printed: its tracking ref's
/// reflog says. Without output (a line in the background, or one that
/// printed nothing), the first push the remote-tracking refs record since
/// the line started; a line that printed no push line pushed nothing,
/// whatever a peer moved (Forgejo #121).
pub(super) fn pushed_ranges(
    repo: &snap::RepoRoot,
    before: &Before,
    now: &Before,
    output: &Output,
    others: &[PathBuf],
) -> Result<Vec<(String, String, snap::RangeSpec)>, Silence> {
    let root = repo.work_tree.as_path();
    let started = |name: &str| before.tracking.iter().find(|t| t.name == name);
    let advanced = |t: &Tracked| started(&t.name).map(|s| &s.oid) != Some(&t.oid);
    let Some(updates) = output.updates.as_ref() else {
        let mut ranges = Vec::new();
        for moved in now.tracking.iter().filter(|t| advanced(t)) {
            // The reflog of a remote-tracking ref is shared by every work
            // tree and names none: a branch another work tree has checked
            // out was pushed from there, not by this call.
            if checked_out_in(others, &moved.branch)? {
                continue;
            }
            if let Some((range, spec)) = first_push_since(repo, before, now, moved)? {
                ranges.push((moved.branch.clone(), range, spec));
            }
        }
        return Ok(ranges);
    };
    // A line with no `git push` of its own counts only a ref that moved in
    // this call to the tip it printed: not an old report (fj#373), not a peer's push (#121).
    let confirms = |u: &Update, t: &Tracked| {
        u.to == t.branch
            && (output.named.is_some()
                || (advanced(t) && u.range.as_ref().is_none_or(|r| t.oid.starts_with(&r.1))))
    };
    let mut ranges = Vec::new();
    for (to, (old, new)) in updates.iter().filter_map(|u| {
        u.range
            .as_ref()
            .filter(|_| now.tracking.iter().any(|t| confirms(u, t)))
            .map(|r| (&u.to, r))
    }) {
        // A tip this clone does not hold names no range to review; a read git
        // could not answer is the hook's error.
        let held = |rev: &str| snap::rev_oid(root, rev).map_err(|_| "error:git");
        if let (Some(old), Some(new)) = (held(old)?, held(new)?) {
            let (range, spec) = push_range(repo, &old, &new)?;
            ranges.push((to.clone(), range, spec));
        }
    }
    // Created by this line: not a ref the line started with.
    for created in now
        .tracking
        .iter()
        .filter(|t| started(&t.name).is_none() && updates.iter().any(|u| confirms(u, t)))
    {
        if let Some((range, spec)) = first_push_since(repo, before, now, created)? {
            ranges.push((created.branch.clone(), range, spec));
        }
    }
    Ok(ranges)
}

/// The first push `moved`'s reflog records after the value the line started
/// from, as the range it moved the ref over. A branch the push created is
/// measured from what the remote's other refs already hold (fj#127): the
/// commits the new tip has that none of them has.
fn first_push_since(
    repo: &snap::RepoRoot,
    before: &Before,
    now: &Before,
    moved: &Tracked,
) -> Result<Option<(String, snap::RangeSpec)>, Silence> {
    let from = before
        .tracking
        .iter()
        .find(|t| t.name == moved.name)
        .map_or(0, |t| t.log);
    let (entries, _) = snap::reflog_since(
        repo,
        &snap::RefName(moved.name.clone()),
        &snap::Cursor(from),
    )
    .map_err(|_| "error:git")?;
    let Some(push) = entries
        .iter()
        .find(|e| e.action.starts_with("update by push"))
    else {
        return Ok(None);
    };
    let pushed = push.new.to_string();
    if !push.old.is_zero() {
        return push_range(repo, &push.old.to_string(), &pushed).map(Some);
    }
    let root = repo.work_tree.as_path();
    let others: Vec<&str> = now
        .tracking
        .iter()
        .filter(|t| t.remote == moved.remote && t.name != moved.name)
        .map(|t| t.oid.as_str())
        .take(500)
        .collect();
    if others.is_empty() {
        return Ok(None);
    }
    let mut args = vec!["rev-list", "--boundary", pushed.as_str(), "--not"];
    args.extend(others);
    let Some(listing) = git_checked(root, &args)? else {
        return Ok(None);
    };
    // The remote's commits the new commits grow from, and the base among them
    // is the one nearest the tip: a branch that merges another line has more
    // than one, and the oldest of what it sends can sit far below its own.
    let mut nearest: Option<(usize, &str)> = None;
    for held in listing.lines().filter_map(|l| l.strip_prefix('-')) {
        let between = git_checked(root, &["rev-list", "--count", &format!("{held}..{pushed}")])?
            .ok_or("error:git")?
            .parse::<usize>()
            .map_err(|_| "error:git")?;
        if nearest.is_none_or(|(least, _)| between < least) {
            nearest = Some((between, held));
        }
    }
    let Ok(new) = snap::Oid::parse(&pushed) else {
        return Err("error:git");
    };
    // A branch with no commit of the remote below it starts from the empty
    // tree, which is no commit to descend from.
    let (base, spec) = if let Some((_, held)) = nearest {
        let old = snap::Oid::parse(held).map_err(|_| "error:git")?;
        (held.to_string(), snap::RangeSpec::Pushed { old, new })
    } else {
        let tree = snap::empty_tree_id(root).map_err(|_| "error:git")?;
        let base = snap::Oid::parse(&tree).map_err(|_| "error:git")?;
        (tree, snap::RangeSpec::Review { base, head: new })
    };
    Ok(Some((format!("{base}..{pushed}"), spec)))
}

/// The marker that this session's own hook reviewed `oid` when it landed.
fn reviewed_key(oid: &str, session: Option<&str>) -> String {
    session_key(&format!("rev-{oid}"), session)
}

/// The commits of `range`, newest first, up to the cap a review lists.
fn commits_of(root: &Path, range: &str) -> Result<Vec<String>, Silence> {
    Ok(git_checked(root, &["rev-list", "-n", "500", range, "--"])?
        .map_or_else(Vec::new, |list| list.lines().map(str::to_string).collect()))
}

/// A review of what a call committed is complete: each commit of its range is
/// marked, so a later push of them is not reviewed a second time (#640).
pub(super) fn note_reviewed(landed: &Option<(PathBuf, String)>, trace: &Trace) {
    let (Some((root, range)), false) = (landed, file_safe(trace.session.as_deref()).is_empty())
    else {
        return;
    };
    // Commits git cannot list stay unmarked: a later push of them is reviewed
    // again, which costs a repeat and hides nothing.
    let Ok(commits) = commits_of(root, range) else {
        return;
    };
    for oid in commits {
        mark_seen(&reviewed_key(&oid, trace.session.as_deref()));
    }
}

/// A push whose every commit this session's earlier reviews covered: what it
/// publishes was shown when it landed.
pub(super) fn pushes_only_reviewed(root: &Path, range: &str, session: Option<&str>) -> bool {
    if file_safe(session).is_empty() {
        return false;
    }
    // A push git cannot list is reviewed in full.
    let Ok(commits) = commits_of(root, range) else {
        return false;
    };
    !commits.is_empty()
        && commits.len() < 500
        && commits
            .iter()
            .all(|oid| is_seen(&reviewed_key(oid, session)))
}
