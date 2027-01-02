// What an impact answer says of the tests of a changed definition has three
// values: the tests named, "no static test link" (the search up the uses ended
// and every definition on it is accounted for), and "tests not established" (a
// test is further up than the hop bound names, or a definition on the way holds
// a use no binding explains, so a test may be there). An absence is claimed from
// a closed search only, whichever the hop bound is.
//
// The seeds share one shape: `leaf` changes, `run` or `m1` calls it, and the
// test file sits at a different height above it.

use serde_json::Value;
use tempfile::TempDir;

mod support;
use support::{NO_WALL_DEADLINE, diffctx, fill_steps};

struct Seed {
    name: &'static str,
    files: &'static [(&'static str, &'static str)],
    changed: (&'static str, &'static str),
    /// `guard.state` of the definition `leaf` ("" when it states none), and of
    /// the row of each caller named.
    definition: &'static str,
    rows: &'static [(&'static str, &'static str)],
}

const PACKAGE: (&str, &str) = ("pkg/__init__.py", "# package\n");

const SEEDS: &[Seed] = &[
    Seed {
        name: "a test calls the caller",
        files: &[
            PACKAGE,
            (
                "pkg/direct.py",
                "def leaf(x):\n    return x + 1\n\n\ndef run(x):\n    return leaf(x)\n",
            ),
            (
                "tests/test_direct.py",
                "from pkg.direct import run\n\n\ndef test_run():\n    assert run(1) == 2\n",
            ),
        ],
        changed: (
            "pkg/direct.py",
            "def leaf(x):\n    return x + 2\n\n\ndef run(x):\n    return leaf(x)\n",
        ),
        definition: "",
        rows: &[("run", "linked")],
    },
    Seed {
        name: "the search ended and no test is on it",
        files: &[
            PACKAGE,
            (
                "pkg/lonely.py",
                "def leaf(x):\n    return x + 1\n\n\ndef run(x):\n    return leaf(x)\n",
            ),
            ("pkg/other.py", "def other(x):\n    return x * 2\n"),
            (
                "tests/test_other.py",
                "from pkg.other import other\n\n\ndef test_other():\n    assert other(2) == 4\n",
            ),
        ],
        changed: (
            "pkg/lonely.py",
            "def leaf(x):\n    return x + 2\n\n\ndef run(x):\n    return leaf(x)\n",
        ),
        definition: "none",
        rows: &[("run", "none")],
    },
    Seed {
        name: "a test is further up than the hop bound reaches",
        files: &[
            PACKAGE,
            (
                "pkg/chain.py",
                "def leaf(x):\n    return x + 1\n\n\ndef m1(x):\n    return leaf(x)\n\n\ndef m2(x):\n    return m1(x)\n\n\ndef m3(x):\n    return m2(x)\n\n\ndef m4(x):\n    return m3(x)\n",
            ),
            (
                "tests/test_chain.py",
                "from pkg.chain import m4\n\n\ndef test_m4():\n    assert m4(1) == 2\n",
            ),
        ],
        changed: (
            "pkg/chain.py",
            "def leaf(x):\n    return x + 2\n\n\ndef m1(x):\n    return leaf(x)\n\n\ndef m2(x):\n    return m1(x)\n\n\ndef m3(x):\n    return m2(x)\n\n\ndef m4(x):\n    return m3(x)\n",
        ),
        definition: "not_established",
        rows: &[("m1", "not_established")],
    },
    Seed {
        name: "a use no binding explains is above the caller",
        files: &[
            PACKAGE,
            (
                "pkg/service.py",
                "def leaf(x):\n    return x + 1\n\n\ndef run(x):\n    return leaf(x)\n",
            ),
            (
                "tests/test_service.py",
                "def test_run(client):\n    assert client.run(1) == 2\n",
            ),
        ],
        changed: (
            "pkg/service.py",
            "def leaf(x):\n    return x + 2\n\n\ndef run(x):\n    return leaf(x)\n",
        ),
        definition: "not_established",
        rows: &[("run", "not_established")],
    },
];

fn answer(seed: &Seed) -> (Value, String) {
    impact(seed.name, seed.files, &[seed.changed])
}

/// The impact answer, as JSON and as text, of a commit that sets `changed` over
/// `files`.
fn impact(name: &str, files: &[(&str, &str)], changed: &[(&str, &str)]) -> (Value, String) {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fill_steps(root, &[files, changed]);
    let run = |format: &str| {
        let out = diffctx()
            .current_dir(root)
            .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-f", format])
            .args(["-q", "--timeout", NO_WALL_DEADLINE])
            .output()
            .expect("run diffctx");
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("utf8")
    };
    let json = serde_json::from_str(&run("json")).expect("a JSON answer");
    (json, run("md"))
}

fn state(guard: &Value) -> &str {
    guard["state"].as_str().unwrap_or("")
}

#[test]
fn the_tests_claim_has_three_values_from_the_search_that_closed_or_did_not() {
    let mut failures = Vec::new();
    for seed in SEEDS {
        let (doc, md) = answer(seed);
        let Some(leaf) = doc["definitions"]
            .as_array()
            .and_then(|defs| defs.iter().find(|d| d["symbol"] == "leaf"))
        else {
            failures.push(format!("{}: `leaf` has no entry\n{md}", seed.name));
            continue;
        };
        if state(&leaf["guard"]) != seed.definition {
            failures.push(format!(
                "{}: `leaf` states `{}`, expected `{}`\n{md}",
                seed.name,
                state(&leaf["guard"]),
                seed.definition
            ));
        }
        for (caller, expected) in seed.rows {
            let found = leaf["rows"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["symbol"] == *caller))
                .map(|row| state(&row["guard"]).to_string());
            if found.as_deref() != Some(expected) {
                failures.push(format!(
                    "{}: the row of `{caller}` states {found:?}, expected `{expected}`\n{md}",
                    seed.name
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn an_unclosed_search_says_so_in_the_text_and_claims_no_absence() {
    let seed = &SEEDS[2];
    let (_, md) = answer(seed);
    assert!(md.contains("tests not established"), "{md}");
    assert!(!md.contains("\u{2014} no static test link"), "{md}");
    assert!(!md.contains("no static test link found"), "{md}");
}

#[test]
fn a_changed_field_is_named_with_its_class_so_two_classes_fields_of_one_name_stay_apart() {
    const MANIFEST: (&str, &str) = (
        "Cargo.toml",
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    let seed = Seed {
        name: "two classes hold a field of one name",
        files: &[
            MANIFEST,
            (
                "src/lib.rs",
                "pub struct A {\n    pub limit: u32,\n}\n\npub struct B {\n    pub limit: u32,\n}\n\npub fn run(a: &A) -> u32 {\n    a.limit\n}\n",
            ),
        ],
        changed: (
            "src/lib.rs",
            "pub struct A {\n    pub limit: u64,\n}\n\npub struct B {\n    pub limit: u64,\n}\n\npub fn run(a: &A) -> u32 {\n    a.limit as u32\n}\n",
        ),
        definition: "",
        rows: &[],
    };
    let (doc, md) = answer(&seed);
    let mut symbols: Vec<&str> = doc["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            doc["unlisted"]["no_caller"]["items"]
                .as_array()
                .into_iter()
                .flatten(),
        )
        .filter_map(|d| d["symbol"].as_str())
        .collect();
    symbols.sort_unstable();
    assert_eq!(symbols, ["A.limit", "B.limit", "run"], "{md}");
}

#[test]
fn a_changed_file_of_no_family_opens_no_cell_so_a_deleted_module_blames_no_computed_import() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let loader = "export async function load(name: string) {\n  return import(name + 1);\n}\n";
    fill_steps(
        root,
        &[&[
            ("NOTICE", "v1\n"),
            ("old/__init__.py", ""),
            (
                "old/legacy.py",
                "def old_rate(x):\n    return x * 2\n\n\ndef old_tax(x):\n    return x * 3\n",
            ),
            ("web/loader.ts", loader),
        ]],
    );
    support::git(root, &["rm", "-q", "old/legacy.py"]);
    support::write(root, "NOTICE", "v2\n");
    support::commit_all(root, "drop the module");
    let out = diffctx()
        .current_dir(root)
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-f", "md"])
        .args(["-q", "--timeout", NO_WALL_DEADLINE])
        .output()
        .expect("run diffctx");
    let md = String::from_utf8(out.stdout).expect("utf8");
    assert!(
        md.contains("deleted module old/legacy.py: 2 definition(s), no importers"),
        "{md}"
    );
    assert!(!md.contains("no importer found"), "{md}");
}

/// A deleted module is imported by computed paths wherever a head file of its family holds one,
/// whatever the file's bindings are: a script whose only bindings are imports, an inline script
/// of a page (a file outside the family's extensions), one that holds a call.
#[test]
fn a_computed_import_in_a_file_the_cell_reads_by_its_bindings_hedges_a_deleted_module() {
    const LEGACY: &str = "export function oldRate(x: number) {\n  return x * 2;\n}\n\nexport function oldTax(x: number) {\n  return x * 3;\n}\n";
    const POLYFILL: &str = "export const x = 1;\nexport function boot() {}\n";
    let computed = "await import(\"./a\" + \"b\");\n";
    let fixtures = [
        (
            "web/boot.ts",
            format!("import {{ x }} from \"./polyfill\";\n{computed}"),
        ),
        (
            "web/index.html",
            format!("<script type=\"module\">\nimport \"./polyfill.js\";\n{computed}</script>\n"),
        ),
        (
            "web/index.html",
            format!("<script>\nboot();\n{computed}</script>\n"),
        ),
    ];
    let mut failures = Vec::new();
    for (at, (path, content)) in fixtures.iter().enumerate() {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        fill_steps(
            root,
            &[&[
                ("old/legacy.ts", LEGACY),
                ("web/polyfill.ts", POLYFILL),
                (path, content),
            ]],
        );
        support::git(root, &["rm", "-q", "old/legacy.ts"]);
        support::commit_all(root, "drop the module");
        let out = diffctx()
            .current_dir(root)
            .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-f", "md"])
            .args(["-q", "--timeout", NO_WALL_DEADLINE])
            .output()
            .expect("run diffctx");
        let md = String::from_utf8(out.stdout).expect("utf8");
        if !md.contains("no importer found; computed imports and uses of its names are not traced")
        {
            failures.push(format!("fixture {at} ({path}):\n{md}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A file whose only fact is a computed import has no definition and no binding, and is read
/// all the same: a deleted module is imported by it as much as by any other.
#[test]
fn a_file_that_only_computes_an_import_hedges_a_deleted_module() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fill_steps(
        root,
        &[&[
            (
                "old/legacy.ts",
                "export function oldRate(x: number) {\n  return x * 2;\n}\n",
            ),
            ("web/boot.ts", "await import(\"./a\" + \"b\");\n"),
        ]],
    );
    support::git(root, &["rm", "-q", "old/legacy.ts"]);
    support::commit_all(root, "drop the module");
    let out = diffctx()
        .current_dir(root)
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-f", "md"])
        .args(["-q", "--timeout", NO_WALL_DEADLINE])
        .output()
        .expect("run diffctx");
    let md = String::from_utf8(out.stdout).expect("utf8");
    assert!(
        md.contains("no importer found; computed imports and uses of its names are not traced"),
        "{md}"
    );
}

/// A cell reads the changed lines of the files of its own family only: an edit inside a
/// function of one language is no "changed code outside every definition" for the cell of the
/// other, which holds no definition of that file.
#[test]
fn an_edit_inside_a_definition_is_no_outside_code_for_the_cell_of_another_language() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fill_steps(
        root,
        &[
            &[
                ("pkg/a.py", "def f(x):\n    return x + 1\n"),
                (
                    "web/b.ts",
                    "export function g(x: number) {\n  return x + 1;\n}\n",
                ),
            ],
            &[
                ("pkg/a.py", "def f(x):\n    return x + 2\n"),
                (
                    "web/b.ts",
                    "export function g(x: number) {\n  return x + 2;\n}\n",
                ),
            ],
        ],
    );
    let out = diffctx()
        .current_dir(root)
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-f", "json"])
        .args(["-q", "--timeout", NO_WALL_DEADLINE])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).expect("a JSON answer");
    assert_eq!(
        doc["coverage"],
        serde_json::json!({"scope": {"complete": true}}),
        "{doc:#}"
    );
}

#[test]
fn a_queried_name_defined_only_in_a_file_whose_read_failed_is_not_answered_as_absent() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fill_steps(
        root,
        &[&[
            ("lib.py", "def only_here(a):\n    return a\n"),
            ("other.py", "x = 1\n"),
        ]],
    );
    let out = diffctx()
        .current_dir(root)
        .env("DIFFCTX_TEST_LOSS", "read_failed:0")
        .args([".", "--symbol", "only_here", "--mode", "impact", "-f", "md"])
        .args(["-q", "--timeout", NO_WALL_DEADLINE])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("a read failed (lib.py)") && text.contains("does not mean there are none"),
        "{text}"
    );
}

#[test]
fn a_use_inside_a_nested_helper_is_a_use_of_the_outermost_test_function() {
    let files: &[(&str, &str)] = &[
        ("shop/__init__.py", ""),
        (
            "shop/pricing.py",
            "def total(price, qty):\n    return price * qty\n",
        ),
        (
            "tests/test_sum.py",
            "from shop.pricing import total\n\ndef test_sum():\n    a = 1\n    b = 2\n    c = 3\n\n    def helper():\n        d = 4\n        return total(2, 3)\n\n    assert helper() == 6\n    e = 5\n    f = 6\n",
        ),
        // The helper's span starts later and ends sooner, and its two ends still
        // add up higher and divide to the same whole as the test's.
        (
            "tests/test_ratio.py",
            "from shop.pricing import total\n\nx = 1\nz = 2\nw = 3\n\ndef test_ratio():\n    def helper():\n        y = 1\n        return total(2, 3)\n\n    assert helper() == 6\n",
        ),
    ];
    let changed = [(
        "shop/pricing.py",
        "def total(price, qty):\n    return round(price * qty, 2)\n",
    )];
    let (doc, md) = impact("a use in a helper nested in a test", files, &changed);
    let mut rows: Vec<(&str, &str, &str)> = doc["definitions"][0]["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            (
                r["path"].as_str().unwrap_or(""),
                r["symbol"].as_str().unwrap_or(""),
                r["guard"]["name"].as_str().unwrap_or(""),
            )
        })
        .collect();
    rows.sort_unstable();
    assert_eq!(
        rows,
        [
            ("tests/test_ratio.py", "test_ratio", "test_ratio"),
            ("tests/test_sum.py", "test_sum", "test_sum"),
        ],
        "{md}"
    );
}

#[test]
fn a_caller_whose_only_edit_is_a_comment_is_still_a_row_of_the_changed_definition() {
    let files: &[(&str, &str)] = &[
        ("core.py", "def compute(x):\n    return x\n"),
        (
            "client.py",
            "from core import compute\n\n\ndef run(x):\n    # the first draft\n    return compute(x)\n",
        ),
    ];
    let changed = [
        ("core.py", "def compute(x):\n    return x + 1\n"),
        (
            "client.py",
            "from core import compute\n\n\ndef run(x):\n    # the final draft\n    return compute(x)\n",
        ),
    ];
    let (doc, md) = impact("a caller with a comment edit", files, &changed);
    let rows: Vec<&str> = doc["definitions"][0]["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["symbol"].as_str())
        .collect();
    assert_eq!(rows, ["run"], "{md}");
    assert!(doc.get("also_changed").is_none(), "{md}");
}
