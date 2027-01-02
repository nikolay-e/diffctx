//! The hook computes a review from what git recorded, so for any command
//! line an agent can write, what the released hook reviewed must be what
//! landed: the reviewed tree equals the landed `HEAD^{tree}` in each
//! repository, a pushed branch's tip is reviewed, or the hook says in words
//! that it did not review (gh#508's gate; AC8).
//!
//! Lines come from a grammar (`support/hook/line.rs`) in families, run in
//! scratch repositories under every bash this machine has — 3.2 at
//! `/bin/bash` on macOS, 5 beside it when installed — with the released
//! binary driven Pre -> line -> Post as Claude Code does. What a line
//! recorded is read from git; what was reviewed, from what the hook printed.
//!
//! The red baseline is below, checked both ways: a red family whose lines
//! the hook now reviews fails the suite until it moves to green, and a green
//! one that fails is a regression. A red family is built so that every line
//! in it shows the miss, so the baseline does not depend on the seed. The
//! hook decides from git's record and watches the repository the call
//! starts in with its linked work trees and every repository its recording
//! statements name: the green families are lines run from their own
//! repository, however they spell the way to it, and what is red is a
//! repository no statement of the call names (T21, fj#127).
//!
//! The git-failure family at the end fails each git call a review makes, in
//! turn, through the `FAKE_GIT` shim of `git_faults.rs`: what the agent is
//! shown is a review or says in words that there was none.
//!
//! `DIFFCTX_HOOK_PROPERTY_CASES` (default 6 lines per family and bash),
//! `DIFFCTX_HOOK_PROPERTY_SEED` (a number; `random` for the nightly run),
//! `DIFFCTX_TEST_HOOK_BIN` (a binary other than the one cargo built).

#![cfg(unix)]

#[path = "support/fake_git.rs"]
#[expect(
    dead_code,
    reason = "this suite drives the shim and leaves the translated one to the others"
)]
mod fake_git;
#[path = "support/hook/mod.rs"]
mod hook;

use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestError, TestRunner};

use hook::calls::{Call, Session};
use hook::line::{Cwd, Join, Line, Op, Part, Reach, Repo, Wrapper};

/// The line as an agent runs it in the repository its first part works in:
/// the call starts there, whatever way the line spells to reach it.
fn at_home(line: Line) -> Line {
    let cwd = Cwd::In(line.parts[0].repo);
    Line { cwd, ..line }
}

/// The line run from somewhere that is not the repository its first part
/// works in.
fn away(line: Line) -> Line {
    let repo = line.parts[0].repo;
    let cwd = if line.cwd == Cwd::In(repo) {
        Cwd::Neutral
    } else {
        line.cwd
    };
    Line { cwd, ..line }
}

fn home(lines: BoxedStrategy<Line>) -> BoxedStrategy<Line> {
    lines.prop_map(at_home).boxed()
}

const DEFAULT_SEED: u64 = 0x0508_0001;

#[derive(Clone, Copy)]
enum Expect {
    Green,
    /// Every line of the family shows a `tag` violation; `issue` owns it.
    Red {
        tag: &'static str,
        issue: &'static str,
    },
}

fn cases() -> u32 {
    std::env::var("DIFFCTX_HOOK_PROPERTY_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6)
}

fn seed() -> RngSeed {
    match std::env::var("DIFFCTX_HOOK_PROPERTY_SEED") {
        Ok(v) if v == "random" => RngSeed::Random,
        Ok(v) => v
            .parse::<u64>()
            .map_or(RngSeed::Fixed(DEFAULT_SEED), RngSeed::Fixed),
        Err(_) => RngSeed::Fixed(DEFAULT_SEED),
    }
}

fn family(name: &str, expect: Expect, lines: &BoxedStrategy<Line>) {
    let shells = hook::shells();
    assert!(!shells.is_empty(), "{name}: no bash on this machine");
    for shell in &shells {
        let config = Config {
            cases: cases(),
            max_shrink_iters: if matches!(expect, Expect::Red { .. }) {
                0
            } else {
                24
            },
            failure_persistence: None,
            rng_seed: seed(),
            ..Config::default()
        };
        let outcome = TestRunner::new(config).run(lines, |line| {
            let world = hook::world::World::new();
            let driven = hook::drive::drive(&world, shell, &line);
            hook::judge::judge(&world, &driven).map_err(TestCaseError::fail)
        });
        verdict(name, &shell.label, expect, outcome);
    }
}

fn verdict(name: &str, shell: &str, expect: Expect, outcome: Result<(), TestError<Line>>) {
    let failure = match outcome {
        Ok(()) => None,
        Err(TestError::Fail(reason, line)) => Some((reason.to_string(), line)),
        Err(TestError::Abort(reason)) => panic!("{name} [{shell}]: proptest aborted: {reason}"),
    };
    match (expect, failure) {
        (Expect::Green, None) => {}
        (Expect::Green, Some((reason, line))) => {
            panic!(
                "{name} [{shell}]: a line the hook must answer for is not answered for\n{reason}\nminimal line: {line:?}"
            )
        }
        (Expect::Red { .. }, Some((reason, _))) if reason.contains("HARNESS") => {
            panic!("{name} [{shell}]: the harness failed, which a red family would hide\n{reason}")
        }
        (Expect::Red { tag, issue }, Some((reason, line))) => {
            assert!(
                reason.contains(tag),
                "{name} [{shell}]: red for {issue} as {tag}, but the violation is another\n{reason}"
            );
            eprintln!("known red {name} [{shell}] {tag} {issue}: {line:?}");
        }
        (Expect::Red { tag, issue }, None) => panic!(
            "{name} [{shell}]: every line was answered for: the {tag} baseline entry for {issue} is stale, move the family to green"
        ),
    }
}

#[test]
fn commits_in_every_spelling_are_reviewed() {
    family(
        "commit_forms",
        Expect::Green,
        &home(hook::strategies::commit_forms()),
    );
}

#[test]
fn pushes_are_reviewed_as_git_printed_them() {
    family(
        "push_forms",
        Expect::Green,
        &home(hook::strategies::push_forms()),
    );
}

#[test]
fn merges_picks_reverts_and_am_are_reviewed() {
    family(
        "integration_verbs",
        Expect::Green,
        &home(hook::strategies::integration_verbs()),
    );
}

#[test]
fn a_background_line_is_reviewed_at_the_next_event() {
    family(
        "background_lines",
        Expect::Green,
        &home(hook::strategies::background_lines()),
    );
}

#[test]
fn a_line_that_exits_non_zero_is_still_reviewed() {
    family(
        "failing_lines",
        Expect::Green,
        &home(hook::strategies::failing_lines()),
    );
}

#[test]
fn a_git_only_the_shell_runs_is_reviewed_or_reported() {
    family(
        "hidden_git",
        Expect::Green,
        &home(hook::strategies::hidden_git()),
    );
}

#[test]
fn a_new_branch_on_a_pushed_one_reviews_only_its_own_commits() {
    family(
        "new_branches",
        Expect::Green,
        &home(hook::strategies::new_branches()),
    );
}

/// How the engine is stopped under a review: the compute deadline spent
/// before the first poll, cut at the n-th poll, or the n-th blob read failing.
#[derive(Clone, Debug)]
enum Stop {
    Expired,
    AfterPolls(u32),
    ReadFault(u32),
}

fn stops() -> BoxedStrategy<Stop> {
    prop_oneof![
        Just(Stop::Expired),
        (0u32..160).prop_map(Stop::AfterPolls),
        // This world's review makes four blob reads: a later one is never struck.
        (0u32..4).prop_map(Stop::ReadFault),
    ]
    .boxed()
}

/// The words a review that did not finish uses for it.
const NAMED_REASONS: [&str; 5] = [
    "partial",
    "not determined",
    "did not review",
    "could not read",
    "stopped",
];

fn commit_payload(world: &hook::world::World, kind: &str, cwd: &std::path::Path) -> String {
    let mut payload = serde_json::json!({
        "session_id": "prop-session",
        "transcript_path": world.root().join("transcript.jsonl"),
        "cwd": cwd,
        "permission_mode": "default",
        "hook_event_name": kind,
        "tool_name": "Bash",
        "tool_input": { "command": "git commit -qm wide", "description": "property case" },
        "tool_use_id": "toolu_1",
    });
    if kind == "PostToolUse" {
        payload["tool_response"] = serde_json::json!({ "stdout": "", "stderr": "", "interrupted": false, "isImage": false });
    }
    payload.to_string()
}

/// What one hook event printed for the agent, and what the engine said on
/// stderr while it ran.
fn hook_under(
    world: &hook::world::World,
    event: &str,
    cwd: &std::path::Path,
    stdin: &str,
    stop: &Stop,
) -> (String, String) {
    use std::io::Write as _;
    use std::process::Stdio;
    let mut command = world.command(hook::drive::hook_bin());
    command
        .args(["hook", event])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match stop {
        Stop::Expired => command.env("DIFFCTX_TEST_DEADLINE_EXPIRED", "1"),
        Stop::AfterPolls(n) => command.env("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", n.to_string()),
        Stop::ReadFault(n) => command.env("DIFFCTX_TEST_READ_FAULT", n.to_string()),
    };
    let mut child = command.spawn().expect("HARNESS: spawn the hook");
    child
        .stdin
        .take()
        .expect("HARNESS: hook stdin")
        .write_all(stdin.as_bytes())
        .expect("HARNESS: feed the hook");
    let out = child
        .wait_with_output()
        .expect("HARNESS: wait for the hook");
    let doc: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
    let printed = ["additionalContext", "permissionDecisionReason"]
        .iter()
        .filter_map(|key| doc["hookSpecificOutput"][*key].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (printed, String::from_utf8_lossy(&out.stderr).into_owned())
}

/// A commit the engine could not review to the end is said to be unfinished,
/// with the reason: a deadline, a failed read, a failed engine each reach the
/// hook's output by name, and none of them reads as "reaches nothing" or as
/// silence.
#[test]
fn an_unfinished_review_reaches_the_output_with_its_reason() {
    let config = Config {
        cases: cases(),
        max_shrink_iters: 24,
        failure_persistence: None,
        rng_seed: seed(),
        ..Config::default()
    };
    let outcome = TestRunner::new(config).run(&stops(), |stop| {
        let world = hook::world::World::new();
        let work = world.path(Repo::A);
        std::fs::write(
            work.join("tracked.py"),
            "def total(items):\n    return sum(items) * 2\n",
        )
        .expect("HARNESS: write");
        world.git(&work, &["add", "tracked.py"]);
        let (pre, pre_err) = hook_under(
            &world,
            "pretooluse",
            &work,
            &commit_payload(&world, "PreToolUse", &work),
            &stop,
        );
        world.git(&work, &["commit", "-q", "-m", "wide"]);
        let (post, post_err) = hook_under(
            &world,
            "posttooluse",
            &work,
            &commit_payload(&world, "PostToolUse", &work),
            &stop,
        );
        let printed = format!("{pre}\n{post}");
        let struck = pre_err.contains("injected read fault") || post_err.contains("injected read fault");
        let finished = printed.contains("charge") && !NAMED_REASONS.iter().any(|w| printed.contains(w));
        let named = NAMED_REASONS.iter().any(|w| printed.contains(w));
        let expired = matches!(stop, Stop::Expired);
        if printed.trim().is_empty() {
            return Err(TestCaseError::fail(format!(
                "[silent] {stop:?}: a commit whose review did not finish printed nothing"
            )));
        }
        if (expired || struck) && !named {
            return Err(TestCaseError::fail(format!(
                "[unnamed] {stop:?}: the engine was stopped and the output names no reason:\n{printed}"
            )));
        }
        if (expired || struck) && printed.contains("reaches nothing outside the diff") {
            return Err(TestCaseError::fail(format!(
                "[clean] {stop:?}: a stopped review claims the change reaches nothing:\n{printed}"
            )));
        }
        if !named && !finished {
            return Err(TestCaseError::fail(format!(
                "[unfinished] {stop:?}: neither the review's callers nor a reason were printed:\n{printed}"
            )));
        }
        Ok(())
    });
    match outcome {
        Ok(()) => {}
        Err(TestError::Fail(reason, stop)) => {
            panic!("an unfinished review is not named\n{reason}\nminimal stop: {stop:?}")
        }
        Err(TestError::Abort(reason)) => panic!("proptest aborted: {reason}"),
    }
}

// What the hook rebuilt on git's record answers for (wave 3).

#[test]
fn a_rebase_is_reviewed() {
    family("rebases", Expect::Green, &home(hook::strategies::rebases()));
}

/// A script that commits in the repository the call starts in is seen by
/// git's record of that repository, whatever the line shows.
#[test]
fn a_commit_inside_a_script_in_the_watched_repository_is_reviewed() {
    family("scripts_here", Expect::Green, &scripts_here());
}

#[test]
fn an_empty_commit_is_said_to_change_no_file() {
    family(
        "empty_commits",
        Expect::Green,
        &home(hook::strategies::empty_commits()),
    );
}

#[test]
fn a_force_push_reviews_what_the_push_changed() {
    family(
        "force_pushes",
        Expect::Green,
        &home(hook::strategies::force_pushes()),
    );
}

/// A push of several refs reviews the first one the line names, not the
/// first in git's report (the remote's refs, sorted, before new ones) or in
/// the tracking refs, and names the refs it left unanalysed. `topic` changes
/// what `caller.py` calls; `main`'s commit reaches nothing.
#[test]
fn a_push_of_several_refs_reviews_the_first_it_names_and_names_the_rest() {
    let shell = &hook::shells()[0];
    for quiet in ["", "-q "] {
        let world = hook::world::World::new();
        let work = world.path(Repo::A);
        world.git(&work, &["checkout", "-q", "topic"]);
        std::fs::write(
            work.join("tracked.py"),
            "def total(items):\n    return sum(items) + 1\n",
        )
        .expect("HARNESS: write");
        world.git(&work, &["commit", "-q", "-am", "total"]);
        world.git(&work, &["checkout", "-q", "main"]);
        std::fs::write(work.join("other.py"), "RATE = 3\n").expect("HARNESS: write");
        world.git(&work, &["commit", "-q", "-am", "rate"]);
        let command = format!("git push {quiet}origin topic:release main");
        let printed = hook::drive::drive_command(&world, shell, &work, &command).printed();
        for want in [
            "diffctx reviewed the push to release.",
            "caller.py::charge",
            "1 other pushed ref(s) are not analysed: main.",
        ] {
            assert!(printed.contains(want), "{command}: no {want:?}\n{printed}");
        }
    }
}

#[test]
fn a_push_over_a_peer_commit_says_it_publishes_it() {
    family(
        "pushes_over_a_peer_commit",
        Expect::Green,
        &home(hook::strategies::pushes_over_a_peer_commit()),
    );
}

#[test]
fn a_peer_commit_in_the_window_is_read_as_changed_during_the_call() {
    family(
        "peer_commits_in_the_window",
        Expect::Green,
        &home(hook::strategies::peer_commits_in_the_window()),
    );
}

/// What a session's calls are shown is keyed to the call that caused it and to
/// the repository its command names, not to the repository the session
/// started in or to whatever git recorded while the call ran. One call per
/// shape: gh#1049, gh#894, gh#1019, gh#1037, fj#344.
fn pending_edit(world: &hook::world::World, repo: Repo, step: usize) {
    std::fs::write(
        world.path(repo).join("tracked.py"),
        format!("def total(items):\n    return sum(items) + {step}\n"),
    )
    .expect("HARNESS: write");
}

#[test]
fn a_commit_in_a_repository_the_session_did_not_start_in_is_reviewed() {
    let world = hook::world::World::new();
    let target = world.path(Repo::B);
    for (step, start) in [world.neutral(), world.path(Repo::A)].iter().enumerate() {
        pending_edit(&world, Repo::B, step + 1);
        let command = format!("cd '{}' && git commit -q -am bump", target.display());
        let session = format!("s{step}");
        let printed = Session::new(&world, &session).line(&Call::new("t1", start, &command));
        assert!(
            printed.contains("caller.py::charge"),
            "{command} from {}: {printed}",
            start.display()
        );
        assert!(!printed.contains("did not analyse"), "{printed}");
    }
}

#[test]
fn a_read_in_another_repository_gets_no_block() {
    let world = hook::world::World::new();
    let (start, other) = (world.path(Repo::A), world.path(Repo::B));
    pending_edit(&world, Repo::B, 1);
    let other = other.display();
    let session = Session::new(&world, "s1");
    for (step, command) in [
        format!("git -C '{other}' status --short"),
        format!("git -C '{other}' diff"),
        format!("git -C '{other}' show HEAD"),
        format!("git -C '{other}' status --porcelain; git -C '{other}' rev-parse --short HEAD"),
        format!("git -C '{other}' log -1 --oneline"),
        format!("cd '{other}' && git log -1 --oneline && git rev-parse HEAD"),
        format!("cd '{other}' && git status"),
    ]
    .iter()
    .enumerate()
    {
        let id = format!("t{step}");
        let printed = session.line(&Call::new(&id, &start, command));
        assert_eq!(printed, "", "{command}");
    }
}

#[test]
fn a_commit_a_rebase_rewrote_is_still_the_sessions_own() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let session = Session::new(&world, "s1");
    pending_edit(&world, Repo::A, 1);
    session.line(&Call::new("t1", &work, "git commit -q -am own"));
    // Another clone publishes to main, and a rebase no hook call saw (a
    // wrapper, another thread) puts the session's commit on top of it.
    world.peer_push(Repo::A);
    world.git(
        &world.root().join("peer-A"),
        &["push", "-q", "origin", "HEAD:main"],
    );
    world.git(&work, &["fetch", "-q", "origin"]);
    world.git(&work, &["rebase", "-q", "origin/main"]);
    let printed = session.line(&Call::new("t2", &work, "git push -q origin HEAD:main"));
    assert!(printed.contains("diffctx reviewed"), "{printed}");
    assert!(!printed.contains("did not make"), "{printed}");
}

/// What a push sent is the commits the remote lacked, not the range its ref
/// moved over: a rebase onto upstream sent nothing new (gh#953, fj#229), a
/// branch that merges another remote line sent only its own commits (gh#936,
/// fj#274), and a push another work tree made is no commit line's (gh#618,
/// fj#294).
#[test]
fn a_force_push_after_a_rebase_reviews_none_of_the_upstream_commits() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let session = Session::new(&world, "s1");
    world.git(&work, &["checkout", "-q", "topic"]);
    world.git(&work, &["push", "-q", "origin", "topic"]);
    let old = world.git(&work, &["rev-parse", "HEAD"]);
    world.git(&work, &["checkout", "-q", "main"]);
    std::fs::write(
        work.join("tracked.py"),
        "def total(items):\n    return sum(items) + 9\n",
    )
    .expect("HARNESS: write");
    world.git(&work, &["commit", "-q", "-am", "upstream change"]);
    world.git(&work, &["push", "-q", "origin", "main"]);
    world.git(&work, &["checkout", "-q", "topic"]);
    world.git(&work, &["rebase", "-q", "main"]);
    let command = "git push -q --force-with-lease origin topic";
    let printed = session.line(&Call::new("t1", &work, command));
    assert!(printed.contains("pushes no new patch"), "{printed}");
    assert!(!printed.contains("changes no file"), "{printed}");
    let tip = world.git(&work, &["rev-parse", "HEAD"]);
    assert!(printed.contains(&format!("{old}...{tip}")), "{printed}");
    for upstream in ["tracked.py", "charge"] {
        assert!(!printed.contains(upstream), "{upstream}: {printed}");
    }
}

/// A replayed commit of the session's own is no empty change (fj#587): the
/// answer names the old and the new tip, and what it did not read.
#[test]
fn a_push_of_the_same_patch_on_a_new_base_says_so() {
    for quiet in ["-q ", ""] {
        let world = hook::world::World::new();
        let work = world.path(Repo::A);
        let session = Session::new(&world, "s1");
        world.git(&work, &["checkout", "-q", "-b", "own", "main"]);
        pending_edit(&world, Repo::A, 1);
        world.git(&work, &["commit", "-q", "-am", "own change"]);
        world.git(&work, &["push", "-q", "origin", "own"]);
        let old = world.git(&work, &["rev-parse", "HEAD"]);
        world.git(&work, &["checkout", "-q", "main"]);
        std::fs::write(work.join("moved.py"), "MOVED = 1\n").expect("HARNESS: write");
        world.git(&work, &["add", "moved.py"]);
        world.git(&work, &["commit", "-q", "-m", "upstream"]);
        world.git(&work, &["push", "-q", "origin", "main"]);
        world.git(&work, &["checkout", "-q", "own"]);
        world.git(&work, &["rebase", "-q", "main"]);
        let new = world.git(&work, &["rev-parse", "HEAD"]);
        let command = format!("git push {quiet}--force-with-lease origin own");
        let printed = session.line(&Call::new("t1", &work, &command));
        let said = format!("{old}...{new} pushes no new patch");
        assert!(printed.contains(&said), "{command}: {printed}");
        assert!(!printed.contains("changes no file"), "{printed}");
    }
}

#[test]
fn a_branch_that_merges_another_remote_line_is_reviewed_from_that_line() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let session = Session::new(&world, "s1");
    world.git(&work, &["checkout", "-q", "-b", "line", "main"]);
    std::fs::write(work.join("line.py"), "LINE = 1\n").expect("HARNESS: write");
    world.git(&work, &["add", "line.py"]);
    world.git(&work, &["commit", "-q", "-m", "line"]);
    world.git(&work, &["push", "-q", "origin", "line"]);
    world.git(&work, &["checkout", "-q", "-b", "merged", "main"]);
    pending_edit(&world, Repo::A, 5);
    world.git(&work, &["commit", "-q", "-am", "own change"]);
    world.git(&work, &["merge", "-q", "--no-edit", "line"]);
    let base = world.git(&work, &["rev-parse", "origin/line"]);
    let tip = world.git(&work, &["rev-parse", "HEAD"]);
    let printed = session.line(&Call::new("t1", &work, "git push -q origin merged"));
    assert!(printed.contains(&format!("{base}..{tip}")), "{printed}");
}

#[test]
fn a_peers_push_from_another_work_tree_is_no_commit_lines_push() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let mine = world.root().join("wt-mine");
    world.git(
        &work,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "mine",
            &mine.to_string_lossy(),
        ],
    );
    world.git(&work, &["checkout", "-q", "-b", "dev"]);
    let session = Session::new(&world, "s1");
    let commit = Call::new("t1", &mine, "git commit -q --allow-empty -m mine");
    session.pre(&commit);
    world.git(&mine, &["commit", "-q", "--allow-empty", "-m", "mine"]);
    world.git(&work, &["commit", "-q", "--allow-empty", "-m", "peer"]);
    world.git(&work, &["push", "-q", "origin", "HEAD:main"]);
    let printed = session.post(&commit, "");
    assert!(!printed.contains("this push"), "{printed}");
}

/// fj#294: a background `git push origin feature` is read at a later event,
/// which has no command text; a peer's push of `main` that landed meanwhile is
/// not the line's.
#[test]
fn a_peers_push_is_not_a_background_pushs_late_review() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let peer = world.root().join("wt-peer");
    world.git(
        &work,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "peer",
            &peer.to_string_lossy(),
        ],
    );
    let session = Session::new(&world, "s1");
    let push = Call::new("t1", &work, "git push -q origin feature").in_background();
    session.pre(&push);
    session.launched(&push);
    std::fs::write(peer.join("peer.py"), "def peer_work():\n    return 1\n")
        .expect("HARNESS: write");
    world.git(&peer, &["add", "peer.py"]);
    world.git(&peer, &["commit", "-q", "-m", "peer"]);
    world.git(&peer, &["push", "-q", "origin", "HEAD:main"]);
    let printed = session.line(&Call::new("t2", &work, "echo done"));
    assert_eq!(printed, "", "the peer's push is shown as the line's");
}

/// A push is a line that runs one: a read whose output carries git's push
/// report (a log, a transcript) pushed nothing, and the report only confirms
/// what a `git push` of the line moved (fj#373).
#[test]
fn a_push_report_a_read_prints_is_no_push() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let session = Session::new(&world, "s1");
    pending_edit(&world, Repo::A, 1);
    world.git(&work, &["commit", "-q", "-am", "bump"]);
    let old = world.git(&work, &["rev-parse", "--short", "origin/main"]);
    let new = world.git(&work, &["rev-parse", "--short", "HEAD"]);
    let report = format!("   {old}..{new}  main -> main\n");
    for (id, command) in [
        ("t1", "jq -r .name f.json"),
        ("t2", "jq -r .name \"$(echo f.json)\""),
    ] {
        let read = Call::new(id, &work, command);
        assert_eq!(session.pre(&read), "", "{command}");
        assert_eq!(session.post(&read, &report), "", "{command}");
    }
    let push = Call::new("t3", &work, "git push -q origin main");
    session.pre(&push);
    world.git(&work, &["push", "-q", "origin", "main"]);
    let printed = session.post(&push, &report);
    assert!(printed.contains("diffctx reviewed"), "{printed}");
}

/// What a line without `git push` in its text prints counts when a remote ref
/// moved in the call to the tip it names: a script that pushes is reviewed
/// (fj#373), and a peer's push under a line that printed something else is
/// not this line's (Forgejo #121).
#[test]
fn a_wrapper_that_pushes_is_reviewed_and_a_peers_push_is_not_its_own() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let session = Session::new(&world, "s1");
    pending_edit(&world, Repo::A, 1);
    world.git(&work, &["commit", "-q", "-am", "bump"]);
    let old = world.git(&work, &["rev-parse", "--short", "origin/main"]);
    let new = world.git(&work, &["rev-parse", "--short", "HEAD"]);
    let script = world.root().join("push.sh");
    std::fs::write(&script, "git push -q origin main\n").expect("HARNESS: write");
    let wrapper = format!("sh '{}'", script.display());
    let push = Call::new("t1", &work, &wrapper);
    session.pre(&push);
    world.git(&work, &["push", "-q", "origin", "main"]);
    let report = format!("   {old}..{new}  main -> main\n");
    let printed = session.post(&push, &report);
    assert!(printed.contains("diffctx reviewed"), "{printed}");

    for (step, printed) in ["done\n", report.as_str()].into_iter().enumerate() {
        pending_edit(&world, Repo::A, step + 2);
        world.git(&work, &["commit", "-q", "-am", "bump again"]);
        let id = format!("t{}", step + 2);
        let read = Call::new(&id, &work, "jq -r .name \"$(echo f.json)\"");
        session.pre(&read);
        world.git(&work, &["push", "-q", "origin", "main"]);
        assert_eq!(session.post(&read, printed), "", "{printed}");
    }
}

#[test]
fn a_background_search_is_not_closed_as_a_push_of_a_peers_commits() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let session = Session::new(&world, "s1");
    let search = Call::new("t1", &work, "grep -rn total .").in_background();
    session.pre(&search);
    session.launched(&search);
    world.peer_commit(Repo::A);
    world.peer_commit(Repo::A);
    let printed = session.line(&Call::new("t2", &work, "echo done"));
    assert_eq!(printed, "", "the next call is shown the peer's commits");
}

#[test]
fn a_parents_commit_is_not_delivered_into_a_scouts_unrelated_calls() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let session = Session::new(&world, "s1");
    for (step, scout_answers_first) in [true, false].into_iter().enumerate() {
        pending_edit(&world, Repo::A, step + 1);
        let (scout_id, parent_id) = (format!("u{step}"), format!("m{step}"));
        let scout = Call::new(&scout_id, &work, "sleep 240").by("agent-1");
        let commit = Call::new(&parent_id, &work, "git commit -q -am bump");
        assert_eq!(session.pre(&scout), "");
        assert_eq!(session.pre(&commit), "");
        world.git(&work, &["commit", "-q", "-am", "bump"]);
        let (to_scout, to_parent) = if scout_answers_first {
            (session.post(&scout, ""), session.post(&commit, ""))
        } else {
            let parent = session.post(&commit, "");
            (session.post(&scout, ""), parent)
        };
        assert_eq!(to_scout, "", "the scout's `sleep` is shown the commit");
        assert!(to_parent.contains("caller.py::charge"), "{to_parent}");
    }
}

/// The commit `git cherry-pick --continue` makes after a conflict is the
/// call's own: its range ends at the head the call left (fj#385).
#[test]
fn a_commit_cherry_pick_continue_makes_is_in_the_calls_range() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    world.git(&work, &["checkout", "-q", "-b", "conflict", "main~1"]);
    std::fs::write(work.join("other.py"), "RATE = 3  # A\n").expect("HARNESS: write");
    std::fs::write(work.join("fresh.py"), "def fresh():\n    return 1\n").expect("HARNESS: write");
    world.git(&work, &["add", "-A"]);
    world.git(&work, &["commit", "-q", "-m", "conflicting pick"]);
    world.git(&work, &["checkout", "-q", "main"]);
    let command = "git cherry-pick conflict || { git checkout --ours other.py && git add -A && git cherry-pick --continue; }";
    let printed = Session::new(&world, "s1").line(&Call::new("t1", &work, command));
    let head = world.git(&work, &["rev-parse", "HEAD"]);
    assert!(printed.contains(&head), "{printed}");
}

/// What a call pulls in is another session's work: a commit made after a
/// pull is reviewed from where the pull left the branch, and a fast-forward
/// onto fetched commits is no change of the call's (gh#895, fj#381).
#[test]
fn what_a_call_pulls_in_is_not_its_own_change() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    world.peer_push(Repo::A);
    let peer = world.root().join("peer-A");
    world.git(&peer, &["push", "-q", "origin", "HEAD:main"]);
    pending_edit(&world, Repo::A, 1);
    let pulled = "git pull -q --rebase --autostash origin main && git commit -q -am mine";
    let printed = Session::new(&world, "s1").line(&Call::new("t1", &work, pulled));
    assert!(printed.contains("caller.py::charge"), "{printed}");
    assert!(!printed.contains("peer_push"), "{printed}");

    world.git(
        &work,
        &["checkout", "-q", "--no-track", "-b", "local", "origin/main"],
    );
    world.peer_push(Repo::A);
    world.git(&peer, &["push", "-q", "origin", "HEAD:main"]);
    let caught_up = "git fetch -q origin && git merge -q --ff-only origin/main";
    let printed = Session::new(&world, "s2").line(&Call::new("t2", &work, caught_up));
    assert_eq!(printed, "", "a fast-forward onto fetched commits");
}

/// A pull that rebases replays the session's local commits, however the line or the
/// configuration asks for the rebase: the commit made after it is the call's (gh#895, fj#381).
#[test]
fn a_commit_after_a_pull_that_replays_a_local_one_is_the_calls() {
    for pull in [
        "git pull --rebase --autostash origin main",
        "git pull -q --autostash --rebase origin main",
        "git -c pull.rebase=true pull -q --autostash origin main",
    ] {
        let world = hook::world::World::new();
        let work = world.path(Repo::A);
        let session = Session::new(&world, "s1");
        pending_edit(&world, Repo::A, 1);
        session.line(&Call::new("t1", &work, "git commit -q -am first"));
        world.peer_push(Repo::A);
        let peer = world.root().join("peer-A");
        world.git(&peer, &["push", "-q", "origin", "HEAD:main"]);
        pending_edit(&world, Repo::A, 2);
        let line = format!("{pull} && git commit -q -am second");
        let printed = session.line(&Call::new("t2", &work, &line));
        assert!(printed.contains("caller.py::charge"), "{pull}: {printed}");
        assert!(!printed.contains("peer_push"), "{pull}: {printed}");
        let pushed = session.line(&Call::new("t3", &work, "git push -q origin HEAD:main"));
        assert!(!pushed.contains("did not make"), "{pull}: {pushed}");
    }
}

/// Another work tree's move during the call is not the call's unless the line
/// names that work tree (gh#926).
#[test]
fn another_work_trees_move_in_the_window_is_not_the_calls() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let peer_tree = world.root().join("peer-tree");
    let peer_tree_arg = peer_tree.to_string_lossy();
    world.git(
        &work,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "peer-pick",
            &peer_tree_arg,
            "main",
        ],
    );
    let session = Session::new(&world, "s1");
    pending_edit(&world, Repo::A, 1);
    let commit = Call::new("t1", &work, "git commit -q -am bump");
    session.pre(&commit);
    world.git(&peer_tree, &["cherry-pick", "topic"]);
    let picked = world.git(&peer_tree, &["rev-parse", "HEAD"]);
    world.git(&work, &["commit", "-q", "-am", "bump"]);
    let printed = session.post(&commit, "");
    assert!(printed.contains("caller.py::charge"), "{printed}");
    assert!(!printed.contains(&picked), "{printed}");
}

/// A commit made while two calls run is the one's whose text commits: the
/// other, a program the hook cannot read, is told nothing, whichever is answered
/// first and whether or not it runs in the background (gh#1224, Forgejo #629).
#[test]
fn a_commit_is_reviewed_in_the_call_whose_text_makes_it() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let (author, peer) = (Session::new(&world, "a"), Session::new(&world, "b"));
    for (step, (line, background)) in [
        ("python3 -c pass", false),
        ("python3 -c pass", true),
        ("sh -c 'sleep 9' && git commit -q -am later", true),
    ]
    .into_iter()
    .enumerate()
    {
        pending_edit(&world, Repo::A, step + 1);
        let id = format!("t{step}");
        let commit = Call::new(&id, &work, "git commit -q -am bump; sleep 5");
        let mut other = Call::new(&id, &work, line);
        other.background = background;
        author.pre(&commit);
        peer.pre(&other);
        if background {
            assert_eq!(peer.launched(&other), "");
        }
        world.git(&work, &["commit", "-q", "-am", "bump"]);
        let to_peer = if background {
            peer.line(&Call::new("next", &work, "echo done"))
        } else {
            peer.post(&other, "")
        };
        assert_eq!(to_peer, "", "{line}");
        let to_author = author.post(&commit, "");
        assert!(
            to_author.contains("caller.py::charge"),
            "{line}: {to_author}"
        );
        let after = peer.line(&Call::new("last", &work, "echo done"));
        assert_eq!(after, "", "{line}: answered twice");
    }
}

/// Two calls that commit in one checkout at once each get their own commit,
/// whoever is answered first: git printed which one it made
/// (Forgejo #604, #609, #612).
#[test]
fn calls_that_commit_at_once_are_each_answered_with_their_own() {
    for author_lands_first in [true, false] {
        for peer_answers_first in [true, false] {
            let shape = format!("author first {author_lands_first}, peer {peer_answers_first}");
            let world = hook::world::World::new();
            let work = world.path(Repo::A);
            let (author, peer) = (Session::new(&world, "a"), Session::new(&world, "b"));
            pending_edit(&world, Repo::A, 1);
            std::fs::write(work.join("peer.py"), "def of_the_peer():\n    return 1\n")
                .expect("HARNESS: write");
            world.git(&work, &["add", "-N", "peer.py"]);
            let own = Call::new("t1", &work, "git commit -m own -- tracked.py");
            let others = Call::new("t1", &work, "git commit -m others -- peer.py");
            author.pre(&own);
            peer.pre(&others);
            let commit = |name: &str, path: &str| {
                let printed = world.git(&work, &["commit", "-m", name, "--", path]);
                (printed, world.git(&work, &["rev-parse", "HEAD"]))
            };
            let start = world.git(&work, &["rev-parse", "HEAD"]);
            let first = author_lands_first.then(|| commit("own", "tracked.py"));
            let (peers, theirs) = commit("others", "peer.py");
            let (made, mine) = first.unwrap_or_else(|| commit("own", "tracked.py"));
            let (before_mine, before_theirs) = if author_lands_first {
                (&start, &mine)
            } else {
                (&theirs, &start)
            };
            let answer_peer = || peer.post(&others, &peers);
            let early = peer_answers_first.then(answer_peer);
            let to_author = author.post(&own, &made);
            let to_peer = early.unwrap_or_else(answer_peer);
            assert!(
                to_author.contains("caller.py::charge"),
                "{shape}: {to_author}"
            );
            assert!(
                to_author.contains(&format!("{before_mine}..{mine}")),
                "{shape}: {to_author}"
            );
            assert!(
                to_peer.contains(&format!("{before_theirs}..{theirs}")),
                "{shape}: {to_peer}"
            );
            let pushed = author.line(&Call::new("t2", &work, "git push -q origin HEAD:main"));
            assert!(
                pushed.contains("publishes 1 commit(s)"),
                "{shape}: {pushed}"
            );
        }
    }
}

/// A program that commits through git-mux names no commit in its line, but its
/// output does: the commit is its own while a peer's line still says it commits.
#[test]
fn a_wrapper_whose_output_names_its_commit_is_answered_with_it() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let (author, peer) = (Session::new(&world, "a"), Session::new(&world, "b"));
    pending_edit(&world, Repo::A, 1);
    let own = Call::new("t1", &work, "ship -m own -- tracked.py");
    author.pre(&own);
    peer.pre(&Call::new("t1", &work, "git commit -m others -- peer.py"));
    world.git(&work, &["commit", "-q", "-m", "own", "--", "tracked.py"]);
    let made = world.git(&work, &["rev-parse", "HEAD"]);
    let printed = format!("git-mux: {} on main \u{2014} own\nship: OK", &made[..10]);
    let answer = author.post(&own, &printed);
    assert!(answer.contains("caller.py::charge"), "{answer}");
}

/// `git gc` drops the old entries of a reflog, so the log is shorter than when
/// the call began: what the call recorded still follows where it started (gh#1265).
#[test]
fn a_commit_whose_reflog_git_shortened_in_the_same_call_is_reviewed() {
    for keep in [0, 1] {
        let world = hook::world::World::new();
        let work = world.path(Repo::A);
        let session = Session::new(&world, "s1");
        for step in 1..=3 {
            pending_edit(&world, Repo::A, step);
            world.git(&work, &["commit", "-q", "-am", "earlier"]);
        }
        pending_edit(&world, Repo::A, 4);
        let commit = Call::new("t1", &work, "git commit -q -am bump && git gc -q");
        session.pre(&commit);
        world.git(&work, &["commit", "-q", "-am", "bump"]);
        let log = work.join(".git/logs/HEAD");
        let text = std::fs::read_to_string(&log).expect("HARNESS: read");
        let lines: Vec<&str> = text.lines().collect();
        let kept = lines[lines.len() - 1 - keep..].join("\n");
        std::fs::write(&log, format!("{kept}\n")).expect("HARNESS: write");
        let printed = session.post(&commit, "");
        assert!(printed.contains("caller.py::charge"), "{keep}: {printed}");
        let pushed = session.line(&Call::new("t2", &work, "git push -q origin HEAD:main"));
        assert!(pushed.contains("publishes 3 commit(s)"), "{keep}: {pushed}");
    }
}

/// A call that commits in another work tree is not answered with what a call
/// of the same session lands where it started (gh#926).
#[test]
fn a_call_is_not_headed_by_what_another_lands_where_it_started() {
    for other_answers_first in [true, false] {
        let world = hook::world::World::new();
        let home = world.path(Repo::A);
        let tree = world.root().join("tree");
        let at = tree.to_string_lossy();
        world.git(&home, &["worktree", "add", "-q", "-b", "side", &at, "main"]);
        std::fs::write(tree.join("tracked.py"), "def total(items):\n    return 7\n")
            .expect("HARNESS: write");
        let session = Session::new(&world, "s1");
        let line = format!("cd '{at}' && git commit -q -am bump");
        let commit = Call::new("t1", &home, &line).by("agent-1");
        let pick = Call::new("t2", &home, "git cherry-pick topic").by("agent-2");
        session.pre(&commit);
        session.pre(&pick);
        world.git(&home, &["cherry-pick", "topic"]);
        let picked = world.git(&home, &["rev-parse", "HEAD"]);
        world.git(&tree, &["commit", "-q", "-am", "bump"]);
        if other_answers_first {
            let printed = session.post(&pick, "");
            assert!(printed.contains(&picked), "{printed}");
        }
        let printed = session.post(&commit, "");
        assert!(printed.contains("caller.py::charge"), "{printed}");
        assert!(!printed.contains(&picked), "{printed}");
        assert!(!printed.contains("did not review"), "{printed}");
    }
}

/// A resumed session goes on under a new id, which the transcript it left
/// names: what it committed before is its own at the next push (gh#1226).
#[test]
fn a_push_after_a_resume_names_no_commit_the_session_made_before_it() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    pending_edit(&world, Repo::A, 1);
    let commit = Call::new("t1", &work, "git commit -q -am bump");
    let printed = Session::new(&world, "s1").line(&commit);
    assert!(printed.contains("caller.py::charge"), "{printed}");
    for (from, to) in [("s1", "s2"), ("s2", "s3")] {
        let ended = serde_json::json!({
            "type": "continued-in", "sessionId": from, "continuedInSessionId": to,
        });
        std::fs::write(
            world.root().join(format!("{from}.jsonl")),
            format!("{ended}\n{{}}\n"),
        )
        .expect("HARNESS: write");
    }
    let push = "git push -q origin HEAD:main";
    for (session, foreign) in [("other", true), ("s3", false)] {
        let printed = Session::new(&world, session).line(&Call::new("t2", &work, push));
        assert!(printed.contains("diffctx"), "{session}: {printed}");
        assert_eq!(
            printed.contains("did not make"),
            foreign,
            "{session}: {printed}"
        );
        world.git(&work, &["push", "-q", "-f", "origin", "main~1:main"]);
    }
}

/// A work tree the line creates and enters is named by it: what it records
/// there is the call's (gh#920).
#[test]
fn a_work_tree_the_line_creates_and_enters_is_reviewed() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let created = world.root().join("created-tree");
    let command = format!(
        "git worktree add -q -b created '{p}' main && cd '{p}' && git cherry-pick topic",
        p = created.display()
    );
    let printed = Session::new(&world, "s1").line(&Call::new("t1", &work, &command));
    let head = world.git(&created, &["rev-parse", "HEAD"]);
    assert!(printed.contains(&head), "{printed}");
}

/// A call the hook recorded before it ran is never logged `no-trigger` after
/// it: the log says nothing landed (gh#925, fj#299).
#[test]
fn a_recorded_call_that_landed_nothing_is_not_logged_as_no_trigger() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let printed = Session::new(&world, "s1").line(&Call::new("t1", &work, "env true"));
    assert_eq!(printed, "");
    let log = std::fs::read_to_string(world.cache().join("diffctx").join("hook-runs.log"))
        .expect("HARNESS: the hook's log");
    let post = log
        .lines()
        .rfind(|l| l.contains(" PostToolUse "))
        .expect("HARNESS: no post");
    assert!(post.contains(" nothing-landed "), "{log}");
}

/// The note that a repository only the shell could name was not analysed is
/// said once per repository per session, not on every call (gh#1012, fj#319).
#[test]
fn the_note_about_a_repository_only_the_shell_names_is_said_once() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let command = "for d in .; do cd \"$d\" && git commit -q --dry-run; done";
    let first = Session::new(&world, "s1").line(&Call::new("t1", &work, command));
    assert!(first.contains("did not analyse"), "{first}");
    let again = Session::new(&world, "s1").line(&Call::new("t2", &work, command));
    assert!(!again.contains("did not analyse"), "{again}");
    let other = Session::new(&world, "s2").line(&Call::new("t3", &work, command));
    assert!(other.contains("did not analyse"), "{other}");
}

/// A script the call starts from another directory commits in a repository
/// that no cwd, no `cd`, no `-C` and no `--git-dir` names, and that no earlier
/// call of the session saw: git has no record of it that the hook can open,
/// and nothing says so. The one baseline entry left.
#[test]
fn red_a_script_commits_in_a_repository_the_call_does_not_name() {
    family(
        "scripts_elsewhere",
        Expect::Red {
            tag: "[landed]",
            issue: "fj#127",
        },
        &scripts_elsewhere(),
    );
}

/// A commit in a repository the call does not start in, however the line
/// names it (`cd`, `-C`, a subshell, a variable, `--git-dir`, `GIT_DIR`, a
/// loop): reviewed where it is named, or, when only the shell could name the
/// directory (the loop), said in one line not to be analysed (fj#127).
#[test]
fn a_commit_in_a_repository_the_call_does_not_start_in_is_reviewed_or_reported() {
    let elsewhere = prop_oneof![
        hook::strategies::commit_forms().prop_map(|mut line| {
            line.parts.truncate(1);
            away(line)
        }),
        hook::strategies::git_dir_elsewhere(),
        Just(Line::new(
            Cwd::Neutral,
            vec![Part::new(Repo::A, Reach::Here, Op::LoopBoth)],
            vec![Join::And],
        )),
    ]
    .boxed();
    family("elsewhere", Expect::Green, &elsewhere);
}

fn wrappers() -> BoxedStrategy<Wrapper> {
    prop_oneof![Just(Wrapper::Bash), Just(Wrapper::Exec)].boxed()
}

fn repos() -> BoxedStrategy<Repo> {
    prop_oneof![Just(Repo::A), Just(Repo::B)].boxed()
}

fn script_line(cwd: Cwd, repo: Repo, wrapper: Wrapper) -> Line {
    Line::new(
        cwd,
        vec![Part::new(repo, Reach::Here, Op::Script(wrapper))],
        vec![Join::And],
    )
}

fn scripts_here() -> BoxedStrategy<Line> {
    (repos(), wrappers())
        .prop_map(|(repo, wrapper)| script_line(Cwd::In(repo), repo, wrapper))
        .boxed()
}

fn scripts_elsewhere() -> BoxedStrategy<Line> {
    (repos(), wrappers(), any::<bool>())
        .prop_map(|(repo, wrapper, neutral)| {
            let other = if repo == Repo::A { Repo::B } else { Repo::A };
            let cwd = if neutral {
                Cwd::Neutral
            } else {
                Cwd::In(other)
            };
            script_line(cwd, repo, wrapper)
        })
        .boxed()
}

// ---- every git call of a review, failed in turn (arch migration, phase 1) ----

/// What the agent does before the hook is asked to review it.
#[derive(Clone, Copy, Debug)]
enum Scenario {
    /// A staged change, committed: `PreToolUse`, the commit, `PostToolUse`.
    Commit,
    /// A commit made earlier, pushed: `PreToolUse`, the push, `PostToolUse`.
    Push,
    /// A pending change the agent looks at with `git diff`: `PostToolUse`.
    Inspect,
}

/// The two events of a line, as the hook is driven with them.
const PRE: usize = 0;
const POST: usize = 1;

fn real_git() -> String {
    let out = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("HARNESS: locate git");
    String::from_utf8(out.stdout)
        .expect("HARNESS: git path")
        .trim()
        .to_string()
}

fn line_payload(
    world: &hook::world::World,
    kind: &str,
    cwd: &std::path::Path,
    command: &str,
) -> String {
    let mut payload = serde_json::json!({
        "session_id": "prop-session",
        "transcript_path": world.root().join("transcript.jsonl"),
        "cwd": cwd,
        "permission_mode": "default",
        "hook_event_name": kind,
        "tool_name": "Bash",
        "tool_input": { "command": command, "description": "property case" },
        "tool_use_id": "toolu_1",
    });
    if kind == "PostToolUse" {
        payload["tool_response"] = serde_json::json!({ "stdout": "", "stderr": "", "interrupted": false, "isImage": false });
    }
    payload.to_string()
}

/// One hook event with the n-th git call it makes failing (`fail` none: a
/// clean run), and what it printed for the agent. The count of the calls it
/// made comes with it.
fn event_with_failing_git(
    world: &hook::world::World,
    event: &str,
    cwd: &std::path::Path,
    stdin: &str,
    fail: Option<usize>,
) -> (String, usize) {
    use std::io::Write as _;
    use std::process::Stdio;
    let bin = world.root().join("bin");
    std::fs::create_dir_all(&bin).expect("HARNESS: mkdir");
    let shim = bin.join("git");
    if !shim.exists() {
        fake_git::install(&shim, fake_git::FAKE_GIT);
    }
    let slots = world.root().join(format!("slots-{event}"));
    std::fs::create_dir_all(&slots).expect("HARNESS: mkdir");
    std::fs::write(slots.join("next"), "0\n").expect("HARNESS: write");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut command = world.command(hook::drive::hook_bin());
    command
        .args(["hook", event])
        .current_dir(cwd)
        .env("PATH", path)
        .env("REAL_GIT", real_git())
        .env("FAKE_GIT_MODE", "none")
        // Past any run under load: the sweep decides on what each failed git
        // call leaves, never on the hook's wall-clock ceiling.
        .env("DIFFCTX_TEST_HOOK_CEILING_SECS", "86400")
        .env("FAKE_GIT_CALLS", world.root().join("calls"))
        .env("FAKE_GIT_PIDS", world.root().join("pids"))
        .env("FAKE_GIT_SLOTS", &slots)
        .env(
            "FAKE_GIT_FAIL_INDEX",
            fail.map_or_else(|| "none".to_string(), |n| n.to_string()),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("HARNESS: spawn the hook");
    child
        .stdin
        .take()
        .expect("HARNESS: hook stdin")
        .write_all(stdin.as_bytes())
        .expect("HARNESS: feed the hook");
    let out = child
        .wait_with_output()
        .expect("HARNESS: wait for the hook");
    let doc: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
    let printed = ["additionalContext", "permissionDecisionReason"]
        .iter()
        .filter_map(|key| doc["hookSpecificOutput"][*key].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let calls = std::fs::read_to_string(slots.join("calls"))
        .unwrap_or_default()
        .lines()
        .count();
    (printed, calls)
}

/// The scenario in a fresh world, with the `n`-th git call of one event
/// failing; what the agent was shown, and the git calls each event made.
fn scenario_under(kind: Scenario, struck: Option<(usize, usize)>) -> (String, [usize; 2]) {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    std::fs::write(
        work.join("tracked.py"),
        "def total(items):\n    return sum(items) * 2\n",
    )
    .expect("HARNESS: write");
    let fail = |event: usize| struck.filter(|(at, _)| *at == event).map(|(_, n)| n);
    let mut shown = Vec::new();
    let mut calls = [0usize; 2];
    let mut event =
        |world: &hook::world::World, which: usize, name: &str, line: &str, hook_event: &str| {
            let (printed, made) = event_with_failing_git(
                world,
                name,
                &work,
                &line_payload(world, hook_event, &work, line),
                fail(which),
            );
            shown.push(printed);
            calls[which] = made;
        };
    match kind {
        Scenario::Commit => {
            world.git(&work, &["add", "tracked.py"]);
            event(
                &world,
                PRE,
                "pretooluse",
                "git commit -qm wide",
                "PreToolUse",
            );
            world.git(&work, &["commit", "-q", "-m", "wide"]);
            event(
                &world,
                POST,
                "posttooluse",
                "git commit -qm wide",
                "PostToolUse",
            );
        }
        Scenario::Push => {
            world.git(&work, &["add", "tracked.py"]);
            world.git(&work, &["commit", "-q", "-m", "wide"]);
            event(
                &world,
                PRE,
                "pretooluse",
                "git push -q origin main",
                "PreToolUse",
            );
            world.git(&work, &["push", "-q", "origin", "main"]);
            event(
                &world,
                POST,
                "posttooluse",
                "git push -q origin main",
                "PostToolUse",
            );
        }
        Scenario::Inspect => {
            event(&world, POST, "posttooluse", "git diff", "PostToolUse");
        }
    }
    (shown.join("\n"), calls)
}

/// The reasons of every `(partial: a, b; …)` list in the output, in the order
/// the engine names them.
fn partial_reasons(printed: &str) -> Vec<&str> {
    printed
        .split("(partial: ")
        .skip(1)
        .filter_map(|rest| rest.split([';', ')']).next())
        .flat_map(|list| list.split(',').map(str::trim))
        .collect()
}

// ---- the counts of one block, a change with no code, a long transcript (gh#928, gh#975, fj#342, gh#967) ----

/// What `PostToolUse` printed for the staged change committed with the
/// hook's deadline already past.
fn commit_past_the_deadline(world: &hook::world::World) -> String {
    let work = world.path(Repo::A);
    let run = |event: &str, kind: &str| {
        let payload = commit_payload(world, kind, &work);
        hook_under(world, event, &work, &payload, &Stop::Expired).0
    };
    run("pretooluse", "PreToolUse");
    world.git(&work, &["commit", "-q", "-m", "wide"]);
    run("posttooluse", "PostToolUse")
}

/// A repository that ignores `*.log`, and a commit that stages `file` and
/// force-adds a log: a changed file only `.gitignore` excludes.
fn stage_with_an_ignored_log(world: &hook::world::World, file: &str, text: &str) {
    let work = world.path(Repo::A);
    std::fs::write(work.join(".gitignore"), "*.log\n").expect("HARNESS: write");
    world.git(&work, &["add", ".gitignore"]);
    world.git(&work, &["commit", "-q", "-m", "ignore logs"]);
    std::fs::write(work.join(file), text).expect("HARNESS: write");
    std::fs::write(work.join("debug.log"), "x\n").expect("HARNESS: write");
    world.git(&work, &["add", file]);
    world.git(&work, &["add", "-f", "debug.log"]);
}

/// The number in front of each "changed file(s)" of a block.
fn changed_file_counts(printed: &str) -> Vec<usize> {
    printed
        .match_indices(" changed file(s)")
        .filter_map(|(at, _)| {
            let digits: String = printed[..at]
                .chars()
                .rev()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.chars().rev().collect::<String>().parse().ok()
        })
        .collect()
}

/// gh#928: the header, the partial-run sentence and the list of files a
/// stopped review names count one set of changed files.
#[test]
fn a_block_counts_the_changed_files_once() {
    let world = hook::world::World::new();
    stage_with_an_ignored_log(
        &world,
        "tracked.py",
        "def total(items):\n    return sum(items) * 2\n",
    );
    let printed = commit_past_the_deadline(&world);
    let counts = changed_file_counts(&printed);
    assert!(counts.len() >= 2, "header and body both count:\n{printed}");
    assert!(
        counts.iter().all(|n| *n == counts[0]),
        "{counts:?}:\n{printed}"
    );
}

/// gh#975: a change that has no code for the engine to read, prose or a
/// binary file, with a file only `.gitignore` excludes beside it, is answered
/// at once: no deadline reaches it.
#[test]
fn a_change_with_no_code_is_answered_at_once() {
    for (file, text) in [("README.md", "# a\n\nmore\n"), ("logo.png", "\u{89}PNG\n")] {
        let world = hook::world::World::new();
        stage_with_an_ignored_log(&world, file, text);
        let printed = commit_past_the_deadline(&world);
        assert!(
            printed.contains("reaches nothing outside the diff"),
            "{file}: {printed}"
        );
        assert!(!printed.contains("partial"), "{file}: {printed}");
    }
}

/// fj#342: a change of prose that a config and a script name by path is not
/// "reaches nothing": the block lists the path references the CLI lists.
#[test]
fn prose_named_by_path_is_listed_not_called_unreached() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    std::fs::create_dir_all(work.join("docs")).expect("HARNESS: mkdir");
    std::fs::write(work.join("docs/a.md"), "# a\n").expect("HARNESS: write");
    std::fs::write(
        work.join("docs/kustomization.yaml"),
        "resources:\n  - docs/a.md\n",
    )
    .expect("HARNESS: write");
    std::fs::write(
        work.join("check.py"),
        "def run():\n    return open('docs/a.md').read()\n",
    )
    .expect("HARNESS: write");
    world.git(&work, &["add", "docs", "check.py"]);
    world.git(&work, &["commit", "-q", "-m", "docs"]);
    std::fs::write(work.join("docs/a.md"), "# a\n\nmore\n").expect("HARNESS: write");
    world.git(&work, &["add", "docs/a.md"]);
    let mut shown = Vec::new();
    for (name, kind) in [("pretooluse", "PreToolUse"), ("posttooluse", "PostToolUse")] {
        if kind == "PostToolUse" {
            world.git(&work, &["commit", "-q", "-m", "wide"]);
        }
        let payload = line_payload(&world, kind, &work, "git commit -qm wide");
        shown.push(event_with_failing_git(&world, name, &work, &payload, None).0);
    }
    let printed = shown.join("\n");
    assert!(printed.contains("kustomization.yaml"), "{printed}");
    assert!(
        !printed.contains("reaches nothing outside the diff"),
        "{printed}"
    );
}

/// gh#967: a transcript longer than the window read from its end still
/// attributes the edits it ends with to the session.
#[test]
fn a_transcript_past_the_read_window_keeps_the_recent_edits() {
    use std::io::Write as _;
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    std::fs::write(
        work.join("tracked.py"),
        "def total(items):\n    return sum(items) * 2\n",
    )
    .expect("HARNESS: write");
    let transcript = world.root().join("transcript.jsonl");
    let file = std::fs::File::create(&transcript).expect("HARNESS: create");
    file.set_len(300 * 1024 * 1024)
        .expect("HARNESS: a sparse file");
    let edit = serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": [
        {"type": "tool_use", "id": "t1", "name": "Edit", "input": {"file_path": work.join("tracked.py"), "content": "x"}}
    ]}});
    std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .and_then(|mut f| writeln!(f, "\n{edit}"))
        .expect("HARNESS: append");
    let payload = line_payload(&world, "PostToolUse", &work, "git diff");
    let (printed, _) = event_with_failing_git(&world, "posttooluse", &work, &payload, None);
    assert!(printed.contains("charge"), "{printed}");
    assert!(
        !printed.contains("cannot tell this session's edits"),
        "{printed}"
    );
}

#[test]
fn a_stop_is_read_from_anywhere_in_the_partial_list() {
    let honest = "impact for uncommitted changes: 1 changed file(s)\n\
                  (partial: discovery_truncated, deadline, read_failed; callers may be missing)";
    assert_eq!(
        partial_reasons(honest),
        ["discovery_truncated", "deadline", "read_failed"]
    );
    assert!(a_review_or_not_reviewed(honest).is_ok());
    let tail = "(partial: discovery_truncated, read_failed)";
    assert!(a_review_or_not_reviewed(tail).is_ok());
    let unnamed = "(partial: discovery_truncated; callers may be missing)";
    assert!(a_review_or_not_reviewed(unnamed).is_err());
    assert!(a_review_or_not_reviewed("a deadline was mentioned, no list").is_err());
    assert!(a_review_or_not_reviewed("").is_err());
}

#[test]
fn a_hedge_speaks_for_the_ranges_of_its_own_answer_only() {
    const HEDGED: &str = "diffctx reviewed what this push recorded. It covers what changed in this repository during this call.";
    const PLAIN: &str = "diffctx reviewed the commits this pull request proposes.";
    let world = hook::world::World::new();
    let before = world.states();
    let foreign = world.peer_commit(Repo::A);
    let after = world.states();
    let other = &after[&Repo::B].head;
    let verdict = |of_foreign: &str, of_other: &str| {
        let printed = format!(
            "{of_other}\ndiffctx impact for {other}..{other}: 0 changed file(s)\n\
             {of_foreign}\ndiffctx impact for {}..{foreign}: 1 changed file(s)",
            before[&Repo::A].head
        );
        let doc = serde_json::json!({"hookSpecificOutput": {"additionalContext": printed}});
        hook::judge::judge(
            &world,
            &hook::drive::Driven {
                shell: "bash".to_string(),
                command: String::new(),
                before: before.clone(),
                after: after.clone(),
                peer_commits: [(Repo::A, [foreign.clone()].into())].into(),
                runs: vec![hook::drive::HookRun {
                    event: "PostToolUse",
                    code: Some(0),
                    stdout: doc.to_string(),
                }],
                log: String::new(),
            },
        )
    };
    let wrong = verdict(PLAIN, HEDGED).expect_err("the hedge is the other range's");
    assert!(wrong.starts_with("[own]"), "{wrong}");
    assert_eq!(verdict(HEDGED, PLAIN), Ok(()));
}

/// What the agent was shown is a review of the change, or says in words that
/// there was none. Never nothing, and never that the change reaches nothing
/// or touches no file.
fn a_review_or_not_reviewed(printed: &str) -> Result<(), String> {
    if printed.trim().is_empty() {
        return Err("[silent] nothing was printed".to_string());
    }
    for clean in ["reaches nothing outside the diff", "changes no file"] {
        if printed.contains(clean) {
            return Err(format!("[clean] the output says `{clean}`:\n{printed}"));
        }
    }
    let said = ["did not review", "did not analyse"]
        .iter()
        .any(|words| printed.contains(words))
        || partial_reasons(printed)
            .iter()
            .any(|reason| matches!(*reason, "read_failed" | "deadline"));
    if !said && !printed.contains("charge") {
        return Err(format!(
            "[unnamed] neither the review's callers nor a reason were printed:\n{printed}"
        ));
    }
    Ok(())
}

/// Each git call the hook makes for the scenario, failed in turn.
fn git_failure_sweep(kind: Scenario) {
    let (clean, calls) = scenario_under(kind, None);
    assert!(
        clean.contains("charge"),
        "{kind:?}: the clean run is not a review, so the sweep measures nothing:\n{clean}"
    );
    assert!(
        calls.iter().sum::<usize>() > 0,
        "{kind:?}: the shim saw no git call"
    );
    let struck: Vec<(usize, usize)> = [PRE, POST]
        .into_iter()
        .flat_map(|event| (0..calls[event]).map(move |n| (event, n)))
        .collect();
    let width = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 6));
    let mut broken = Vec::new();
    for batch in struck.chunks(width) {
        let verdicts: Vec<Result<(), String>> = std::thread::scope(|scope| {
            let runs: Vec<_> = batch
                .iter()
                .map(|at| {
                    let at = *at;
                    scope.spawn(move || {
                        let (printed, _) = scenario_under(kind, Some(at));
                        a_review_or_not_reviewed(&printed)
                    })
                })
                .collect();
            runs.into_iter()
                .map(|run| run.join().expect("a sweep run"))
                .collect()
        });
        for (at, verdict) in batch.iter().zip(verdicts) {
            if let Err(why) = verdict {
                let event = if at.0 == PRE {
                    "PreToolUse"
                } else {
                    "PostToolUse"
                };
                broken.push(format!("git call {} of {event}: {why}", at.1));
            }
        }
    }
    assert!(
        broken.is_empty(),
        "{kind:?}: {} of {} failed git calls left an output that is neither a review nor `not reviewed`\n{}",
        broken.len(),
        struck.len(),
        broken.join("\n")
    );
}

#[test]
fn a_commit_whose_every_git_call_fails_in_turn_is_reviewed_or_not_reviewed() {
    git_failure_sweep(Scenario::Commit);
}

#[test]
fn a_push_whose_every_git_call_fails_in_turn_is_reviewed_or_not_reviewed() {
    git_failure_sweep(Scenario::Push);
}

#[test]
fn an_inspection_whose_every_git_call_fails_in_turn_is_reviewed_or_not_reviewed() {
    git_failure_sweep(Scenario::Inspect);
}

/// gh#949: a review the engine could not finish for a git call that failed
/// names that call: some call of the commit's review, failed in turn, is
/// reported with git's own line and its exit status.
#[test]
fn a_failed_git_call_of_the_review_is_named() {
    let (_, calls) = scenario_under(Scenario::Commit, None);
    let named = (0..calls[POST]).any(|n| {
        let (printed, _) = scenario_under(Scenario::Commit, Some((POST, n)));
        printed.contains("fatal: simulated failure of the call (git exit 128)")
    });
    assert!(named, "no failed git call of the review was named");
}

/// gh#949: a git call that fails before the engine runs (the hook's own reads
/// of refs, reflogs and the index, in either event) is named as well: no
/// answer says git refused a read without saying which and why.
#[test]
fn a_git_read_refused_before_the_review_is_named_too() {
    const REFUSALS: [&str; 2] = [
        "git refused a read the review needs (exit 3 on the command line)",
        "git refused a read of the repository (its refs, reflogs or changed files)",
    ];
    let (_, calls) = scenario_under(Scenario::Commit, None);
    let mut refused = 0;
    for event in [PRE, POST] {
        for n in 0..calls[event] {
            let (printed, _) = scenario_under(Scenario::Commit, Some((event, n)));
            for refusal in REFUSALS {
                if let Some((_, after)) = printed.split_once(refusal) {
                    refused += 1;
                    assert!(
                        after.starts_with(": "),
                        "git call {n} of event {event} was refused with no cause named: {printed}"
                    );
                }
            }
        }
    }
    assert!(refused > 0, "no refused git call was answered at all");
}

/// fj#367: what a search the hook cannot help leaves in a world with a
/// pending change: what the agent was shown, the git calls the hook made and
/// the last row of its log. The search runs for real, as Claude Code hands
/// its output to the hook.
fn searched_for_nothing(
    world: &hook::world::World,
    cwd: &std::path::Path,
    query: &str,
) -> (String, String, String) {
    let ran = world
        .command("sh")
        .args(["-c", query])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("HARNESS: run the search");
    let mut payload: serde_json::Value =
        serde_json::from_str(&line_payload(world, "PostToolUse", cwd, query))
            .expect("HARNESS: payload");
    payload["tool_response"] =
        serde_json::json!({ "stdout": String::from_utf8_lossy(&ran.stdout), "stderr": "" });
    std::fs::remove_dir_all(world.root().join("slots-posttooluse")).ok();
    let (printed, _) =
        event_with_failing_git(world, "posttooluse", cwd, &payload.to_string(), None);
    let calls = std::fs::read_to_string(world.root().join("slots-posttooluse").join("calls"))
        .unwrap_or_default();
    let log = std::fs::read_to_string(world.cache().join("diffctx").join("hook-runs.log"))
        .unwrap_or_default();
    (printed, calls, log.lines().last().unwrap_or("").to_string())
}

/// A search that no pending change could answer costs a log row and nothing
/// else: the hook builds no snapshot of the tree (`check-ignore` is its
/// admission) and an inverted search starts no git at all. `charge` is
/// defined in `caller.py`, which the pending edit leaves alone; the two files
/// of `notes/` only spell it in a comment.
#[test]
fn a_search_the_hook_cannot_help_spawns_no_git_and_builds_no_snapshot() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    std::fs::write(
        work.join("tracked.py"),
        "def total(items):\n    return sum(items) * 2\n",
    )
    .expect("HARNESS: write");
    std::fs::create_dir_all(work.join("notes")).expect("HARNESS: mkdir");
    std::fs::write(work.join("notes/a.py"), "# charge the cart nightly\n").expect("HARNESS: write");
    std::fs::write(work.join("notes/b.py"), "# call charge( again at noon\n")
        .expect("HARNESS: write");
    world.git(&work, &["add", "notes"]);
    world.git(&work, &["commit", "-q", "-m", "notes"]);
    let searches = [
        ("grep -rhn charge notes", "out-of-scope", false),
        ("grep -rhn 'charge(' notes", "out-of-scope", false),
        ("grep -vn charge notes/a.py", "not-a-lookup", true),
    ];
    let mut broken = Vec::new();
    for (query, label, starts_no_git) in searches {
        let (printed, calls, log) = searched_for_nothing(&world, &work, query);
        if !printed.is_empty() {
            broken.push(format!("`{query}` was answered:\n{printed}"));
        }
        if !log.contains(&format!(" {label} ")) {
            broken.push(format!("`{query}` is not `{label}`: {log}"));
        }
        if calls.contains("check-ignore") {
            broken.push(format!("`{query}` built a snapshot:\n{calls}"));
        }
        if starts_no_git && !calls.is_empty() {
            broken.push(format!("`{query}` started git:\n{calls}"));
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// A group of alternatives inside a longer pattern searches a shape of text:
/// none of its branches is a name, so the value-collecting greps that spell
/// `ns` or `namespace` get no who-calls block, while a group that is the
/// whole pattern still names its branches (fj#372).
#[test]
fn a_grouped_alternation_inside_a_longer_pattern_is_no_symbol_lookup() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    std::fs::write(
        work.join("tracked.py"),
        "def ns(items):\n    return sum(items) * 2\n",
    )
    .expect("HARNESS: write");
    std::fs::create_dir_all(work.join("notes")).expect("HARNESS: mkdir");
    std::fs::write(work.join("notes/c.sh"), "ns=prod\nnamespace: staging\n")
        .expect("HARNESS: write");
    world.git(&work, &["add", "notes"]);
    world.git(&work, &["commit", "-q", "-m", "notes"]);
    let mut broken = Vec::new();
    for query in [
        "grep -rhoE '(namespace|ns)[:=] ?[a-z0-9-]+' notes",
        "grep -rhoE '(namespace|ns)=[a-z]+' notes",
        r"grep -rho '\(namespace\|ns\)[:=] *[a-z0-9-]*' notes",
    ] {
        let (printed, _, log) = searched_for_nothing(&world, &work, query);
        if !printed.is_empty() {
            broken.push(format!("`{query}` was answered:\n{printed}"));
        }
        if !log.contains(" no-symbol ") {
            broken.push(format!("`{query}` is not `no-symbol`: {log}"));
        }
    }
    for query in [
        "grep -rhnE '(ns|subns)' tracked.py",
        r"grep -rhnE '\b(ns|subns)\b' tracked.py",
        "grep -rhnE 'def (ns|subns)' tracked.py",
        r"grep -rhn 'ns\|subns' tracked.py",
    ] {
        // An answered name is marked seen for the session: each query is asked afresh.
        std::fs::remove_dir_all(world.cache().join("diffctx").join("seen")).ok();
        let (printed, _, _) = searched_for_nothing(&world, &work, query);
        if printed.is_empty() {
            broken.push(format!("`{query}` names `ns` and was not answered"));
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// Commits `files` to the repository and clears what the hook has marked
/// seen, so each search after it is asked afresh.
fn committed(world: &hook::world::World, work: &std::path::Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        std::fs::write(work.join(name), text).expect("HARNESS: write");
        world.git(work, &["add", name]);
    }
    world.git(work, &["commit", "-q", "-m", "files"]);
}

fn asked_afresh(world: &hook::world::World) {
    std::fs::remove_dir_all(world.cache().join("diffctx").join("seen")).ok();
}

/// A loop over names the line spells searches for each of them, as `a\|b`
/// does (fj#266, gh#634); one over words only the shell can expand names
/// none (`$(cat names)`).
#[test]
fn a_loop_over_literal_names_answers_each_name() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    committed(
        &world,
        &work,
        &[
            ("refund.py", "def refund(order):\n    return order\n"),
            (
                "orders.py",
                "from refund import refund\n\n\ndef settle(order):\n    return refund(order)\n",
            ),
        ],
    );
    let files = "tracked.py caller.py refund.py orders.py";
    let mut broken = Vec::new();
    for query in [
        format!("for n in total refund; do grep -rn \"def $n\" {files}; done"),
        format!("for n in total refund\ndo\n  grep -rn \"def ${{n}}\" {files}\ndone"),
    ] {
        asked_afresh(&world);
        let (printed, _, _) = searched_for_nothing(&world, &work, &query);
        for name in ["total", "refund"] {
            if !printed.contains(&format!("diffctx on `{name}`")) {
                broken.push(format!("`{query}` did not answer `{name}`:\n{printed}"));
            }
        }
    }
    asked_afresh(&world);
    let query = format!("for n in $(cat names); do grep -rn \"$n\" {files}; done");
    let (printed, _, _) = searched_for_nothing(&world, &work, &query);
    if !printed.is_empty() {
        broken.push(format!("`{query}` was answered:\n{printed}"));
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// A search scoped to paths is answered from the definitions there: the same
/// name edited by the pending change in another file is another symbol, and
/// where the paths define none the answer says so (fj#337).
#[test]
fn a_path_scoped_search_is_answered_from_definitions_in_its_paths() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    std::fs::create_dir_all(work.join("scoped")).expect("HARNESS: mkdir");
    std::fs::create_dir_all(work.join("elsewhere")).expect("HARNESS: mkdir");
    committed(
        &world,
        &work,
        &[
            (
                "elsewhere/engine.py",
                "def convert_track(x):\n    return x\n",
            ),
            ("scoped/handler.py", "def convert_track(x):\n    return x\n"),
            (
                "scoped/run.py",
                "from scoped.handler import convert_track\n\n\ndef run(x):\n    return convert_track(x)\n",
            ),
            ("NOTES", "convert_track is what the engine calls it\n"),
        ],
    );
    std::fs::write(
        work.join("elsewhere/engine.py"),
        "def convert_track(x):\n    return x + 1\n",
    )
    .expect("HARNESS: write");
    let (printed, _, _) =
        searched_for_nothing(&world, &work, "grep -rn 'def convert_track' scoped");
    assert!(
        printed.contains("scoped/handler.py::convert_track"),
        "answered from another file's definition:\n{printed}"
    );
    assert!(
        !printed.contains("edited by the pending change"),
        "{printed}"
    );
    asked_afresh(&world);
    let (printed, _, _) = searched_for_nothing(&world, &work, "grep -n convert_track NOTES");
    assert!(
        printed.contains("`convert_track` has no definition in `NOTES`"),
        "{printed}"
    );
}

/// The block after a search adds what the search could not show: a caller on
/// a line it printed is left out, and a search that printed every caller gets
/// no block (gh#714).
#[test]
fn a_block_after_a_search_adds_only_what_the_search_did_not_print() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    committed(
        &world,
        &work,
        &[
            (
                "panels.py",
                "def watch_panels():\n    return 1\n\n\ndef main():\n    return watch_panels()\n",
            ),
            (
                "use.py",
                "from panels import watch_panels\n\n\ndef start():\n    return watch_panels()\n",
            ),
        ],
    );
    let (printed, _, _) =
        searched_for_nothing(&world, &work, "grep -n watch_panels panels.py tracked.py");
    assert!(printed.contains("use.py::start"), "{printed}");
    assert!(!printed.contains("panels.py::main"), "{printed}");
    assert!(printed.contains("without the 1 caller(s)"), "{printed}");
    asked_afresh(&world);
    let (printed, _, log) =
        searched_for_nothing(&world, &work, "grep -n watch_panels panels.py use.py");
    assert!(printed.is_empty(), "every caller was printed:\n{printed}");
    assert!(log.contains(" empty "), "{log}");
}

/// gh#893, fj#296: the cap never sheds the only definition a lookup names,
/// whether or not it lives in a test file. The search prints only the
/// definition's line, so the callers it resolved are what the answer adds.
#[test]
fn a_lookup_names_its_definition_in_a_test_file_past_the_cap() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    let deep = "tests/integration/billing_reconciliation/adapters/settlement_providers";
    let users = "services/billing_reconciliation/adapters/settlement_consumers";
    for dir in [deep, users] {
        std::fs::create_dir_all(work.join(dir)).expect("HARNESS: mkdir");
    }
    let call = "reconcile_quarterly_settlement_statement";
    let definition = format!("{deep}/quarterly_settlement_reconciliation.py");
    let definition_text = format!("def {call}(statement):\n    return statement\n");
    let module = deep.replace('/', ".");
    let consumers: Vec<(String, String)> = (0..6)
        .map(|i| {
            (
                format!("{users}/settlement_statement_consumer_number_{i}.py"),
                format!(
                    "from {module}.quarterly_settlement_reconciliation import {call}\n\n\ndef consume_settlement_statement_{i}(s):\n    return {call}(s)\n"
                ),
            )
        })
        .collect();
    let init = format!("{deep}/__init__.py");
    let mut files = vec![
        (definition.as_str(), definition_text.as_str()),
        (init.as_str(), ""),
    ];
    files.extend(consumers.iter().map(|(n, t)| (n.as_str(), t.as_str())));
    committed(&world, &work, &files);
    let (printed, _, _) = searched_for_nothing(&world, &work, &format!("grep -rn 'def {call}' ."));
    assert!(
        printed.contains(&format!("{definition}::{call}")),
        "{printed}"
    );
    assert!(
        !printed.contains("changed definition(s) omitted"),
        "{printed}"
    );
}

/// A search of a log, or of a tree of prose and logs, builds no lookup: no
/// file there holds a definition or a call, however many spell the name
/// (gh#860, fj#220).
#[test]
fn a_search_of_logs_and_prose_builds_no_lookup() {
    let world = hook::world::World::new();
    let work = world.path(Repo::A);
    std::fs::create_dir_all(work.join("notes")).expect("HARNESS: mkdir");
    for n in 0..50 {
        std::fs::write(work.join(format!("notes/p{n}.md")), "charge the cart\n")
            .expect("HARNESS: write");
    }
    world.git(&work, &["add", "notes"]);
    committed(&world, &work, &[("notes/run.log", "charge failed\n")]);
    let mut broken = Vec::new();
    for query in ["grep -n charge notes/run.log", "grep -rhn charge notes"] {
        let (printed, calls, log) = searched_for_nothing(&world, &work, query);
        if !printed.is_empty() || !log.contains(" out-of-scope ") {
            broken.push(format!("`{query}` was not out-of-scope: {log}\n{printed}"));
        }
        if calls.contains("check-ignore") {
            broken.push(format!("`{query}` built a snapshot:\n{calls}"));
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}
