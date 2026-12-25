//! Searches sent to several `git grep` children at once find what the same
//! searches find one at a time: the needle searches against a plain scan of the
//! files, the pattern searches against a call for each, and a run stopped on its
//! way says so. Every needle list here is longer than one wave of children takes.

use std::cell::Cell;
use std::path::Path;

use diffctx_snapshot::grep::{Grepped, grep_lines_matching, grep_lines_matching_each};
use diffctx_snapshot::resource::RunContext;
use diffctx_snapshot::snapshot::{Row, needle_lines, word_lines};
use diffctx_snapshot::source::Analysis;
use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx_unclocked, init_repo, sweep_polls, write};

/// Four searches at once of 16 KiB of needles each: a longer list takes a
/// second wave.
const ONE_WAVE_BYTES: usize = 4 * 16 * 1024;
const NAMES: usize = 2500;
/// Fixed strings that a regex reads otherwise, found only as they are written.
const AWKWARD: &str = "total.sum(a|b)";
const AWKWARD_LINES: &str =
    "total.sum(a|b)\ntotalXsum(a|b)\ntotal.suma\nxtotal.sum(a|b)\ntotalXsumb\n";

fn name(i: usize) -> String {
    format!("n{i:05}_{}", "q".repeat(52))
}

fn assert_takes_more_than_one_wave(needles: &[String]) {
    let bytes: usize = needles.iter().map(String::len).sum();
    assert!(bytes > ONE_WAVE_BYTES, "{bytes} bytes of needles");
}

fn uses(indices: impl Iterator<Item = usize>) -> String {
    indices.map(|i| format!("use({})\n", name(i))).collect()
}

type Files = Vec<(&'static str, String)>;

/// A repository that spells every seventh name at `HEAD`, others only in the
/// working tree or an untracked file, some in a file the run withholds; and what
/// its two sides hold.
fn repository() -> (TempDir, Files, Files) {
    let dir = TempDir::new().expect("tempdir");
    let repo = dir.path();
    init_repo(repo);
    let near = format!("near x{} {}x\n", name(2100), name(2101));
    let head: Files = vec![
        (".diffctx/ignore", "vault.txt\n".into()),
        ("src/awkward.txt", AWKWARD_LINES.into()),
        (
            "src/committed.txt",
            uses((0..NAMES).step_by(7)) + near.as_str(),
        ),
        ("src/later.txt", "nothing yet\n".into()),
        ("vault.txt", uses([3, 2405].into_iter())),
    ];
    for (path, text) in &head {
        write(repo, path, text);
    }
    commit_all(repo, "one");
    let mut now = head.clone();
    now.retain(|(path, _)| *path != "src/later.txt");
    let later = [
        ("src/later.txt", uses((1..NAMES).step_by(7))),
        ("new/file.txt", uses((2..NAMES).step_by(7))),
    ];
    for (path, text) in &later {
        write(repo, path, text);
    }
    now.extend(later);
    (dir, head, now)
}

/// The first `per_file` lines of each file that `hit` selects, as a search
/// orders them.
fn scan(files: &Files, per_file: usize, hit: impl Fn(&str) -> bool) -> Vec<Row> {
    let mut rows: Vec<Row> = files
        .iter()
        .flat_map(|(path, text)| {
            text.lines()
                .zip(1u32..)
                .filter(|(line, _)| hit(line))
                .take(per_file)
                .map(|(line, no)| (path.to_string(), no, line.to_string()))
        })
        .collect();
    rows.sort_unstable();
    rows
}

#[test]
fn needle_searches_over_several_waves_return_the_rows_of_a_plain_scan() {
    let (dir, head, now) = repository();
    let needles: Vec<String> = (0..NAMES).map(name).collect();
    assert_takes_more_than_one_wave(&needles);
    let holds = |line: &str| needles.iter().any(|n| line.contains(n.as_str()));
    let names: std::collections::HashSet<&str> = needles.iter().map(String::as_str).collect();
    let holds_word = |line: &str| {
        line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| names.contains(word))
    };
    let globs = ["*.txt".to_string()];
    for (rev, files) in [(Some("HEAD"), &head), (None, &now)] {
        let found = needle_lines(dir.path(), &needles, rev, &|| true).expect("search");
        assert_eq!(
            found,
            scan(files, usize::MAX, holds),
            "needle rows at {rev:?}"
        );
        for per_file in [3, NAMES] {
            let found =
                word_lines(dir.path(), &needles, rev, per_file, &globs, &|| true).expect("search");
            assert_eq!(
                found,
                scan(files, per_file, holds_word),
                "whole-word rows at {rev:?}, {per_file} a file"
            );
        }
    }
}

#[test]
fn a_needle_with_regex_characters_in_a_later_wave_finds_what_it_finds_alone() {
    let (dir, _, now) = repository();
    const AT: usize = 1500;
    let mut needles: Vec<String> = (NAMES..NAMES + 2000).map(name).collect();
    needles.insert(AT, AWKWARD.to_string());
    assert_takes_more_than_one_wave(&needles[..AT]);
    let alone = [AWKWARD.to_string()];
    let globs = ["*.txt".to_string()];

    let found = needle_lines(dir.path(), &needles, None, &|| true).expect("search");
    assert_eq!(found, scan(&now, usize::MAX, |line| line.contains(AWKWARD)));
    assert_eq!(
        found,
        needle_lines(dir.path(), &alone, None, &|| true).expect("search")
    );

    let found = word_lines(dir.path(), &needles, None, NAMES, &globs, &|| true).expect("search");
    assert_eq!(found, scan(&now, usize::MAX, |line| line == AWKWARD));
    assert_eq!(
        found,
        word_lines(dir.path(), &alone, None, NAMES, &globs, &|| true).expect("search")
    );
}

/// What a search answered: the rows, and the files it withheld.
fn answered(found: diffctx_snapshot::snapshot::Result<Grepped<Row>>) -> (Vec<Row>, Vec<String>) {
    let found = found.expect("search");
    (found.rows, found.withheld)
}

#[test]
fn pattern_searches_run_together_answer_as_one_call_each_and_stop_at_a_prefix() {
    let (dir, ..) = repository();
    let root: &Path = dir.path();
    let run = RunContext::unbounded();
    let analysis = Analysis::at_working_tree(root, &run).expect("analysis");
    let source = analysis.head();
    let searches: Vec<(String, Vec<&str>)> = [
        ("use[(]n00000_", vec![]),
        ("use[(]n0000", vec!["src"]),
        ("n000[12]", vec![":(exclude)src"]),
        ("n02[0-9]{3}_", vec!["src/later.txt", "new"]),
        ("total[.]sum", vec![]),
        ("n00003_", vec![]),
        ("no_such_line", vec![]),
        ("^near ", vec!["src"]),
        ("n024[0-9]{2}_", vec!["vault.txt"]),
        ("^use[(]n001", vec![":(glob)**/*.txt"]),
    ]
    .map(|(pattern, pathspec)| (pattern.to_string(), pathspec))
    .into();
    for rev in [Some("HEAD"), None] {
        let one_each: Vec<_> = searches
            .iter()
            .map(|(pattern, pathspec)| {
                answered(grep_lines_matching(root, &source, pattern, rev, pathspec))
            })
            .collect();
        assert!(one_each.iter().any(|(rows, _)| !rows.is_empty()));
        assert!(one_each.iter().any(|(_, withheld)| !withheld.is_empty()));
        for allowed in 0..=searches.len() {
            let asked = Cell::new(0);
            let more = || {
                asked.set(asked.get() + 1);
                asked.get() <= allowed
            };
            let together: Vec<_> = grep_lines_matching_each(root, &source, &searches, rev, &more)
                .into_iter()
                .map(answered)
                .collect();
            assert_eq!(
                together,
                one_each[..allowed],
                "{allowed} searches allowed at {rev:?}"
            );
        }
    }
}

const REMOVED: usize = 40;

/// Names long enough that a few of them pass a wave: a run over many short ones
/// has too many points to stop at.
fn removed_name(i: usize) -> String {
    format!("r{i:03}{}", "q".repeat(1800))
}

/// A change that removes every long-named function, one of them still called.
fn removal() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let repo = dir.path();
    init_repo(repo);
    let kept = "def keep(x):\n    return x\n";
    let module: String = (0..REMOVED)
        .map(|i| format!("def {}(x):\n    return x\n\n\n", removed_name(i)))
        .collect();
    let last = removed_name(REMOVED - 1);
    write(repo, "lib.py", &(module + kept));
    write(
        repo,
        "app/use.py",
        &format!("from lib import {last}\n\n\ndef run(x):\n    return {last}(x)\n"),
    );
    commit_all(repo, "base");
    write(repo, "lib.py", kept);
    commit_all(repo, "remove");
    dir
}

fn impact(repo: &Path, polls: Option<u64>) -> serde_json::Value {
    let mut command = diffctx_unclocked();
    if let Some(polls) = polls {
        command.env("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", polls.to_string());
    }
    let out = command
        .current_dir(repo)
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact"])
        .args(["--budget", "1000000", "-f", "json", "-q"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "polls {polls:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("impact JSON")
}

fn stopped(doc: &serde_json::Value) -> bool {
    doc["coverage"]["limits"].to_string().contains("deadline")
}

#[test]
fn a_run_stopped_on_the_way_through_the_waves_never_says_it_is_complete() {
    let removed: Vec<String> = (0..REMOVED).map(removed_name).collect();
    assert_takes_more_than_one_wave(&removed);
    let tmp = removal();
    let whole = impact(tmp.path(), None);
    assert_eq!(whole["coverage"]["scope"]["complete"], true, "{whole:#}");
    assert_eq!(whole["contracts"]["total"], REMOVED, "{whole:#}");
    assert!(whole.to_string().contains("app/use.py"), "{whole:#}");

    let sweep = sweep_polls(|n| impact(tmp.path(), Some(n)), |doc| !stopped(doc));
    let ((_, finished), cut) = sweep.split_last().expect("a finished run");
    assert_eq!(finished, &whole, "a run that did not stop answers whole");
    assert!(!cut.is_empty(), "no poll stopped the run");
    for (n, doc) in cut {
        assert_eq!(
            doc["coverage"]["scope"]["complete"], false,
            "poll {n}: {}",
            doc["coverage"]
        );
    }
}
