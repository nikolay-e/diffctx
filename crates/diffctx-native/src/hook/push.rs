//! What a push published: which refs a call pushed, which commits it sent, and
//! what the session already reviewed of them.

use std::path::{Path, PathBuf};

use diffctx_snapshot::snapshot as snap;
use rustc_hash::FxHashSet;

use super::ownership::{claim_made, made_by};
use super::{
    Before, Record, Silence, Trace, Tracked, Trigger, ancestor_of, commit_move, file_safe,
    git_checked, in_background, intent, is_rebase_step, is_seen, mark_seen, session_key, some_of,
    unanswered,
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
    foreign: &FxHashSet<String>,
    trace: &mut Trace,
) -> Result<Vec<String>, Silence> {
    if file_safe(trace.session.as_deref()).is_empty() {
        return Ok(Vec::new());
    }
    let made: Vec<String> = entries
        .iter()
        .filter(|e| commit_move(&e.action).is_some() || is_rebase_step(&e.action))
        .map(|e| e.new.to_string())
        .filter(|oid| !foreign.contains(oid))
        .collect();
    claim_made(root, &made, trace);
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
    let own = made_by(root, &candidates, trace)?;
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
    /// The commits git printed that the line made, abbreviated.
    made: Vec<String>,
}

struct Update {
    /// The ref's `old..new`, abbreviated as git prints them.
    range: Option<(String, String)>,
    /// The ref on the remote: a branch (`main`), or for a fetch's report the
    /// tracking ref it updated (`origin/main`).
    to: String,
}

impl Output {
    /// A line that ran in the background, read at a later event: its text is
    /// gone, so the refs its `git push` named were kept before it ran.
    pub(super) fn late(record: &Record) -> Self {
        Self {
            updates: None,
            named: record.pushed.clone(),
            made: Vec::new(),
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
            made: text
                .iter()
                .flat_map(|t| t.lines().filter_map(made_of))
                .collect(),
            updates: text
                .filter(|t| !t.trim().is_empty())
                .map(|t| t.lines().filter_map(update_of).collect()),
            named: payload["tool_input"]["command"]
                .as_str()
                .and_then(intent::pushed_refs),
        }
    }

    pub(super) fn made(&self, oid: &str) -> bool {
        self.made.iter().any(|short| oid.starts_with(short))
    }
}

/// `[main 1a2b3c4] subject` of git, `git-mux: 1a2b3c4d5e on main` of git-mux.
fn made_of(line: &str) -> Option<String> {
    let id = match line.strip_prefix("git-mux: ") {
        Some(rest) => rest.split_once(" on ")?.0,
        None => {
            line.split_once("] ")?
                .0
                .strip_prefix('[')?
                .rsplit_once(' ')?
                .1
        }
    };
    (id.len() >= 7 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_string())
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

/// The range a push of `new` over `old` (what its ref held; `None` for a created
/// ref) sent, as the engine opens it: the commits no ref of the remote held
/// before the call, less those whose patch the old tip held already (a rebase
/// onto upstream), read from the parent of the oldest of them (gh#936, gh#953).
/// A tip rewritten over the same parents, an amend or a fold, sent a changed
/// tip and no new commit: that is the tree delta between the tips, and its name
/// ends in the new tip's tree (gh#596). Nothing sent is the range `new..new`.
fn sent(
    repo: &snap::RepoRoot,
    before: &Before,
    remote: &str,
    old: Option<&str>,
    new: &str,
) -> Result<Option<(String, snap::RangeSpec)>, Silence> {
    let root = repo.work_tree.as_path();
    let tip = snap::Oid::parse(new).map_err(unanswered::git)?;
    let rev = |spec: String| git_checked(root, &["rev-parse", "--verify", "--quiet", &spec]);
    let parents = |rev: &str| git_checked(root, &["rev-parse", &format!("{rev}^@")]);
    if let Some(old) = old {
        if !ancestor_of(repo, old, new)? && parents(old)? == parents(new)? {
            let tree = rev(format!("{new}^{{tree}}"))?.ok_or("error:git")?;
            let from = snap::Oid::parse(old).map_err(unanswered::git)?;
            let spec = snap::RangeSpec::Rewritten {
                old: from,
                new: tip,
            };
            return Ok(Some((format!("{old}..{tree}"), spec)));
        }
    }
    let of_remote = || before.tracking.iter().filter(|t| t.remote == remote);
    if of_remote().next().is_none() {
        return Ok(None);
    }
    let held = of_remote()
        .map(|t| t.oid.as_str())
        .filter(|oid| Some(*oid) != old);
    let span = old.map_or_else(|| new.to_string(), |old| format!("{old}...{new}"));
    let mut args = vec!["rev-list", "--parents", span.as_str()];
    if old.is_some() {
        args.extend(["--cherry-pick", "--right-only"]);
    }
    args.push("--not");
    args.extend(held);
    args.push("--");
    // git_checked answers `None` for an empty listing: nothing was sent.
    let Some(listing) = git_checked(root, &args)? else {
        let spec = snap::RangeSpec::Pushed {
            old: tip.clone(),
            new: tip,
        };
        let range = old.map_or_else(|| format!("{new}..{new}"), |_| span.clone());
        return Ok(Some((range, spec)));
    };
    let commits: Vec<Vec<&str>> = listing.lines().map(|l| l.split(' ').collect()).collect();
    // What the sent commits grow from: of those, the ones no other holds below
    // them are the base, and a branch that merges another line has more than one.
    let ids: FxHashSet<&str> = commits.iter().map(|c| c[0]).collect();
    let mut below: Vec<&str> = commits.iter().flat_map(|c| &c[1..]).copied().collect();
    below.retain(|p| !ids.contains(p));
    below.sort_unstable();
    below.dedup();
    // A root commit has no parent to descend from: it starts from the empty tree.
    let (base, spec) = if below.is_empty() {
        let tree = snap::empty_tree_id(root).map_err(unanswered::git)?;
        let base = snap::Oid::parse(&tree).map_err(unanswered::git)?;
        (tree, snap::RangeSpec::Review { base, head: tip })
    } else {
        let mut args = vec!["merge-base", "--independent"];
        args.extend(&below);
        let nearest = git_checked(root, &args)?.ok_or("error:git")?;
        let base = nearest.lines().next().unwrap_or(below[0]).to_string();
        let from = snap::Oid::parse(&base).map_err(unanswered::git)?;
        (
            base,
            snap::RangeSpec::Pushed {
                old: from,
                new: tip,
            },
        )
    };
    Ok(Some((format!("{base}..{new}"), spec)))
}

/// What a push did to `moved`: the value it held (`None` for a created ref)
/// and the tip it was given. What git printed for the line is exact, whatever
/// a peer's push moved meanwhile; a ref with no range printed (a created
/// branch, a quiet push) is read from the first push its reflog records after
/// the call began.
fn pushed_over(
    repo: &snap::RepoRoot,
    before: &Before,
    output: &Output,
    moved: &Tracked,
) -> Result<Option<(Option<String>, String)>, Silence> {
    let printed = output
        .updates
        .iter()
        .flatten()
        .find(|u| u.to == moved.branch)
        .and_then(|u| u.range.as_ref());
    if let Some((old, new)) = printed {
        // A tip this clone does not hold names no range to review; a read git
        // could not answer is the hook's error.
        let held = |rev: &str| snap::rev_oid(&repo.work_tree, rev).map_err(unanswered::git);
        return Ok(held(old)?
            .zip(held(new)?)
            .map(|(old, new)| (Some(old), new)));
    }
    let began = before.tracking.iter().find(|t| t.name == moved.name);
    let entries = moves_since(repo, &moved.name, began)?;
    Ok(entries
        .iter()
        .find(|e| e.action.starts_with("update by push"))
        .map(|push| {
            let old = (!push.old.is_zero()).then(|| push.old.to_string());
            (old, push.new.to_string())
        }))
}

/// The moves of a remote-tracking ref since the call began.
pub(super) fn moves_since(
    repo: &snap::RepoRoot,
    name: &str,
    began: Option<&Tracked>,
) -> Result<Vec<snap::ReflogEntry>, Silence> {
    let (from, stood) = began.map_or((0, ""), |t| (t.log, &t.oid));
    snap::reflog_since(repo, &snap::RefName(name.to_string()), from, stood).map_err(unanswered::git)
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

/// The ranges this line pushed, for the refs that are its own: one whose
/// update its own printed report confirms (no stale tracking ref of a second
/// alias, no peer's push, no old report says otherwise), or, with nothing
/// printed (a quiet push, a line in the background), one that moved in the
/// call, that a `git push` of the line's own text names (or names none), and
/// that no other work tree has checked out: a line that pushes nothing, or
/// prints no push line, pushed nothing, whatever a peer moved (Forgejo #121,
/// gh#618). A push line is told from a fetch's by its target being a branch
/// some remote has (`main`), not a tracking ref (`origin/main`).
pub(super) fn pushed_ranges(
    repo: &snap::RepoRoot,
    before: &Before,
    now: &Before,
    output: &Output,
    others: &[PathBuf],
) -> Result<Vec<(String, String, snap::RangeSpec)>, Silence> {
    let started = |name: &str| before.tracking.iter().find(|t| t.name == name);
    let advanced = |t: &Tracked| started(&t.name).map(|s| &s.oid) != Some(&t.oid);
    // A line with no `git push` of its own counts only a ref that moved in
    // this call to the tip it printed: not an old report (fj#373), not a peer's push (#121).
    let confirms = |u: &Update, t: &Tracked| {
        u.to == t.branch
            && (output.named.is_some()
                || (advanced(t) && u.range.as_ref().is_none_or(|r| t.oid.starts_with(&r.1))))
    };
    let mut mine: Vec<(usize, &Tracked)> = Vec::new();
    for t in &now.tracking {
        // A report with no range (a rejection) counts only for a created ref.
        let at = match &output.updates {
            Some(updates) => updates
                .iter()
                .position(|u| confirms(u, t) && (u.range.is_some() || started(&t.name).is_none())),
            // The reflog of a remote-tracking ref is shared by every work
            // tree and names none: a branch another work tree has checked
            // out was pushed from there, not by this call.
            None => (output
                .named
                .as_ref()
                .is_some_and(|n| n.is_empty() || n.contains(&t.branch))
                && advanced(t)
                && !checked_out_in(others, &t.branch)?)
            .then_some(0),
        };
        mine.extend(at.map(|at| (at, t)));
    }
    mine.sort_by_key(|(at, _)| *at);
    let mut ranges = Vec::new();
    for (_, t) in mine {
        let Some((old, new)) = pushed_over(repo, before, output, t)? else {
            continue;
        };
        if let Some((range, spec)) = sent(repo, before, &t.remote, old.as_deref(), &new)? {
            ranges.push((t.branch.clone(), range, spec));
        }
    }
    Ok(ranges)
}

/// The marker that this session's own hook reviewed `oid` when it landed.
fn reviewed_key(oid: &str, session: Option<&str>) -> String {
    session_key(&format!("rev-{oid}"), session)
}

fn commits_of(root: &Path, range: &str) -> Result<Vec<String>, Silence> {
    Ok(git_checked(root, &["rev-list", "-n", "500", range, "--"])?
        .map_or_else(Vec::new, |list| list.lines().map(str::to_string).collect()))
}

/// A review of what a call committed is complete: each commit of its range is
/// marked, so a later push of them is not reviewed a second time (#640).
pub(super) fn note_reviewed(landed: Option<&(PathBuf, String)>, trace: &Trace) {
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

/// The commits of a push, newest first, and how many of the newest this
/// session's hook has not reviewed; `None`, a push reviewed in full, when that
/// cannot be told, none was reviewed, or an older one was not.
fn fresh_of(root: &Path, range: &str, session: Option<&str>) -> Option<(Vec<String>, usize)> {
    if file_safe(session).is_empty() {
        return None;
    }
    let Ok(commits) = commits_of(root, range) else {
        return None;
    };
    let seen = |oid: &String| is_seen(&reviewed_key(oid, session));
    let fresh = commits.iter().position(seen)?;
    (commits.len() < 500 && commits[fresh..].iter().all(seen)).then_some((commits, fresh))
}

/// A push whose every commit this session's earlier reviews covered: what it
/// publishes was shown when it landed.
pub(super) fn pushes_only_reviewed(root: &Path, range: &str, session: Option<&str>) -> bool {
    fresh_of(root, range, session).is_some_and(|(_, fresh)| fresh == 0)
}

/// What is left to review of a push whose older commits were reviewed when they
/// landed, and how many those are (fj#605).
pub(super) fn left_to_review(
    root: &Path,
    (range, spec): (&str, &snap::RangeSpec),
    session: Option<&str>,
) -> Option<(usize, String, snap::RangeSpec)> {
    let snap::RangeSpec::Pushed { old: held, new } = spec else {
        return None;
    };
    let (commits, fresh) = fresh_of(root, range, session)?;
    let rest = format!("{}..{new}", commits[fresh]);
    let (Ok(old), Ok(left)) = (snap::Oid::parse(&commits[fresh]), commits_of(root, &rest)) else {
        return None;
    };
    let new = new.clone();
    (fresh > 0 && held != &new && left.len() == fresh).then(|| {
        (
            commits.len() - fresh,
            rest,
            snap::RangeSpec::Pushed { old, new },
        )
    })
}

/// What a push did beside the range its review covers: every answer to it
/// says so, the one whose range reaches nothing included.
pub(super) fn beside_the_range(trigger: &Trigger) -> String {
    let Trigger::Landed {
        refs,
        unmade,
        reviewed,
        ..
    } = trigger
    else {
        return String::new();
    };
    let mut said = String::new();
    if let Some(rest) = refs.get(1..).filter(|rest| !rest.is_empty()) {
        said = format!(
            " {} other pushed ref(s) are not analysed: {}.",
            rest.len(),
            some_of(rest)
        );
    }
    if *reviewed > 0 {
        said.push_str(&format!(
            " {reviewed} older commit(s) of this push were reviewed when they landed and are not repeated."
        ));
    }
    if !unmade.is_empty() {
        said.push_str(&format!(
            " This push also publishes {} commit(s) this session did not make (none was seen committed by one of its calls): {}. Confirm they are meant to leave.",
            unmade.len(),
            some_of(unmade)
        ));
    }
    said
}
