// A run killed outright leaves no git child behind on Windows (gh#962, fj#213):
// there is no process group to signal and no watchdog, so every git child is
// put in a job object that Windows closes with the process. A `core.fsmonitor`
// hook that sleeps stalls the first git command to read the index, the run is
// terminated under it, and the sleep, a descendant of that git, must go with it.
// Nothing here reads the clock: a poll is a count of looks.
#![cfg(windows)]

use std::process::{Command, Stdio};
use std::time::Duration;

mod support;
use support::{commit_all, diffctx, init_repo, write};

const LOOKS: usize = 1200;
const PAUSE: Duration = Duration::from_millis(50);

/// The hook's sleep, as the process list shows it. The `#` keeps the arguments
/// git appends out of the sleep's own.
const HOOK: &str = "sleep 3601 #";

/// The pids of the hook's sleeps. The query spells its own pattern with a
/// bracket so that its command line is not a match for itself.
fn hook_sleeps() -> Vec<u32> {
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*sleep 360[1]*' } | ForEach-Object { $_.ProcessId }",
        ])
        .output()
        .expect("list processes");
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter_map(|pid| pid.parse().ok())
        .collect()
}

fn looked_for(mut found: impl FnMut() -> bool) -> bool {
    for _ in 0..LOOKS {
        if found() {
            return true;
        }
        std::thread::sleep(PAUSE);
    }
    found()
}

/// A sleep that outlives the test is killed here, so a regression leaks nothing
/// onto the runner.
struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        for pid in hook_sleeps() {
            let _ = Command::new("taskkill")
                .args(["/F", "/T", "/PID", &pid.to_string()])
                .output();
        }
    }
}

#[test]
fn a_run_killed_outright_leaves_no_git_child() {
    let _cleanup = Cleanup;
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    write(repo, "a.py", "def f():\n    return 1\n");
    commit_all(repo, "base");
    write(repo, "a.py", "def f():\n    return 2\n");
    assert!(
        hook_sleeps().is_empty(),
        "a sleep from another run is on the machine"
    );

    let mut run = diffctx()
        .current_dir(repo)
        .args([
            ".",
            "--diff",
            "HEAD",
            "--mode",
            "impact",
            "-q",
            "--timeout",
            "86400",
        ])
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "core.fsmonitor")
        .env("GIT_CONFIG_VALUE_0", HOOK)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start diffctx");
    assert!(
        looked_for(|| !hook_sleeps().is_empty()),
        "the run never reached the git command the hook stalls: the test measured nothing"
    );

    run.kill().expect("terminate the run");
    run.wait().expect("reap the run");

    assert!(
        looked_for(|| hook_sleeps().is_empty()),
        "a git child the run started is still running: {:?}",
        hook_sleeps()
    );
}
