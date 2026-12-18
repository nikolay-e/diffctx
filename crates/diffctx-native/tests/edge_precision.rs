//! What each edge category links, scored against the cases' own oracles.
//!
//! Report only: no threshold. For every case under the directories
//! `DIFFCTX_EDGE_PRECISION_CASES` names (comma-separated, relative to
//! `tests/cases/diff`; default `infrastructure/keys`) it builds the graph over
//! the tree after the change and counts, per category, the file pairs with
//! exactly one changed endpoint by what sits at the other end — a required
//! file, a forbidden one, or neither. Run with `-- --nocapture`.

use std::collections::{BTreeMap, BTreeSet};

#[allow(dead_code)]
mod common;
mod key_cases;
mod support;
use key_cases::{Label, Tally, far_end};
use support::memory::final_state_edges;
use support::{NO_WALL_DEADLINE, diffctx, fill_steps};
#[cfg(unix)]
use support::{commit_all, write};
use tempfile::TempDir;

#[test]
fn per_category_edge_precision() {
    let dirs = key_cases::case_dirs("DIFFCTX_EDGE_PRECISION_CASES", &["infrastructure/keys"]);
    let cases = key_cases::load_cases(&dirs);
    assert!(!cases.is_empty(), "no cases under {dirs:?}");

    let mut by_category: BTreeMap<&'static str, Tally> = BTreeMap::new();
    let mut required_total = 0usize;
    let mut reached_by: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut reached_any = 0usize;

    for case in &cases {
        let mut pairs: BTreeMap<(String, String), (&'static str, f64)> = BTreeMap::new();
        for e in final_state_edges(&case.repo) {
            let key = if e.src <= e.dst {
                (e.src.clone(), e.dst.clone())
            } else {
                (e.dst.clone(), e.src.clone())
            };
            let slot = pairs.entry(key).or_insert((e.category, e.weight));
            if e.weight > slot.1 {
                *slot = (e.category, e.weight);
            }
        }

        let required = case.required_files();
        let mut reached: BTreeMap<&'static str, BTreeSet<&str>> = BTreeMap::new();
        let mut per_case: BTreeMap<&'static str, Tally> = BTreeMap::new();
        for ((a, b), (category, _)) in &pairs {
            let Some(far) = far_end(case, a, b) else {
                continue;
            };
            let label = case.label(far);
            by_category.entry(category).or_default().add(label);
            per_case.entry(category).or_default().add(label);
            if label == Label::Right {
                reached.entry(category).or_default().insert(far);
            }
        }

        let hit_any: BTreeSet<&str> = reached.values().flatten().copied().collect();
        required_total += required.len();
        reached_any += hit_any.len();
        for (category, files) in &reached {
            *reached_by.entry(category).or_default() += files.len();
        }
        let summary: Vec<String> = per_case
            .iter()
            .map(|(c, t)| format!("{c} {}/{}/{}", t.right, t.wrong, t.unlabelled))
            .collect();
        println!(
            "case {}: required {} reached {}  [{}]",
            case.name,
            required.len(),
            hit_any.len(),
            summary.join(", ")
        );
    }

    println!("\ncases: {}  (right/wrong/unlabelled)", cases.len());
    for (category, tally) in &by_category {
        println!(
            "  {category:<15} {}  recall {}/{}",
            tally.describe(),
            reached_by.get(category).copied().unwrap_or(0),
            required_total
        );
    }
    println!(
        "  {:<15} required files reached by any category: {reached_any}/{required_total}",
        "all"
    );
    println!(
        "  note: with n of 20-40 links, 0.85 tolerates 3-6 wrong ones; the interval is the power."
    );
}

// The occurrence crate's token store (`diffctx-occurrence/src/tokens.rs`): one
// set per blob under `<cache>/diffctx/facts/tokens/v2`, the whole namespace
// held to 128 MiB by dropping the least recently written sets. Junk planted in
// the namespace is sparse (`set_len`), so a 128 MiB cap costs no disk.

#[cfg(unix)]
const TOKEN_STORE_CAP: u64 = 128 * 1024 * 1024;
const TOTAL_BASE: &str = "def total(a):\n    return a\n";
const TOTAL_CHANGED: &str = "def total(a):\n    return a + 1\n";
const TOTAL_USER: &str = "from lib import total\n\n\ndef main():\n    return total(1)\n";

fn token_store(cache: &std::path::Path) -> std::path::PathBuf {
    cache.join("diffctx/facts/tokens/v2")
}

fn age(path: &std::path::Path, secs: u64) {
    let modified = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(modified))
        .expect("age the file");
}

#[cfg(unix)]
/// A sparse file of `len` bytes in the token store, last written `secs` ago.
fn plant_junk(cache: &std::path::Path, name: &str, len: u64, secs: u64) -> std::path::PathBuf {
    let dir = token_store(cache);
    std::fs::create_dir_all(&dir).expect("store dir");
    let path = dir.join(name);
    std::fs::File::create(&path)
        .and_then(|file| file.set_len(len))
        .expect("sparse junk");
    age(&path, secs);
    path
}

fn impact_json(repo: &std::path::Path, cache: &std::path::Path) -> serde_json::Value {
    let out = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache)
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "--mode",
            "impact",
            "-q",
            "-f",
            "json",
        ])
        .args(["--timeout", NO_WALL_DEADLINE])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("impact JSON")
}

fn token_store_repo(extra: &[(&str, &str)]) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let mut base = vec![("lib.py", TOTAL_BASE), ("use.py", TOTAL_USER)];
    base.extend_from_slice(extra);
    let change = [("lib.py", TOTAL_CHANGED)];
    fill_steps(tmp.path(), &[base.as_slice(), change.as_slice()]);
    tmp
}

/// A symlink no admitted file ends is a listed file nothing was read from: the
/// search for callers of `total` says one file was not read, and a link read
/// as its own target name would be a file read and nothing to say.
#[cfg(unix)]
#[test]
fn a_dangling_symlink_among_the_searched_files_is_a_file_not_read() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fill_steps(
        root,
        &[&[("app/lib.py", TOTAL_BASE), ("app/use.py", TOTAL_USER)]],
    );
    std::os::unix::fs::symlink("nowhere_target", root.join("app/link.py")).expect("symlink");
    commit_all(root, "link");
    write(root, "app/lib.py", TOTAL_CHANGED);
    commit_all(root, "change");
    let doc = impact_json(root, TempDir::new().expect("cache").path());
    let total = doc["definitions"]
        .as_array()
        .and_then(|all| all.iter().find(|d| d["symbol"] == "total"))
        .unwrap_or_else(|| panic!("no definition total: {doc:#}"));
    assert_eq!(
        total["gaps"],
        serde_json::json!([{"kind": "unaccounted", "reason": "not_read", "files": 1}])
    );
}

/// An empty file's set is stored as `0\n` and read back as the empty set: the
/// second run leaves the stored file alone instead of tokenising it again.
#[test]
fn a_stored_empty_token_set_is_read_back_not_written_again() {
    let tmp = token_store_repo(&[("empty.py", "")]);
    let cache = TempDir::new().expect("cache");
    impact_json(tmp.path(), cache.path());
    let stored = token_store(cache.path()).join("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
    assert_eq!(std::fs::read_to_string(&stored).expect("stored set"), "0\n");
    age(&stored, 3600);
    let before = std::fs::metadata(&stored)
        .and_then(|m| m.modified())
        .expect("mtime");
    impact_json(tmp.path(), cache.path());
    let after = std::fs::metadata(&stored)
        .and_then(|m| m.modified())
        .expect("mtime");
    assert_eq!(before, after, "the empty set was written again");
}

/// Junk well under the cap stays: a run that writes its sets does not clear a
/// namespace that is far from full.
#[cfg(unix)]
#[test]
fn a_token_store_far_below_its_cap_keeps_its_old_sets() {
    let tmp = token_store_repo(&[]);
    let cache = TempDir::new().expect("cache");
    let junk = plant_junk(cache.path(), "old-junk", 2 * 1024 * 1024, 2 * 86_400);
    impact_json(tmp.path(), cache.path());
    let stored = std::fs::read_dir(token_store(cache.path()))
        .expect("store")
        .count();
    assert!(
        stored >= 3,
        "the run stored no set beside the junk: {stored}"
    );
    assert!(junk.exists(), "a store at 2 MiB of 128 MiB dropped a set");
}

/// Past the cap the least recently written sets go, down to nine tenths of it,
/// and the newer ones stay.
#[cfg(unix)]
#[test]
fn a_token_store_past_its_cap_drops_the_least_recently_written_set() {
    let tmp = token_store_repo(&[]);
    let cache = TempDir::new().expect("cache");
    let oldest = plant_junk(cache.path(), "junk-oldest", 70 * 1024 * 1024, 2 * 86_400);
    let newer = plant_junk(cache.path(), "junk-newer", 70 * 1024 * 1024, 86_400);
    impact_json(tmp.path(), cache.path());
    assert!(!oldest.exists(), "the oldest set outlived the cap");
    assert!(newer.exists(), "a set was dropped past what the cap needs");
}

/// A set written after the first one counts its own bytes toward the cap: a
/// store 2000 bytes under it takes a 4 KB set and drops the oldest.
#[cfg(unix)]
#[test]
fn a_set_written_into_a_nearly_full_token_store_drops_the_oldest_set() {
    let identifiers: Vec<String> = (0..500).map(|n| format!("name{n:04}")).collect();
    let big = format!("{}\n", identifiers.join("\n"));
    let tmp = token_store_repo(&[("zz_big.py", big.as_str())]);
    let cache = TempDir::new().expect("cache");
    let junk = plant_junk(
        cache.path(),
        "junk-oldest",
        TOKEN_STORE_CAP - 2000,
        2 * 86_400,
    );
    impact_json(tmp.path(), cache.path());
    let stored = token_store(cache.path());
    assert!(
        std::fs::read_dir(&stored)
            .expect("store")
            .flatten()
            .any(|e| e.metadata().is_ok_and(|m| m.len() > 4096)),
        "no set above 4 KB was stored"
    );
    assert!(!junk.exists(), "the oldest set outlived the cap");
}

/// A store 5% under its cap that takes more sets stays under it: the bytes
/// written add to what is held, they do not multiply it.
#[cfg(unix)]
#[test]
fn a_token_store_five_percent_under_its_cap_keeps_its_old_set_through_the_run() {
    let tmp = token_store_repo(&[]);
    let cache = TempDir::new().expect("cache");
    let junk = plant_junk(
        cache.path(),
        "junk-oldest",
        TOKEN_STORE_CAP / 100 * 95,
        2 * 86_400,
    );
    impact_json(tmp.path(), cache.path());
    let stored = std::fs::read_dir(token_store(cache.path()))
        .expect("store")
        .count();
    assert!(
        stored >= 3,
        "the run stored fewer than two sets beside the junk: {stored}"
    );
    assert!(
        junk.exists(),
        "a store under its cap dropped its oldest set"
    );
}

/// Past the cap the oldest sets go until what is left is nine tenths of it, not
/// until it is just under it: 20 + 60 + 60 MiB drops the 20 MiB set (120 MiB is
/// still over 115.2) and then the next one, and keeps the newest.
#[cfg(unix)]
#[test]
fn a_token_store_past_its_cap_is_cut_to_nine_tenths_of_it() {
    let tmp = token_store_repo(&[]);
    let cache = TempDir::new().expect("cache");
    let mib = 1024 * 1024;
    let oldest = plant_junk(cache.path(), "junk-a", 20 * mib, 3 * 86_400);
    let middle = plant_junk(cache.path(), "junk-b", 60 * mib, 2 * 86_400);
    let newest = plant_junk(cache.path(), "junk-c", 60 * mib, 86_400);
    impact_json(tmp.path(), cache.path());
    assert!(!oldest.exists(), "the oldest set outlived the cap");
    assert!(
        !middle.exists(),
        "the cut stopped at the cap instead of nine tenths of it"
    );
    assert!(newest.exists(), "a set was dropped past what the cut needs");
}
