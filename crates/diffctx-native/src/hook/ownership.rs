//! Whose a commit is. A call's hook claims the commits its reflog shows by
//! id, and by what they change: a commit the session made, once a rebase, an
//! amend or a wrapper wrote it again under another id, is still the
//! session's, and a push of it is not "a commit this session did not make"
//! (gh#1019).

use std::path::Path;

use diffctx_snapshot::snapshot as snap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::pending::PENDING_TTL;
use super::transcript::successor;
use super::{
    Fnv, Record, SEEN_TTL, Silence, Trace, commit_move, file_safe, git_checked, is_rebase_step,
    mark_seen_with, marker, marker_text, seen_headline, session_key,
};

/// A commit a session's hook took as its line's is no other session's: the
/// marker names the session, so a background line of another one that could
/// have written it does not claim it again (Forgejo #97).
fn claim(oid: &str, session: Option<&str>) {
    let session = file_safe(session);
    if !session.is_empty() {
        mark_seen_with(&format!("claim-{oid}"), &session);
    }
}

/// Whether the session `by` is the trace's: the same one, or one it resumed,
/// whose transcript names its successor (gh#1226). Every claim is an unknown
/// session's own: a doubt needs its evidence.
fn is_own(by: &str, trace: &Trace) -> bool {
    let session = file_safe(trace.session.as_deref());
    let mut seen = FxHashSet::default();
    let mut at = by.to_string();
    while !session.is_empty() && at != session {
        let next = trace
            .transcript
            .as_deref()
            .and_then(|own| successor(&own.with_file_name(format!("{at}.jsonl"))));
        match next {
            Some(next) if seen.insert(at) => at = next,
            _ => return false,
        }
    }
    true
}

/// The moves of `entries` in `tree` that another call made: one another
/// session claimed and, when this call's own text commits nothing there, one
/// any call claimed or a call still running says it commits (gh#1224, gh#926).
/// Of two lines that both name a commit the first answered has it, but a
/// background line waits for the other's answer.
pub(super) fn foreign(
    record: &Record,
    tree: &Path,
    entries: &[snap::ReflogEntry],
    late: bool,
    trace: &mut Trace,
) -> FxHashSet<String> {
    let named = record.commits.iter().any(|t| t == tree);
    let mut left = None;
    let mut found = FxHashSet::default();
    for entry in entries {
        if commit_move(&entry.action).is_none() && !is_rebase_step(&entry.action) {
            continue;
        }
        let oid = entry.new.to_string();
        if let Some(by) = seen_headline(&format!("claim-{oid}"), SEEN_TTL) {
            if !trace.claimed.contains(&oid) && (!named || !is_own(&by, trace)) {
                found.insert(oid);
            }
        } else if (!named || late)
            && *left.get_or_insert_with(|| left_to_another(tree, named, late, trace))
        {
            if !late {
                let (old, tree) = (&entry.old, tree.display());
                trace.left = Some(format!(
                    "diffctx did not review {old}..{oid}, which landed in {tree} during this call: another call still running commits there by its own text, and is answered with it. If this call made it, run `diffctx {tree} --diff {old}..{oid} --mode impact`."
                ));
            }
            found.insert(oid);
        }
    }
    found
}

/// Whether an unanswered call says in its text that it commits in `tree`: one
/// still running, or another session's background line, which yields to a line
/// that names the commit itself.
#[expect(
    clippy::disallowed_methods,
    reason = "the hook's own records: a directory that cannot be listed leaves the commit to this call, which reviews it"
)]
fn left_to_another(tree: &Path, named: bool, late: bool, trace: &Trace) -> bool {
    let own = session_key("", trace.session.as_deref());
    let Some(Ok(calls)) = marker("").map(std::fs::read_dir) else {
        return false;
    };
    calls.flatten().any(|call| {
        let key = call.file_name().to_string_lossy().into_owned();
        let (running, mine) = (key.starts_with("before-"), key.ends_with(&own));
        let asked = if running {
            !(late && mine)
        } else {
            key.starts_with("pending") && !named && !mine
        };
        // A record alone, or a background line's list of them.
        let kept = if asked {
            marker_text(&call.path(), PENDING_TTL)
        } else {
            None
        };
        let records = kept.map(|text| if running { format!("[{text}]") } else { text });
        records.is_some_and(|text| {
            serde_json::from_str::<Vec<Record>>(&text)
                .is_ok_and(|found| found.iter().any(|r| r.commits.iter().any(|t| t == tree)))
        })
    })
}

/// `oids` claimed by id, and their patches claimed, for the session.
pub(super) fn claim_made(root: &Path, oids: &[String], trace: &mut Trace) {
    let session = file_safe(trace.session.as_deref());
    for oid in oids {
        claim(oid, trace.session.as_deref());
        trace.claimed.insert(oid.clone());
    }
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
    trace: &Trace,
) -> Result<FxHashSet<String>, Silence> {
    let mut known: FxHashMap<String, bool> = FxHashMap::default();
    let mut owns = |marker: String| {
        seen_headline(&marker, SEEN_TTL)
            .is_some_and(|by| *known.entry(by).or_insert_with_key(|by| is_own(by, trace)))
    };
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
