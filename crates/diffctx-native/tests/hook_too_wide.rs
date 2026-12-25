// A range wider than a hook reviews in its time: said unreviewed, with its
// width and the command that answers it, without running the engine on it.

use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx, git, init_repo, write};

/// `plain` one-line source files and `withheld` ones the ignore rules hide,
/// all staged.
fn staged(plain: usize, withheld: usize) -> TempDir {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    init_repo(repo);
    write(repo, ".diffctx/ignore", "private/\n");
    commit_all(repo, "initial");
    for i in 0..plain {
        write(repo, &format!("pkg/m{i}.py"), &format!("v{i} = {i}\n"));
    }
    for i in 0..withheld {
        write(repo, &format!("private/m{i}.py"), &format!("w{i} = {i}\n"));
    }
    git(repo, &["add", "-A"]);
    tmp
}

struct Fired {
    stdout: String,
    log: String,
}

impl Fired {
    fn outcome(&self) -> &str {
        self.log.split(' ').nth(5).unwrap()
    }

    fn context(&self) -> String {
        let doc: serde_json::Value = serde_json::from_str(self.stdout.trim())
            .unwrap_or_else(|_| panic!("no hook JSON: {:?}, log: {}", self.stdout, self.log));
        doc["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

/// One run of the hook on a Bash `command`; `PreToolUse` is the strict gate.
fn fire(repo: &Path, cache: &Path, event: &str, command: &str, env: &[(&str, &str)]) -> Fired {
    let payload = serde_json::json!({
        "session_id": "s1",
        "hook_event_name": event,
        "tool_name": "Bash",
        "cwd": repo.to_string_lossy(),
        "tool_input": {"command": command}
    })
    .to_string();
    let mut hook = diffctx();
    hook.current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache)
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .envs(env.iter().copied())
        .args(["hook", &event.to_lowercase()]);
    if event == "PreToolUse" {
        hook.arg("--gate");
    }
    let mut child = hook
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn hook");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let log = std::fs::read_to_string(cache.join("diffctx").join("hook-runs.log")).unwrap();
    Fired {
        stdout: String::from_utf8(out.stdout).unwrap(),
        log: log.lines().last().unwrap().to_string(),
    }
}

fn assert_too_wide(fired: &Fired) {
    assert_eq!(fired.outcome(), "too-wide", "{}", fired.log);
    assert!(fired.log.contains(" stop=limit "), "{}", fired.log);
}

fn assert_says_unreviewed(context: &str, named: usize) {
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(
        context.contains("it changes more files than a hook reviews in its time"),
        "{context}"
    );
    assert!(
        context.contains(&format!(
            "It changes {named} file(s), none of them reviewed"
        )),
        "{context}"
    );
    assert!(context.contains("--mode impact"), "{context}");
}

#[test]
fn a_commit_too_wide_is_said_unreviewed_in_the_same_words_every_time() {
    let tmp = staged(1001, 0);
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let gate = || fire(repo, cache.path(), "PreToolUse", "git commit -m many", &[]);
    let first = gate();
    assert_too_wide(&first);
    assert_says_unreviewed(&first.context(), 1001);
    for _ in 0..2 {
        let again = gate();
        assert_too_wide(&again);
        assert_eq!(again.context(), first.context());
    }
    git(repo, &["commit", "-q", "-m", "many"]);
    let landed = fire(repo, cache.path(), "PostToolUse", "git commit -m many", &[]);
    assert_too_wide(&landed);
    assert_says_unreviewed(&landed.context(), 1001);
}

#[test]
fn an_inspection_too_wide_stays_silent_and_spends_no_attempt() {
    let tmp = staged(1001, 0);
    let cache = TempDir::new().unwrap();
    for _ in 0..3 {
        let fired = fire(
            tmp.path(),
            cache.path(),
            "PostToolUse",
            "git diff --cached",
            &[],
        );
        assert_eq!(fired.stdout, "", "{}", fired.log);
        assert_too_wide(&fired);
    }
}

#[test]
fn withheld_files_count_toward_the_width() {
    let tmp = staged(999, 2);
    let cache = TempDir::new().unwrap();
    let fired = fire(
        tmp.path(),
        cache.path(),
        "PreToolUse",
        "git commit -m many",
        &[],
    );
    assert_too_wide(&fired);
    let context = fired.context();
    assert_says_unreviewed(&context, 999);
    assert!(
        context.contains("2 more changed file(s) are withheld"),
        "{context}"
    );
}

/// The control: at the bound the engine gets the range, and stops where its
/// spent deadline stops it.
#[test]
fn a_commit_at_the_bound_goes_to_the_engine() {
    let tmp = staged(1000, 0);
    let cache = TempDir::new().unwrap();
    let fired = fire(
        tmp.path(),
        cache.path(),
        "PreToolUse",
        "git commit -m many",
        &[("DIFFCTX_TEST_DEADLINE_EXPIRED", "1")],
    );
    assert_eq!(fired.outcome(), "partial", "{}", fired.log);
    assert!(
        fired.context().contains("1000 changed file(s)"),
        "{}",
        fired.context()
    );
}
