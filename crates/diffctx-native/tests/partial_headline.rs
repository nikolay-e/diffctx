// A headline with no caller says the run was partial when a limit cost it something: a changed
// file decoded lossily may hold a name the search never saw.

use std::path::Path;

use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx, init_repo, write};

const DIFF: [&str; 4] = ["--diff", "HEAD~1..HEAD", "--mode", "impact"];
const SYMBOL: [&str; 2] = ["--symbol", "beta"];
const LATIN_1: &[u8] = b"\xe9";
const UTF_8: &[u8] = b"\xc3\xa9";

/// Two changed definitions nothing calls, one of them beside an accented comment.
fn uncalled(accent: &[u8]) -> TempDir {
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    let commented = |returned: &str| {
        let body = format!("\ndef beta(x):\n    return {returned}\n");
        [b"# caf", accent, body.as_bytes()].concat()
    };
    write(tmp.path(), "lib.py", "def alpha(x):\n    return x\n");
    std::fs::write(tmp.path().join("latin.py"), commented("x")).unwrap();
    commit_all(tmp.path(), "one");
    write(tmp.path(), "lib.py", "def alpha(x):\n    return x + 1\n");
    std::fs::write(tmp.path().join("latin.py"), commented("x + 2")).unwrap();
    commit_all(tmp.path(), "two");
    tmp
}

fn headline(repo: &Path, asked: &[&str]) -> String {
    let cache = TempDir::new().unwrap();
    let out = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache.path())
        .arg(".")
        .args(asked)
        .args(["-f", "md"])
        .output()
        .expect("spawn diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let markdown = String::from_utf8(out.stdout).unwrap();
    markdown
        .lines()
        .find(|line| line.starts_with("diffctx impact for"))
        .unwrap_or_else(|| panic!("no headline: {markdown}"))
        .to_string()
}

#[test]
fn a_change_with_no_caller_found_in_a_partial_run_says_so() {
    assert_eq!(
        headline(uncalled(LATIN_1).path(), &DIFF),
        "diffctx impact for HEAD~1..HEAD: 2 changed file(s), no caller found outside the diff \
         in a partial run (heuristic model)"
    );
    assert_eq!(
        headline(uncalled(UTF_8).path(), &DIFF),
        "diffctx impact for HEAD~1..HEAD: 2 changed file(s), 0 caller(s) outside the diff \
         (heuristic model)"
    );
}

#[test]
fn a_symbol_with_no_caller_found_in_a_partial_run_says_so() {
    assert_eq!(
        headline(uncalled(LATIN_1).path(), &SYMBOL),
        "diffctx impact for symbol beta: 1 definition(s), no caller found in a partial run \
         (heuristic model)"
    );
    assert_eq!(
        headline(uncalled(UTF_8).path(), &SYMBOL),
        "diffctx impact for symbol beta: 1 definition(s), 0 caller(s) (heuristic model)"
    );
}
