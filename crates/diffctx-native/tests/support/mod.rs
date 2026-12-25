//! The binary the suites drive, as `DIFFCTX_NATIVE_BIN` names it or cargo
//! built it, with each run's profile line named after the test that ran it;
//! and the git fixtures they build their repositories with.

// Every suite compiles this module and uses a part of it.
#![allow(dead_code)]

pub(crate) mod answer;
pub(crate) mod classes;
pub(crate) mod fake_git;
pub(crate) mod families;
pub(crate) mod memory;
pub(crate) mod seeds;

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

/// Appends every line in one write: tests append to one report in parallel, and a line
/// written in pieces is cut by another test's.
pub(crate) fn append_lines<L: std::fmt::Display>(
    path: impl AsRef<Path>,
    lines: impl IntoIterator<Item = L>,
) {
    let text: String = lines.into_iter().map(|line| format!("{line}\n")).collect();
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .unwrap_or_else(|e| panic!("append to {}: {e}", path.as_ref().display()));
}

pub(crate) fn diffctx() -> Command {
    let mut cmd = Command::new(
        std::env::var("DIFFCTX_NATIVE_BIN")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_diffctx").to_string()),
    );
    let suite = env!("CARGO_CRATE_NAME");
    let tag = match std::thread::current().name() {
        Some(test) if test != "main" => format!("{suite}::{test}"),
        _ => suite.to_string(),
    };
    cmd.env(diffctx_base::profile::TAG_ENV, tag);
    cmd.env(
        diffctx_snapshot::resource::TEST_HOOK_CEILING_SECS_ENV,
        HOOK_CEILING_NEVER_REACHED,
    );
    cmd
}

/// The hook's wall-clock ceiling in seconds (one day): past any run under load, so a hook
/// test asserts what the hook answers, never how fast (fj#235). A test about the ceiling
/// sets its own after this, and the shipped 30 s stays the hook's own constant.
pub(crate) const HOOK_CEILING_NEVER_REACHED: &str = "86400";

/// A `--timeout` no run reaches, in seconds (ten years): a suite that drives the
/// binary on a generated fixture asserts what it answers, never how fast. The CLI
/// rejects `0` and cannot take `u64::MAX` (its git ceiling adds the value to `now`).
pub(crate) const NO_WALL_DEADLINE: &str = "315360000";

/// [`diffctx`] under no wall-clock deadline: a gate at load measured one run of
/// 30 000 definitions at 300 s against 48 s alone (fj#207). A test that stops a
/// run does it with `DIFFCTX_TEST_DEADLINE_EXPIRED` or `_AFTER_POLLS`.
pub(crate) fn diffctx_unclocked() -> Command {
    let mut cmd = diffctx();
    cmd.args(["--timeout", NO_WALL_DEADLINE]);
    cmd
}

/// The `PATH` that puts [`fake_git::TRANSLATED_GIT`] ahead of the real git.
#[cfg(unix)]
pub(crate) fn path_with_translated_git(dir: &Path) -> std::ffi::OsString {
    use std::os::unix::fs::PermissionsExt as _;
    let real = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("locate git");
    let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
    let bin = dir.join("translated-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let shim = bin.join("git");
    std::fs::write(
        &shim,
        fake_git::TRANSLATED_GIT.replace("\"$REAL_GIT\"", &format!("'{real}'")),
    )
    .unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(paths).unwrap()
}

/// A shell line run in `cwd` the way a test's own git is: a pre-commit hook
/// exports `GIT_INDEX_FILE` and kin, and a line that inherits them writes the
/// hook's repository instead of the temporary one.
pub(crate) fn scrubbed_sh(cwd: &Path, line: &str) -> Command {
    let mut command = Command::new("sh");
    command.current_dir(cwd).args(["-c", line]);
    for name in diffctx_snapshot::snapshot::REPO_LOCATING_ENV {
        command.env_remove(name);
    }
    command
}

pub(crate) fn git(repo: &Path, args: &[&str]) {
    let out = diffctx_snapshot::snapshot::git_command(repo)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

pub(crate) fn init_repo(repo: &Path) {
    git(repo, &["init", "-q", "."]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
}

pub(crate) fn commit_all(repo: &Path, message: &str) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", message]);
}

pub(crate) fn write(repo: &Path, rel: &str, content: &str) {
    let path = repo.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("mkdir");
    }
    std::fs::write(path, content).expect("write");
}

/// A repository at `root` with one commit per non-empty step.
pub(crate) fn fill_steps(root: &Path, steps: &[&[(&str, &str)]]) {
    init_repo(root);
    for (step, files) in steps.iter().filter(|f| !f.is_empty()).enumerate() {
        for (rel, content) in *files {
            write(root, rel, content);
        }
        commit_all(root, &format!("step {step}"));
    }
}

/// A repository at `root` whose last commit applies `change` on top of `base`.
pub(crate) fn fill(root: &Path, base: &[(&str, &str)], change: &[(&str, &str)]) {
    fill_steps(root, &[base, change]);
}

pub(crate) fn repo(base: &[(&str, &str)], change: &[(&str, &str)]) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    fill(tmp.path(), base, change);
    tmp
}

pub(crate) fn repo_steps(steps: &[&[(&str, &str)]]) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    fill_steps(tmp.path(), steps);
    tmp
}

pub(crate) fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// Every caller and stale reference an impact answer claims, sorted.
pub(crate) fn claims(doc: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = doc["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|c| {
            let symbol = c["symbol"].as_str().unwrap_or("").to_string();
            c["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |k| format!("{symbol} <- {}", k["path"].as_str().unwrap_or("")))
        })
        .chain(
            doc["stale"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| format!("stale {}", r["path"].as_str().unwrap_or(""))),
        )
        .collect();
    out.sort();
    out
}

/// The answers of `run(n)` for n = 0, 1, 2, … in order, up to and including
/// the first one `finished` accepts: the #510 sweeps, run a batch of polls at
/// a time. One process at a time, three of them were most of the suite's wall
/// clock. Each run is named after the test that sweeps, as `diffctx()` names
/// its profile line.
pub(crate) fn sweep_polls<T: Send>(
    run: impl Fn(u64) -> T + Sync,
    finished: impl Fn(&T) -> bool,
) -> Vec<(u64, T)> {
    let width = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8)) as u64;
    let test = std::thread::current().name().map(str::to_string);
    let run = &run;
    let mut answers = Vec::new();
    let mut start = 0;
    loop {
        let batch: Vec<(u64, T)> = std::thread::scope(|scope| {
            let runs: Vec<_> = (start..start + width)
                .map(|n| {
                    let mut thread = std::thread::Builder::new();
                    if let Some(name) = &test {
                        thread = thread.name(name.clone());
                    }
                    (
                        n,
                        thread.spawn_scoped(scope, move || run(n)).expect("spawn"),
                    )
                })
                .collect();
            runs.into_iter()
                .map(|(n, handle)| (n, handle.join().expect("sweep run")))
                .collect()
        });
        for (n, answer) in batch {
            let done = finished(&answer);
            answers.push((n, answer));
            if done {
                return answers;
            }
        }
        assert!(start < 5_000, "the run never finished");
        start += width;
    }
}
