// The warm resolver state (`ResolverCache`) must change how long the hook takes and
// nothing it says: the answer of a run that read the state a previous run kept is the
// answer of a run that solved it, byte for byte, whatever happened to the kept
// entries in between. Stream B wires the cache into the hook; until then there is
// no warm run to compare, and each test says so.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx, git, write};

const NOT_WIRED: &str = "the hook does not read the resolver cache yet (stream B wires it)";

fn repo_with_pending_change() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "."]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return sum(i.price for i in items)\n",
    );
    write(
        repo,
        "shop/checkout.py",
        "from shop.pricing import total\n\n\ndef charge(cart):\n    return cart.pay(total(cart.items))\n",
    );
    write(
        repo,
        "tests/test_checkout.py",
        "from shop.checkout import charge\n\n\ndef test_charge_pays_the_total(cart):\n    assert charge(cart) == 30\n",
    );
    commit_all(repo, "initial");
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.19, 2)\n",
    );
    tmp
}

/// What the hook says of `git commit` in `repo`, with `cache` as its cache directory
/// and `env` added.
fn answer(repo: &Path, cache: &Path, env: &[(&str, &str)]) -> String {
    let payload = serde_json::json!({
        "session_id": "warm",
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "cwd": repo.to_string_lossy(),
        "tool_input": {"command": "git commit -am vat"}
    })
    .to_string();
    let mut child = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache)
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .envs(env.iter().copied())
        .args(["hook", "posttooluse"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hook");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    String::from_utf8(out.stdout).unwrap()
}

/// The kept resolver entries under `cache`.
fn kept(cache: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, inside: bool, found: &mut Vec<PathBuf>) {
        let Ok(listing) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in listing.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let named = path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("resolved-v"));
                walk(&path, inside || named, found);
            } else if inside {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    walk(cache, false, &mut found);
    found.sort();
    found
}

#[test]
#[ignore = "the hook does not read the resolver cache yet (stream B wires it)"]
fn a_warm_answer_is_the_cold_answer() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let cold = answer(tmp.path(), cache.path(), &[]);
    assert!(cold.contains("shop/checkout.py::charge"), "{cold}");
    assert!(!kept(cache.path()).is_empty(), "{NOT_WIRED}");
    assert_eq!(answer(tmp.path(), cache.path(), &[]), cold);
}

#[test]
#[ignore = "the hook does not read the resolver cache yet (stream B wires it)"]
fn a_changed_file_is_answered_from_its_new_content() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    answer(repo, cache.path(), &[]);
    assert!(!kept(cache.path()).is_empty(), "{NOT_WIRED}");

    write(
        repo,
        "shop/refund.py",
        "from shop.pricing import total\n\n\ndef refund(cart):\n    return -total(cart.items)\n",
    );
    let warm = answer(repo, cache.path(), &[]);
    let fresh = answer(repo, TempDir::new().unwrap().path(), &[]);
    assert!(warm.contains("shop/refund.py::refund"), "{warm}");
    assert_eq!(warm, fresh);
}

#[test]
#[ignore = "the hook does not read the resolver cache yet (stream B wires it)"]
fn a_run_cut_short_keeps_nothing_and_a_later_one_is_whole() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let cut = [("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", "3")];
    answer(tmp.path(), cache.path(), &cut);
    assert!(kept(cache.path()).is_empty(), "a cut run left an entry");
    let whole = answer(tmp.path(), cache.path(), &[]);
    let fresh = answer(tmp.path(), TempDir::new().unwrap().path(), &[]);
    assert_eq!(whole, fresh);
}

#[test]
#[ignore = "the hook does not read the resolver cache yet (stream B wires it)"]
fn a_damaged_entry_is_answered_as_if_cold() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let cold = answer(tmp.path(), cache.path(), &[]);
    let entries = kept(cache.path());
    assert!(!entries.is_empty(), "{NOT_WIRED}");
    for (n, entry) in entries.iter().enumerate() {
        let mut bytes = std::fs::read(entry).unwrap();
        if n % 2 == 0 {
            let at = bytes.len() / 2;
            bytes[at] ^= 0x55;
        } else {
            bytes.truncate(bytes.len() / 2);
        }
        std::fs::write(entry, bytes).unwrap();
    }
    assert_eq!(answer(tmp.path(), cache.path(), &[]), cold);
}
