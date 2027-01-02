//! A run that reaches its deadline answers with what it read, says so, and
//! exits 0: never an empty stdout and an error. Nothing here reads the clock —
//! each pass ends on the logical poll count (a stalled git read: `git_faults.rs`).

use std::fmt::Write as _;
use std::path::Path;

use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx_unclocked, init_repo, sweep_polls, write};

/// One function of `runs` formatter-only edits (a trailing comma each, between
/// lines that do not change): `runs` changed runs in one file, one fragment.
fn reformatted_module(runs: usize) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    let module = |comma: &str| {
        let mut body = String::new();
        for i in 0..runs {
            writeln!(body, "    v{i} = g(a, b{comma})\n    w{i} = {i}").expect("string write");
        }
        format!("def run(a, b):\n{body}    return a\n")
    };
    write(repo, "m.py", &module(","));
    commit_all(repo, "base");
    write(repo, "m.py", &module(""));
    commit_all(repo, "format");
    tmp
}

fn answer_with_polls(repo: &Path, polls: u64) -> serde_json::Value {
    let out = diffctx_unclocked()
        .current_dir(repo)
        .env("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", polls.to_string())
        .args(["--diff", "HEAD~1..HEAD", "-f", "json", "-q"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "poll {polls}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json")
}

fn stopped(doc: &serde_json::Value) -> bool {
    doc["coverage"]["limits"].to_string().contains("deadline")
}

fn class_of(doc: &serde_json::Value, path: &str) -> String {
    doc["changes"]
        .as_array()
        .and_then(|all| all.iter().find(|c| c["path"] == path))
        .and_then(|c| c["class"].as_str())
        .unwrap_or("")
        .to_string()
}

/// The layout pass judges a file run by run and polls the run's deadline before
/// each: a deadline that falls inside one file's work stops it there, the runs
/// left are judged by their lines alone, and the file is not called layout. One
/// poll per file let a single huge module run on past any deadline.
#[test]
fn the_layout_pass_polls_the_deadline_for_each_run_of_a_file() {
    const RUNS: usize = 24;
    let tmp = reformatted_module(RUNS);
    let sweep = sweep_polls(|n| answer_with_polls(tmp.path(), n), |doc| !stopped(doc));
    let whole = &sweep.last().expect("a finished run").1;
    assert_eq!(class_of(whole, "m.py"), "layout", "{whole:#}");
    let stopped_inside = sweep
        .iter()
        .filter(|(_, doc)| stopped(doc) && class_of(doc, "m.py") != "layout")
        .count();
    assert!(
        stopped_inside >= RUNS,
        "{stopped_inside} stop points left the file unjudged, one per run is {RUNS}"
    );
}

/// `files` modules of one function each, the function changed in every one: a
/// wide range whose changed definitions are all cores of the impact run.
fn wide_range(files: usize) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    let module = |i: usize, k: usize| format!("def f_{i}(x):\n    return x + {k}\n");
    for i in 0..files {
        write(repo, &format!("pkg/m_{i:03}.py"), &module(i, 1));
    }
    commit_all(repo, "base");
    for i in 0..files {
        write(repo, &format!("pkg/m_{i:03}.py"), &module(i, 2));
    }
    commit_all(repo, "change every module");
    tmp
}

/// The impact answer of a run stopped at poll `polls`, and the profile count
/// `counter` of that run (what its phase had done when it stopped).
fn impact_stopped_at(repo: &Path, polls: u64, counter: &str) -> (serde_json::Value, u64) {
    let dir = TempDir::new().expect("profile dir");
    let profile = dir.path().join("run.jsonl");
    let out = diffctx_unclocked()
        .current_dir(repo)
        .env("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", polls.to_string())
        .env("DIFFCTX_PROFILE", &profile)
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-q"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "poll {polls}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = serde_json::from_slice(&out.stdout).expect("impact JSON");
    let line = std::fs::read_to_string(&profile).expect("a profile line");
    let searched = serde_json::from_str::<serde_json::Value>(line.lines().next().expect("a line"))
        .expect("profile JSON")["counts"][counter]
        .as_u64()
        .unwrap_or(0);
    (doc, searched)
}

/// r3speed-F1: a range of thousands of changed files ended at the CLI watchdog
/// with no answer because the search for the named container of each changed
/// definition read every fragment of the run once per core and polled nothing.
/// One more poll lets one more core be searched, so a deadline that falls inside
/// the phase stops it there and the answer says it is partial.
#[test]
fn a_wide_range_stops_the_container_search_of_its_changed_definitions_at_the_deadline() {
    const FILES: usize = 40;
    let tmp = wide_range(FILES);
    let sweep = sweep_polls(
        |n| impact_stopped_at(tmp.path(), n, "impact.cores_searched"),
        |(doc, _)| !stopped(doc),
    );
    let (_, whole) = &sweep.last().expect("a finished run").1;
    assert!(
        *whole >= FILES as u64,
        "the whole run searched {whole} cores of {FILES} changed files"
    );
    let reads: Vec<u64> = sweep.iter().map(|(_, (_, read))| *read).collect();
    assert!(
        reads.windows(2).all(|w| w[0] <= w[1] && w[1] <= w[0] + 1),
        "a poll let more than one core be searched: {reads:?}"
    );
    let inside = sweep
        .iter()
        .filter(|(_, (doc, read))| stopped(doc) && 0 < *read && read < whole)
        .count();
    assert!(
        inside as u64 >= whole - 1,
        "{inside} stop points fell inside the search of {whole} cores: {reads:?}"
    );
}

/// `files` scripts the runner configuration loads without naming a test, each
/// changed: none holds a test call, so the loop of the test reach reads every one.
fn loaded_by_karma(files: usize) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    write(
        repo,
        "karma.conf.js",
        "module.exports = (config) => config.set({ files: [\"src/**/*.js\"] });\n",
    );
    let module =
        |i: usize, k: usize| format!("export function f_{i}(x) {{\n  return x + {k};\n}}\n");
    for i in 0..files {
        write(repo, &format!("src/pkg/m_{i:03}.js"), &module(i, 1));
    }
    commit_all(repo, "base");
    for i in 0..files {
        write(repo, &format!("src/pkg/m_{i:03}.js"), &module(i, 2));
    }
    commit_all(repo, "change every script");
    tmp
}

/// r3speed-F1, the remainder: the loop of the test reach read and parsed every
/// file a runner configuration loads and polled nothing, so a very wide range
/// ran past the deadline there. One more poll lets one more file be read, so a
/// deadline inside the loop stops it there and the answer says it is partial.
#[test]
fn a_wide_range_stops_reading_the_files_a_runner_configuration_loads_at_the_deadline() {
    const FILES: usize = 40;
    let tmp = loaded_by_karma(FILES);
    let sweep = sweep_polls(
        |n| impact_stopped_at(tmp.path(), n, "impact.tests.loaded_read"),
        |(doc, _)| !stopped(doc),
    );
    let (_, whole) = &sweep.last().expect("a finished run").1;
    assert!(
        *whole >= FILES as u64,
        "the whole run read {whole} loaded files of {FILES} changed scripts"
    );
    let reads: Vec<u64> = sweep.iter().map(|(_, (_, read))| *read).collect();
    assert!(
        reads.windows(2).all(|w| w[0] <= w[1] && w[1] <= w[0] + 1),
        "a poll let more than one file be read: {reads:?}"
    );
    let inside = sweep
        .iter()
        .filter(|(_, (doc, read))| stopped(doc) && 0 < *read && read < whole)
        .count();
    assert!(
        inside as u64 >= whole - 1,
        "{inside} stop points fell inside the reading of {whole} files: {reads:?}"
    );
}

/// r3speed-F1, the remainder: the discovery of related files asked every edge
/// builder to scan the candidates and polled nothing between them, so a very wide
/// range ran past the deadline there. One more poll lets one more builder be
/// asked, so a deadline inside the loop stops it there and the answer says it is
/// partial. Strategies run side by side and each takes polls, so the stop points
/// are counted, not stepped one by one.
#[test]
fn a_wide_range_stops_the_discovery_of_related_files_at_the_deadline() {
    const FILES: usize = 8;
    let tmp = wide_range(FILES);
    let sweep = sweep_polls(
        |n| impact_stopped_at(tmp.path(), n, "discovery.builders"),
        |(doc, _)| !stopped(doc),
    );
    let (_, whole) = &sweep.last().expect("a finished run").1;
    assert!(
        *whole >= 52,
        "the whole run asked {whole} of the 52 builders of edges/*/mod.rs to discover related files"
    );
    let asked: Vec<u64> = sweep.iter().map(|(_, (_, asked))| *asked).collect();
    let inside = sweep
        .iter()
        .filter(|(_, (doc, asked))| stopped(doc) && 0 < *asked && asked < whole)
        .count();
    assert!(
        inside as u64 >= whole / 2,
        "{inside} stop points fell inside the discovery of {whole} builders: {asked:?}"
    );
}
