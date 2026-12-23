// The per-item scans over whole-repository collections that fj#537 replaced with
// one grouping each answer what the scans answered. The core weights are held
// against the scanning code on generated input; the lookups of a caller's
// fragment and of the tests that name it are private to the answer, so a
// generated repository is held against the previous release's answer on it.
mod support;

use diffctx_base::types::{DiffHunk, Fragment, FragmentId, FragmentKind};
use diffctx_graph::core::{compute_changed_lines, compute_seed_weights, identify_core_fragments};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;
use std::fmt::Write as _;
use std::sync::Arc;
use support::{diffctx_unclocked, fill_steps};
use tempfile::TempDir;

type Weights = FxHashMap<FragmentId, f64>;

/// The weights as they were computed before fj#537: every fragment scanned for
/// each hunk, every weight for each container, every hunk for each unweighed core.
fn scanned(
    hunks: &[DiffHunk],
    cores: &FxHashSet<FragmentId>,
    all: &[Fragment],
    clip: bool,
) -> Weights {
    let mut lines = Weights::default();
    for h in hunks {
        let (start, end) = h.core_selection_range();
        for f in all {
            if !cores.contains(&f.id) || f.path() != h.path.as_ref() {
                continue;
            }
            if f.start_line() <= end && f.end_line() >= start {
                let (from, to) = if clip {
                    (start.max(f.start_line()), end.min(f.end_line()))
                } else {
                    (start, end)
                };
                *lines.entry(f.id.clone()).or_insert(0.0) += f64::from(to - from + 1);
            }
        }
    }
    if lines.is_empty() {
        return lines;
    }
    let mut containers = Vec::new();
    for f in all {
        if !cores.contains(&f.id) || lines.contains_key(&f.id) || !f.kind.is_container() {
            continue;
        }
        let inside: f64 = lines
            .iter()
            .filter(|(id, _)| {
                id.path.as_ref() == f.path()
                    && f.start_line() <= id.start_line
                    && id.end_line <= f.end_line()
            })
            .map(|(_, w)| *w)
            .sum();
        if inside > 0.0 {
            containers.push((f.id.clone(), inside));
        }
    }
    lines.extend(containers);
    for id in cores {
        if lines.contains_key(id) {
            continue;
        }
        let best = hunks
            .iter()
            .filter(|h| h.path == id.path)
            .map(|h| {
                let (start, end) = h.core_selection_range();
                end.saturating_sub(start) + 1
            })
            .max()
            .unwrap_or(0);
        if best > 0 {
            lines.insert(id.clone(), f64::from(best));
        }
    }
    lines
}

fn roll(state: &mut u64, below: u32) -> u32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    u32::try_from((*state >> 33) % u64::from(below)).expect("below a u32")
}

fn path(state: &mut u64, paths: &[&str]) -> Arc<str> {
    let at = roll(state, u32::try_from(paths.len()).expect("few paths"));
    Arc::from(paths[at as usize])
}

fn fragments(state: &mut u64) -> Vec<Fragment> {
    const KINDS: [FragmentKind; 4] = [
        FragmentKind::Function,
        FragmentKind::Class,
        FragmentKind::Struct,
        FragmentKind::Interface,
    ];
    (0..roll(state, 40))
        .map(|_| {
            let start = 1 + roll(state, 40);
            let span = if roll(state, 3) == 0 { 30 } else { 6 };
            let end = start + roll(state, span);
            Fragment {
                id: FragmentId::new(path(state, &["a.py", "d/a.py", "b.py"]), start, end),
                kind: KINDS[roll(state, 4) as usize],
                content: Arc::from(""),
                identifiers: FxHashSet::default(),
                token_count: 10,
                symbol_name: None,
            }
        })
        .collect()
}

/// Deletions, additions and edits, several to a fragment, some in a file that
/// holds no fragment.
fn hunks(state: &mut u64) -> Vec<DiffHunk> {
    (0..roll(state, 12))
        .map(|_| {
            let new_len = roll(state, 6);
            DiffHunk {
                path: path(state, &["a.py", "d/a.py", "b.py", "empty.py"]),
                new_start: 1 + roll(state, 45),
                new_len,
                old_start: 1 + roll(state, 45),
                old_len: roll(state, 4),
            }
        })
        .collect()
}

#[test]
fn the_grouped_core_weights_equal_the_scanned_ones() {
    let mut weighed = 0;
    for seed in 0..2_000_u64 {
        let state = &mut seed.wrapping_add(1);
        let all = fragments(state);
        let hunks = hunks(state);
        let identified = identify_core_fragments(&hunks, &all);
        let any: FxHashSet<FragmentId> = all
            .iter()
            .filter(|_| roll(state, 3) > 0)
            .map(|f| f.id.clone())
            .collect();
        for cores in [identified, any] {
            let seeds = compute_seed_weights(&hunks, &cores, &all);
            assert_eq!(
                seeds,
                scanned(&hunks, &cores, &all, false),
                "seed weights of input {seed}"
            );
            assert_eq!(
                compute_changed_lines(&hunks, &cores, &all),
                scanned(&hunks, &cores, &all, true),
                "changed lines of input {seed}"
            );
            weighed += seeds.len();
        }
    }
    assert!(weighed > 2_000, "the generated input weighs too little");
}

/// Names with shared parts (`load`, `load_user`, `reload`, `bring`, `closer`),
/// a two-letter name, several tests that name one caller and a test file with
/// nothing in it.
const BEFORE: &[(&str, &str)] = &[
    ("src/shop/__init__.py", ""),
    (
        "src/shop/pricing.py",
        "def load(x):\n    return x + 1\n\n\ndef load_user(x):\n    return x + 2\n\n\n\
         def reload(x):\n    return x + 3\n\n\ndef go(x):\n    return x\n\n\n\
         def legacy_total(x):\n    return x * 9\n",
    ),
    (
        "src/shop/till.py",
        "from shop.pricing import go, legacy_total, load\n\n\nclass Till:\n    \
         def ring(self, x):\n        return load(x) + legacy_total(x)\n\n    \
         def open(self, x):\n        return go(x) + legacy_total(x)\n\n\n\
         def close(x):\n    return legacy_total(x)\n",
    ),
    (
        "tests/test_pricing.py",
        "from shop.pricing import load, load_user\n\n\ndef test_load():\n    \
         assert load(1) == 2\n\n\ndef test_load_user():\n    assert load_user(1) == 3\n",
    ),
    (
        "tests/test_reload.py",
        "from shop.pricing import reload, go\n\n\nclass Loader:\n    pass\n\n\n\
         def test_reload():\n    assert reload(1) == 4 and go(1)\n",
    ),
    ("tests/test_empty.py", ""),
    (
        "tests/test_till.py",
        "from shop.till import Till\n\n\ndef test_preload():\n    assert Till().ring(1)\n",
    ),
    (
        "tests/test_bring.py",
        "from shop.till import Till\n\n\ndef test_bring():\n    bring = Till()\n    assert bring\n",
    ),
    (
        "tests/test_drawer.py",
        "from shop.till import Till\n\n\ndef test_a_drawer():\n    assert Till().open(1)\n\n\n\
         def test_a_closer():\n    closer = Till()\n    assert closer\n",
    ),
    (
        "tests/test_zz_ring.py",
        "from shop.till import Till\n\n\ndef test_ring_again():\n    assert Till().ring(2)\n",
    ),
];

const AFTER: &[(&str, &str)] = &[(
    "src/shop/pricing.py",
    "def load(x, y):\n    return x + 10\n\n\ndef load_user(x):\n    return x + 2\n\n\n\
     def reload(x, y):\n    return x + 30\n\n\ndef go(x, y):\n    return y\n",
)];

/// Each caller of the answer and its test link, as 2.0.0-rc.4 gave them.
const RC4: &str = "\
legacy_total <- src/shop/till.py::ring 6-6 linked tests/test_till.py::test_preload
legacy_total <- src/shop/till.py::open 9-9 linked tests/test_drawer.py::test_a_drawer
legacy_total <- src/shop/till.py::close 13-13 file_only -::-
load <- src/shop/till.py::ring 5-6 linked tests/test_till.py::test_preload
load <- tests/test_pricing.py::test_load 4-5 linked tests/test_pricing.py::test_load
go <- src/shop/till.py::open 8-9 linked tests/test_drawer.py::test_a_drawer
go <- tests/test_reload.py::test_reload 8-9 linked tests/test_reload.py::test_reload
reload <- tests/test_reload.py::test_reload 8-9 linked tests/test_reload.py::test_reload
";

#[test]
fn a_callers_tests_are_those_the_previous_release_named() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fill_steps(root, &[BEFORE, AFTER]);
    let out = diffctx_unclocked()
        .current_dir(root)
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact"])
        .args(["-f", "json", "-q"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let answer: Value = serde_json::from_slice(&out.stdout).expect("a JSON answer");
    let text = |value: &Value| value.as_str().unwrap_or("-").to_string();
    let mut callers = String::new();
    for definition in answer["definitions"].as_array().expect("definitions") {
        for row in definition["rows"].as_array().expect("rows") {
            writeln!(
                callers,
                "{} <- {}::{} {} {} {}::{}",
                text(&definition["symbol"]),
                text(&row["path"]),
                text(&row["symbol"]),
                text(&row["lines"]),
                text(&row["guard"]["state"]),
                text(&row["guard"]["test"]),
                text(&row["guard"]["name"]),
            )
            .expect("a line into a string");
        }
    }
    assert_eq!(callers, RC4);
}
