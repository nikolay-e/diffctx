//! A git read that does not answer in time is a deadline, whether the engine
//! or the hook itself made it; `error:git` is left to a read git refused.

#![cfg(unix)]

mod support;

use std::ffi::OsString;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Stdio;

use support::{commit_all, diffctx, init_repo, scrubbed_sh, write};
use tempfile::TempDir;

const LINE: &str = "git commit -qam vat";

/// A `git` that never answers the `$STALL_NTH`th call whose arguments hold
/// `$STALL_MATCH`, and leaves `$STALLED` when it does: the event the run's
/// stall knob waits for. Every other call is the real git.
const STALLING_GIT: &str = r#"#!/bin/sh
case "$*" in
  *"$STALL_MATCH"*)
    n=1
    until mkdir "$SLOTS/$n" 2>/dev/null; do n=$((n + 1)); done
    if [ "$n" = "$STALL_NTH" ]; then
      echo stalled >> "$STALLED"
      exec sleep 60
    fi
    ;;
esac
exec "$REAL_GIT" "$@"
"#;

struct Answer {
    context: String,
    outcome: String,
    stop: String,
}

fn hook(repo: &Path, cache: &Path, event: &str, env: &[(&str, OsString)]) -> String {
    let payload = serde_json::json!({
        "session_id": "s1",
        "hook_event_name": event,
        "tool_name": "Bash",
        "cwd": repo.to_string_lossy(),
        "tool_input": {"command": LINE}
    });
    let mut child = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache)
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .envs(env.iter().map(|(name, value)| (name, value)))
        .args(["hook", &event.to_lowercase()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hook");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("hook");
    String::from_utf8(out.stdout).expect("utf-8")
}

/// The commit the agent ran, answered by its `PostToolUse`; `harm` comes
/// between the two, and `env` reaches only the answering run.
fn committed(repo: &Path, env: &[(&str, OsString)], harm: impl FnOnce(&Path)) -> Answer {
    let cache = TempDir::new().expect("tempdir");
    hook(repo, cache.path(), "PreToolUse", &[]);
    let ran = scrubbed_sh(repo, LINE).status().expect("commit");
    assert!(ran.success(), "{LINE}: {ran}");
    harm(repo);
    let printed = hook(repo, cache.path(), "PostToolUse", env);
    let context = serde_json::from_str::<serde_json::Value>(printed.trim())
        .ok()
        .and_then(|doc| {
            doc["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .map(str::to_string)
        })
        .unwrap_or_default();
    let log = std::fs::read_to_string(cache.path().join("diffctx").join("hook-runs.log"))
        .expect("hook log");
    let fields: Vec<&str> = log.lines().last().expect("a log line").split(' ').collect();
    Answer {
        context,
        outcome: fields[5].to_string(),
        stop: fields[fields.len() - 2]
            .strip_prefix("stop=")
            .expect("the stop column")
            .to_string(),
    }
}

/// A shop whose one function has one caller, and a pending edit of it.
fn pending_change() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    write(
        repo,
        "pyproject.toml",
        "[project]\nname = \"shop\"\nversion = \"0\"\n",
    );
    write(repo, "shop/__init__.py", "");
    write(repo, "shop/pricing.py", "def total(x):\n    return x + 1\n");
    write(
        repo,
        "shop/checkout.py",
        "from shop.pricing import total\n\n\ndef charge(c):\n    return total(c)\n",
    );
    commit_all(repo, "initial");
    write(repo, "shop/pricing.py", "def total(x):\n    return x + 2\n");
    tmp
}

fn oid_of(repo: &Path, revision: &str) -> String {
    let out = diffctx_snapshot::snapshot::git_command(repo)
        .args(["rev-parse", revision])
        .output()
        .expect("rev-parse");
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}

/// The commit reviewed while its `nth` git call holding `read` never answers,
/// or `None` when the run made no such call. `BASE` in `read` is the commit
/// the line was run on.
fn stalled_at(read: &str, nth: usize) -> Option<Answer> {
    let tmp = pending_change();
    let repo = tmp.path();
    let tools = TempDir::new().expect("tempdir");
    let shim = tools.path().join("git");
    std::fs::write(&shim, STALLING_GIT).expect("write shim");
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let slots = tools.path().join("slots");
    std::fs::create_dir(&slots).expect("mkdir");
    let stalled = tools.path().join("stalled");
    let real = scrubbed_sh(repo, "command -v git")
        .output()
        .expect("locate git");
    let real = String::from_utf8(real.stdout).expect("utf-8");
    let mut path = OsString::from(tools.path());
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let env = [
        ("PATH", path),
        ("REAL_GIT", real.trim().into()),
        ("SLOTS", slots.into()),
        (
            "STALL_MATCH",
            read.replace("BASE", &oid_of(repo, "HEAD")).into(),
        ),
        ("STALL_NTH", nth.to_string().into()),
        ("STALLED", stalled.clone().into()),
        ("DIFFCTX_TEST_GIT_STALL_FILE", stalled.clone().into()),
    ];
    let answer = committed(repo, &env, |_| {});
    stalled.exists().then_some(answer)
}

fn assert_out_of_time(answer: &Answer, read: &str) {
    let context = &answer.context;
    assert_eq!(answer.outcome, "error:deadline", "{read}: {context}");
    assert_eq!(answer.stop, "deadline", "{read}: {context}");
    assert!(context.contains("timeout after"), "{read}: {context}");
    assert!(!context.contains("git refused"), "{read}: {context}");
}

#[test]
fn a_read_of_the_hooks_own_that_stalls_is_a_deadline() {
    for read in [
        "~1",
        "diff --raw -z",
        "rev-parse --git-dir",
        "rev-parse --verify --quiet BASE",
    ] {
        let answer = stalled_at(read, 1).unwrap_or_else(|| panic!("{read}: never reached"));
        assert_out_of_time(&answer, read);
        assert!(
            answer.context.contains("git did not answer in time"),
            "{read}: {}",
            answer.context
        );
    }
}

/// Which `cat-file` the answer depends on is the run's own business, so each is
/// stalled in turn: the review is whole without it or it ran out of time, and
/// none may be called a refusal.
#[test]
fn an_engine_read_that_stalls_is_never_a_refusal() {
    let mut cut_short = 0;
    for nth in 1.. {
        let Some(answer) = stalled_at("cat-file --batch", nth) else {
            break;
        };
        let read = format!("cat-file {nth}");
        let context = &answer.context;
        assert!(!context.contains("git refused"), "{read}: {context}");
        match answer.outcome.as_str() {
            "shown" => {
                assert_eq!(answer.stop, "-", "{read}: {context}");
                assert!(
                    context.contains("shop/checkout.py::charge"),
                    "{read}: {context}"
                );
                continue;
            }
            "partial" => assert_eq!(answer.stop, "deadline", "{read}: {context}"),
            _ => assert_out_of_time(&answer, &read),
        }
        cut_short += 1;
    }
    assert!(cut_short > 0, "no stalled read cut the review short");
}

#[test]
fn a_read_git_refuses_stays_a_refusal() {
    let corrupt_index = |repo: &Path| {
        std::fs::write(repo.join(".git/index"), "garbage").expect("corrupt the index");
    };
    let lose_base_tree = |repo: &Path| {
        let tree = oid_of(repo, "HEAD~1^{tree}");
        let (dir, file) = tree.split_at(2);
        std::fs::remove_file(repo.join(".git/objects").join(dir).join(file))
            .expect("remove the base tree");
    };
    let harms: [&dyn Fn(&Path); 2] = [&corrupt_index, &lose_base_tree];
    for harm in harms {
        let tmp = pending_change();
        let answer = committed(tmp.path(), &[], harm);
        let context = &answer.context;
        assert_eq!(answer.outcome, "error:git", "{context}");
        assert_eq!(answer.stop, "-", "{context}");
        assert!(context.contains("git refused a read"), "{context}");
    }
}

#[test]
fn a_review_the_deadline_cut_short_is_partial_not_an_error() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    let module = |n: usize, add: usize| format!("def f{n:02}(x):\n    return x + {add}\n");
    for n in 0..50 {
        write(repo, &format!("pkg/m{n:02}.py"), &module(n, 1));
        write(
            repo,
            &format!("pkg/u{n:02}.py"),
            &format!(
                "from pkg.m{n:02} import f{n:02}\n\n\ndef g{n:02}(x):\n    return f{n:02}(x)\n"
            ),
        );
    }
    commit_all(repo, "initial");
    for n in 0..50 {
        write(repo, &format!("pkg/m{n:02}.py"), &module(n, 2));
    }
    let env = [("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", OsString::from("20"))];
    let answer = committed(repo, &env, |_| {});
    let context = &answer.context;
    assert_eq!(answer.outcome, "partial", "{context}");
    assert_eq!(answer.stop, "deadline", "{context}");
}
