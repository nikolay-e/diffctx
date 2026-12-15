//! A change that adds many definitions is searched for the places that name them
//! (the untraced setup of an impact run): the row loop polls the run's deadline, so
//! a stop falls inside it and the answer says it is partial. Counted in rows read
//! under the logical poll clock, never timed.

use std::fmt::Write as _;
use std::path::Path;

use tempfile::TempDir;

mod support;
use support::{claims, commit_all, diffctx_unclocked, init_repo, sweep_polls, write};

/// The rows the loop takes between two polls (`SCAN_STRIDE` of the snapshot crate).
const STRIDE: u64 = 64;
const FILES: usize = 14;
const PER_FILE: usize = 9;

/// A CI file that names every function twice, then a commit that adds them, in
/// `FILES` new modules.
fn repo_adding_many_definitions() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    let mut ci = String::from("jobs:\n");
    for file in 0..FILES {
        for def in 0..PER_FILE {
            writeln!(ci, "  - run: stage_{file:02}_step_{def}").expect("string write");
            writeln!(ci, "  - name: stage_{file:02}_step_{def}").expect("string write");
        }
    }
    write(repo, "ci/run.yml", &ci);
    write(repo, "README.md", "# stages\n");
    commit_all(repo, "ci");
    for file in 0..FILES {
        let defs: String = (0..PER_FILE)
            .map(|def| format!("def stage_{file:02}_step_{def}(x):\n    return x + {def}\n\n\n"))
            .collect();
        write(repo, &format!("stages/stage_{file:02}.py"), &defs);
    }
    commit_all(repo, "stages");
    tmp
}

fn profiled(repo: &Path, polls: u64, name: &str) -> (serde_json::Value, u64) {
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
    let counted = serde_json::from_str::<serde_json::Value>(line.lines().next().expect("a line"))
        .expect("profile JSON")["counts"][name]
        .as_u64()
        .unwrap_or(0);
    (doc, counted)
}

fn stopped_by_the_deadline(doc: &serde_json::Value) -> bool {
    doc["coverage"]["limits"].to_string().contains("deadline")
}

/// The last poll count that stops the run before the loop reads a row: found by
/// halving, since a run per poll of the whole setup took a CI runner 19 minutes.
fn last_poll_before_the_loop(repo: &Path) -> u64 {
    let reads = |n| profiled(repo, n, "impact.untraced_rows").1 > 0;
    assert!(!reads(0), "a run stopped at once read rows");
    let mut above = 64;
    while !reads(above) {
        assert!(above < 5_000, "no run read a row");
        above *= 2;
    }
    let mut below = 0;
    while above - below > 1 {
        let middle = below.midpoint(above);
        if reads(middle) {
            above = middle;
        } else {
            below = middle;
        }
    }
    below
}

/// S-05: the loop over the rows that name the new definitions polled nothing, so
/// a run stopped before it still read every row. One more poll lets one more
/// stride of rows be read, and a run stopped inside it says so and claims nothing
/// the whole run does not.
#[test]
fn a_stopped_run_reads_one_more_stride_of_untraced_rows_per_poll() {
    let tmp = repo_adding_many_definitions();
    let (whole_doc, whole) = profiled(tmp.path(), u64::MAX, "impact.untraced_rows");
    assert!(
        !stopped_by_the_deadline(&whole_doc) && whole >= 2 * STRIDE,
        "the loop read {whole} rows of the whole run"
    );
    let before = last_poll_before_the_loop(tmp.path());
    let sweep = sweep_polls(
        |n| profiled(tmp.path(), before + n, "impact.untraced_rows"),
        |(_, rows)| *rows == whole,
    );
    let truth = claims(&whole_doc);
    let rows: Vec<u64> = sweep.iter().map(|(_, (_, rows))| *rows).collect();
    assert!(
        rows.windows(2)
            .all(|w| w[0] <= w[1] && w[1] <= w[0] + STRIDE),
        "a poll let more than a stride of rows be read: {rows:?}"
    );
    let inside: Vec<&(u64, (serde_json::Value, u64))> = sweep
        .iter()
        .filter(|(_, (doc, read))| stopped_by_the_deadline(doc) && 0 < *read && *read < whole)
        .collect();
    assert!(
        inside.len() as u64 >= whole / STRIDE - 1,
        "{} of {whole} stop points fell inside the loop: {rows:?}",
        inside.len()
    );
    for (n, (doc, _)) in inside {
        let got = claims(doc);
        assert!(
            got.iter().all(|c| truth.contains(c)),
            "poll {before}+{n}: claims beyond the whole run: {got:?}"
        );
    }
}
