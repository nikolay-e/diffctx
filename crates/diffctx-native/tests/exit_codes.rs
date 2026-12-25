//! Every code in the `Exit codes` list of docs/product/cli.md, asked of the native
//! binary; `tests/test_exit_codes.py` asks the wheel the same rows. 130 has no row:
//! an interrupt has to arrive while the run is working, which only a clock can time.

use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx, git, init_repo, write};

const LAST: &[&str] = &["--diff", "HEAD~1..HEAD"];
const HEAD: &[&str] = &["--diff", "HEAD"];
const SYMBOL: &[&str] = &["--symbol", "price"];

/// directory, arguments, code
const ROWS: &[(&str, &[&str], i32)] = &[
    ("repo", LAST, 0),
    ("deep", LAST, 0),
    ("absent", HEAD, 1),
    ("absent", SYMBOL, 1),
    ("repo", &["--diff", "HEAD", "--bogus"], 2),
    ("repo", &["--diff", ""], 2),
    ("repo", &["--diff", "1.5h"], 2),
    ("repo", &["--diff", "HEAD..--x"], 2),
    ("repo", &["--diff", "nope"], 2),
    ("repo", &["--diff", "nope..HEAD"], 2),
    ("repo", &["--diff", "HEAD~9..HEAD"], 2),
    ("plain", HEAD, 3),
    ("unborn", &["--diff"], 3),
    ("unborn", HEAD, 3),
    ("unborn", LAST, 3),
    ("unborn", &["--diff", "staged"], 4),
    ("first", &["--diff", "staged"], 0),
    ("unborn", &["--diff", "24h"], 3),
    ("unborn", SYMBOL, 3),
    ("shallow", LAST, 3),
    ("shallow", &["--diff", "HEAD~1"], 3),
    ("shallow", &["--diff", "nope..HEAD"], 3),
    ("repo", HEAD, 4),
    ("shallow", HEAD, 4),
];

/// `unborn`: no commit; `first`: no commit yet, one file staged; `repo`: three commits, clean; `shallow` and `deep`: its
/// clones of one and two commits; `plain`: no repository; `absent` is never made.
fn places() -> TempDir {
    let root = TempDir::new().expect("tempdir");
    let at = |name: &str| root.path().join(name);
    for name in ["unborn", "first", "repo", "plain"] {
        std::fs::create_dir(at(name)).expect("mkdir");
    }
    init_repo(&at("unborn"));
    init_repo(&at("first"));
    write(&at("first"), "price.py", "def price(x):\n    return x\n");
    git(&at("first"), &["add", "-A"]);
    init_repo(&at("repo"));
    for factor in 1..=3 {
        let body = format!("def price(x):\n    return x * {factor}\n");
        write(&at("repo"), "price.py", &body);
        commit_all(&at("repo"), "price");
    }
    for (clone, depth) in [("shallow", "1"), ("deep", "2")] {
        git(
            root.path(),
            &["clone", "-q", "--no-local", "--depth", depth, "repo", clone],
        );
    }
    root
}

#[test]
fn a_run_ends_with_the_documented_code() {
    let places = places();
    let wrong: Vec<String> = ROWS
        .iter()
        .filter_map(|&(directory, args, code)| {
            let out = diffctx()
                .current_dir(places.path())
                .arg(directory)
                .args(args)
                .arg("-q")
                .output()
                .expect("run diffctx");
            (out.status.code() != Some(code)).then(|| {
                format!(
                    "{directory} {args:?}: {:?}, not {code}: {}",
                    out.status.code(),
                    String::from_utf8_lossy(&out.stderr)
                )
            })
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_run_that_did_not_stop_exits_124() {
    let places = places();
    let out = diffctx()
        .current_dir(places.path())
        .env("DIFFCTX_TEST_WATCHDOG_GRACE_SECS", "0")
        .arg("repo")
        .args(LAST)
        .arg("-q")
        .output()
        .expect("run diffctx");
    assert_eq!(out.status.code(), Some(124));
}

#[cfg(unix)]
#[test]
fn a_closed_pipe_exits_141() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    let places = places();
    let (reader, writer) = UnixStream::pair().expect("socket pair");
    drop(reader);
    let out = diffctx()
        .current_dir(places.path())
        .arg("repo")
        .args(LAST)
        .arg("-q")
        .stdout(OwnedFd::from(writer))
        .output()
        .expect("run diffctx");
    assert_eq!(out.status.code(), Some(141));
}
