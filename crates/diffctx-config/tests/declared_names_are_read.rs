//! The names the config declares are the names the code and the docs use: an env override or an
//! edge weight nobody reads is a parameter that does not exist, and a sweep or a test named after
//! it passes without it. Read from the source files, so a name changed on one side only is red.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use diffctx_config::config::weights::EDGE_WEIGHTS;
use regex::Regex;

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn extract(text: &str, re: &Regex) -> BTreeSet<String> {
    re.captures_iter(text).map(|c| c[1].to_string()).collect()
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

// Every `DIFFCTX_*` literal read through the `read_env_*` helpers
// defined in `config/env_overrides.rs` -- the actual Group-C operational-parameter
// plumbing, as opposed to the handful of unrelated toggles
// (`DIFFCTX_OBJECTIVE`, `DIFFCTX_MAX_FRAGMENTS`,
// `DIFFCTX_MAX_EDGES_PER_NODE`, `DIFFCTX_NO_COMMIT_SIGNAL`,
// `DIFFCTX_TOKEN_CACHE_*`) that call `std::env::var`/`var_os` directly
// and are explicitly out of scope per parameter-strategy.md's "other
// internal toggles" callout. `env_overrides.rs` is excluded from the scan:
// it defines the generic readers but never hardcodes a `DIFFCTX_*` name.
fn code_literal_set() -> BTreeSet<String> {
    let re = Regex::new(
        r#"read_env_(?:f64|fraction|open_fraction|usize|u32)\(\s*"(DIFFCTX_[A-Z0-9_]+)""#,
    )
    .unwrap();
    let mut files = Vec::new();
    for krate in std::fs::read_dir(crate_root().join(".."))
        .unwrap()
        .flatten()
    {
        collect_rs_files(&krate.path().join("src"), &mut files);
    }
    let mut set = BTreeSet::new();
    for file in files {
        if file.file_name().and_then(|n| n.to_str()) == Some("env_overrides.rs") {
            continue;
        }
        let text =
            std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("reading {file:?}: {e}"));
        set.extend(extract(&text, &re));
    }
    set
}

fn script_param_set() -> BTreeSet<String> {
    let re = Regex::new(r#"\("(DIFFCTX_[A-Z0-9_]+)","#).unwrap();
    let path = crate_root().join("../../scripts/sensitivity_check.py");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path:?}: {e}"));
    extract(&text, &re)
}

// Names in the Tier-3 *table rows* only. Restricting to lines starting
// with `|` excludes the prose blockquote earlier in the same section
// (the "other internal toggles" callout), which names
// `DIFFCTX_OBJECTIVE`/`DIFFCTX_MAX_FRAGMENTS`/`DIFFCTX_NO_COMMIT_SIGNAL`
// in backticks as examples of what is deliberately *not* in the table.
fn documented_tier3_set() -> BTreeSet<String> {
    let re = Regex::new(r"`(DIFFCTX_[A-Z0-9_]+)`").unwrap();
    let path = crate_root().join("../../docs/engineering/parameter-strategy.md");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path:?}: {e}"));
    let start = text
        .find("### Tier 3")
        .expect("parameter-strategy.md must have a '### Tier 3' section header");
    let end = text[start..]
        .find("The Tier-1 pair")
        .map(|i| start + i)
        .unwrap_or(text.len());
    let table_rows: String = text[start..end]
        .lines()
        .filter(|line| line.trim_start().starts_with('|'))
        .collect::<Vec<_>>()
        .join("\n");
    extract(&table_rows, &re)
}

// Read via `read_env_*` but intentionally not in the Tier-3 table:
// `DIFFCTX_OP_SELECTION_CORE_BUDGET_FRACTION` -- `core_budget_fraction`
// is Tier-1 (calibrated), exposed only so `scripts/sensitivity_check.py`
// can sweep it (documented in prose, not the table -- see
// parameter-strategy.md's "env-overridable ... for sweeps" note).
const TIER1_EXTRAS_READ_BUT_NOT_TABLED: &[&str] = &["DIFFCTX_OP_SELECTION_CORE_BUDGET_FRACTION"];

#[test]
fn every_script_swept_name_is_actually_read_in_code() {
    let code = code_literal_set();
    let script = script_param_set();
    assert!(
        script.len() >= 10,
        "sensitivity_check.py's OPERATIONAL_PARAMS parsed too small ({}) \
         -- the extraction regex likely drifted from the source format",
        script.len()
    );
    let phantom: Vec<&String> = script.iter().filter(|n| !code.contains(*n)).collect();
    assert!(
        phantom.is_empty(),
        "scripts/sensitivity_check.py sweeps names never read by any \
         config module (dead sweep points, measuring the default at \
         every perturbation): {phantom:?}"
    );
}

#[test]
fn documented_tier3_names_match_the_code_reads_that_back_them() {
    let code = code_literal_set();
    let tier3_code: BTreeSet<String> = code
        .into_iter()
        .filter(|n| !TIER1_EXTRAS_READ_BUT_NOT_TABLED.contains(&n.as_str()))
        .collect();
    let documented = documented_tier3_set();
    assert!(
        documented.len() >= 10,
        "parameter-strategy.md's Tier-3 table parsed too small ({}) \
         -- the section markers or extraction regex likely drifted",
        documented.len()
    );
    assert_eq!(
        tier3_code, documented,
        "crate's Tier-3 env-read set and parameter-strategy.md's table \
         disagree -- a var was added/renamed/removed on one side only"
    );
}

/// A weight nobody reads is a model parameter that does not exist: cases
/// named after such a channel pass without it, and tuning it changes
/// nothing. Eighteen keys sat in this table unread until 2026-09-22.
#[test]
fn every_edge_weight_key_is_read_somewhere_outside_this_table() {
    let re = Regex::new(r#"EDGE_WEIGHTS\["([a-z0-9_]+)"\]"#).unwrap();
    let mut files = Vec::new();
    for krate in std::fs::read_dir(crate_root().join(".."))
        .unwrap()
        .flatten()
    {
        collect_rs_files(&krate.path().join("src"), &mut files);
    }
    let mut read: BTreeSet<String> = BTreeSet::new();
    for file in files {
        if file.ends_with("weights.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        read.extend(re.captures_iter(&text).map(|c| c[1].to_string()));
    }
    let unread: Vec<&str> = EDGE_WEIGHTS
        .keys()
        .copied()
        .filter(|k| !read.contains(*k))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(
        unread.is_empty(),
        "EDGE_WEIGHTS keys no builder reads: {unread:?}"
    );
    let unknown: Vec<&String> = read
        .iter()
        .filter(|k| !EDGE_WEIGHTS.contains_key(k.as_str()))
        .collect();
    assert!(
        unknown.is_empty(),
        "EDGE_WEIGHTS[...] lookups with no entry (would panic at runtime): {unknown:?}"
    );
}
