//! Which repositories a call is about: the one it started in and every one
//! its recording statements name (`cd X && git commit`, `git -C X push`,
//! `GIT_DIR=X git commit`). A repository is a place the line spells out, not
//! the directory the session happened to start in (gh#1049); a statement that
//! records nothing (a status, a diff, a log) names none (gh#894).

use std::path::{Path, PathBuf};

use super::intent::Records;
use super::{
    Before, Fnv, Record, Silence, Trace, before_key, bracket_before, canonical, git_dir_of,
    head_log, head_moves, intent, is_seen, log_len, mark_seen_with, now_secs, payload_cwd, refs_of,
    resolve_dir, searched, session_key, snap, unanswered,
};

/// A repository one of the line's recording statements points git at.
enum Named {
    Repo(snap::RepoRoot),
    /// A place only the shell could name (`cd "$d"`), or one git would not
    /// answer for.
    Unread,
}

fn named(cwd: &Path, places: Vec<intent::Place>) -> Vec<Named> {
    let mut found = Vec::new();
    for place in places {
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

/// Every directory the line spells out, as the filesystem resolves it: a place
/// a statement names, or a word that is a path (a script's argument).
fn spelled(cwd: &Path, command: &str) -> Vec<PathBuf> {
    let places = intent::places(command)
        .into_iter()
        .filter_map(|place| match place {
            intent::Place::Dir(dir) => Some(dir),
            intent::Place::Unknown => None,
        });
    let dirs = places.chain(intent::path_words(command));
    dirs.map(|dir| canonical(&resolve_dir(cwd, Some(&dir))))
        .collect()
}

/// The work trees the line's own text commits in, there or still to be made.
fn committed(cwd: &Path, command: &str) -> Vec<PathBuf> {
    intent::committing_places(command)
        .into_iter()
        .filter_map(|place| match place {
            intent::Place::Dir(dir) => Some(canonical(&resolve_dir(cwd, Some(&dir)))),
            intent::Place::Unknown => None,
        })
        .map(|dir| {
            let tree = dir.ancestors().find(|d| d.join(".git").exists());
            tree.filter(|_| dir.is_dir())
                .map_or_else(|| dir.clone(), Path::to_path_buf)
        })
        .collect()
}

/// Where each repository the line names, and its linked work trees, stand
/// before the call, beyond those `have` already holds.
fn named_before(cwd: &Path, command: &str, have: &[Before]) -> Vec<Before> {
    let mut found: Vec<Before> = Vec::new();
    for place in named(cwd, intent::places(command)) {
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
    if !named(&cwd, intent::history_places(command))
        .iter()
        .any(|n| matches!(n, Named::Unread))
    {
        return None;
    }
    // Said once per repository per session: the same line repeats on every call (gh#1012).
    let repo = snap::open(&cwd).map_or(cwd, |repo| repo.work_tree);
    let name = Fnv::new().feed(repo.to_string_lossy().as_bytes()).0;
    let key = session_key(
        &format!("elsewhere-{name:016x}"),
        payload["session_id"].as_str(),
    );
    if is_seen(&key) {
        return None;
    }
    mark_seen_with(&key, "");
    Some("diffctx did not analyse this command in a repository only the shell could name (a loop variable, a substitution): git's record was read for the repositories the line spells out and the one the call started in. Run `diffctx <repo> --diff --mode impact` in that repository before going on.".to_string())
}

/// Whether a call's `PostToolUse` may be shown what landed during it. A line
/// that runs nothing but readers cannot have landed a commit, and a
/// subagent's call that runs a program the text does not explain is not the
/// parent's commit's: git's record cannot say whose a move was, so what the
/// line itself can do decides (gh#1037, fj#344).
fn may_land(payload: &serde_json::Value, command: &str) -> bool {
    match intent::records(command) {
        Records::No => false,
        Records::Maybe => payload["agent_id"].as_str().is_none(),
        Records::Git => true,
    }
}

/// Why a line has nothing to review. `no-trigger` is for a line the hook never
/// recorded: one it did record found nothing landed, or its record is gone
/// (gh#925).
pub(super) fn unlanded(
    post: bool,
    payload: &serde_json::Value,
    command: &str,
    recorded: bool,
) -> Silence {
    let landing = post
        && may_land(payload, command)
        && payload_cwd(payload).is_some_and(|cwd| snap::open(&cwd).is_ok());
    match (recorded, landing) {
        (true, _) => "nothing-landed",
        (false, true) => "no-record",
        (false, false) => "no-trigger",
    }
}

/// Before any Bash call: what the call's own work tree holds by stat, and, for
/// a call that can land something, where the repository it starts in, every
/// repository its recording statements name and each one's linked work trees
/// stand. Git's reflog says afterwards what the call did, and whatever moved
/// in these repositories during it is the call's (a peer committing in the
/// same checkout is indistinguishable from it). Nothing here reads a file's
/// bytes, and git is asked about refs once for the repository, not once per
/// work tree.
pub(super) fn record_before(
    payload: &serde_json::Value,
    command: &str,
    trace: &mut Trace,
) -> Result<(), Silence> {
    let _phase = diffctx_base::profile::phase("hook.record");
    let landing = may_land(payload, command);
    let cwd = payload_cwd(payload).ok_or("not-git")?;
    if !cwd.is_dir() {
        return Err("not-git");
    }
    let home = match snap::open(&cwd) {
        Ok(repo) => Some(repo),
        Err(snap::SnapshotError::NotARepo(_)) => None,
        Err(e) => return Err(unanswered::git(e)),
    };
    // The stat listing is one git call of its own: it runs beside the refs.
    let mut repos = match &home {
        Some(home) => std::thread::scope(|scope| {
            let stamped = scope.spawn(diffctx_base::profile::carry(|| {
                bracket_before(payload, &home.work_tree);
            }));
            let repos = if landing {
                repos_before(home)
            } else {
                Ok(Vec::new())
            };
            let _ = stamped.join();
            repos
        })?,
        None => Vec::new(),
    };
    if !landing {
        return Err("no-landing");
    }
    repos.extend(named_before(&cwd, command, &repos));
    trace.root = Some(repos.first().ok_or("not-git")?.root.clone());
    let record = Record {
        repos,
        at: now_secs(),
        named: spelled(&cwd, command),
        commits: committed(&cwd, command),
        pushed: intent::pushed_refs(command),
    };
    let json = serde_json::to_string(&record).map_err(|_| "error:record")?;
    mark_seen_with(
        &before_key(payload, command, trace.session.as_deref()),
        &json,
    );
    Ok(())
}

/// The linked work trees the line created: a directory it spells that is now a
/// work tree of a repository it recorded. Each began where its first `HEAD`
/// entry put it, so all it holds since is the call's (gh#920).
pub(super) fn created(record: &Record) -> Result<Vec<Before>, Silence> {
    let mut born = Vec::new();
    for tree in &record.named {
        let Some(git_dir) = git_dir_of(tree).map(|dir| canonical(&dir)) else {
            continue;
        };
        let common = record
            .repos
            .iter()
            .filter_map(|b| b.common.as_ref())
            .find(|common| {
                git_dir.starts_with(canonical(common).join("worktrees"))
                    && !record.repos.iter().chain(&born).any(|b| &b.root == tree)
            });
        let Some(common) = common else { continue };
        let mut tree_before = Before {
            root: tree.clone(),
            head: String::new(),
            tracking: Vec::new(),
            head_cursor: 0,
            head_log: Some(head_log(tree)?),
            common: Some(common.clone()),
        };
        let repo = tree_before.repo_at(tree)?;
        if let Some(first) = head_moves(&tree_before, &repo)?.first() {
            tree_before.head = first.new.to_string();
        }
        born.push(tree_before);
    }
    Ok(born)
}

/// `home` and its linked work trees as the call finds them. The remote-tracking
/// refs are shared by every work tree, so only `home`'s record holds them; the
/// others hold where their own `HEAD` stands.
fn repos_before(home: &snap::RepoRoot) -> Result<Vec<Before>, Silence> {
    let mut repos = vec![refs_of(home)?];
    for (work_tree, head) in work_trees(home)? {
        if work_tree == home.work_tree || !work_tree.is_dir() {
            continue;
        }
        let log = head_log(&work_tree)?;
        repos.push(Before {
            root: work_tree,
            head,
            tracking: Vec::new(),
            head_cursor: log_len(&log)?,
            head_log: Some(log),
            common: Some(home.common_dir.clone()),
        });
    }
    Ok(repos)
}

/// The checked-out work trees of a repository, this one included, with the
/// commit each `HEAD` is at (empty on an unborn branch): one `git worktree
/// list` where opening each tree asked git twice per tree. A bare or pruned
/// entry has no work tree and is left out.
fn work_trees(home: &snap::RepoRoot) -> Result<Vec<(PathBuf, String)>, Silence> {
    let listing = snap::run_git_z(&home.work_tree, &["worktree", "list", "--porcelain", "-z"])
        .map_err(unanswered::git)?;
    let mut trees: Vec<(PathBuf, String, bool)> = Vec::new();
    for line in &listing {
        if let Some(path) = line.strip_prefix("worktree ") {
            trees.push((PathBuf::from(path), String::new(), true));
        } else if let Some(tree) = trees.last_mut() {
            if let Some(head) = line.strip_prefix("HEAD ") {
                tree.1 = head.to_string();
            } else if line == "bare" || line.starts_with("prunable") {
                tree.2 = false;
            }
        }
    }
    Ok(trees
        .into_iter()
        .filter(|(_, _, usable)| *usable)
        .map(|(path, head, _)| {
            let unborn = head.bytes().all(|b| b == b'0');
            (canonical(&path), if unborn { String::new() } else { head })
        })
        .collect())
}
