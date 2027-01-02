//! One run searches the callers of a bounded number of changed definitions and
//! says how many it did not: never "nothing calls this" for one it left out.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx_unclocked, init_repo, repo, sweep_polls, write};

const SEARCHED: usize = 2000;
const MODULES: usize = 20;
const PER_MODULE: usize = SEARCHED / MODULES;
/// Of the definitions past the bound, how many are listed by name.
const LISTED: usize = 40;

/// `relaid` modules of functions in `aaa/` that only gain a comment, `modules` of
/// changed ones in `pkg/`, then `later` changed ones that sort after those and
/// `tests` in a test file that sorts before them. `app.py`, unchanged, calls the
/// first and the last function of the `pkg/` modules and the first of the two
/// other changed groups.
fn repository(relaid: usize, modules: usize, later: usize, tests: usize) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    let module = |prefix: &str, functions: usize, note: &str, value: u32| {
        let mut body = String::new();
        for i in 0..functions {
            writeln!(body, "def {prefix}{i}():\n{note}    return {value}").expect("string write");
        }
        body
    };
    let change = |note: &str, value: u32| {
        for m in 0..relaid {
            let body = module(&format!("r{m}_"), PER_MODULE, note, 1);
            write(repo, &format!("aaa/r{m:02}.py"), &body);
        }
        for m in 0..modules {
            let body = module(&format!("m{m}_"), PER_MODULE, "", value);
            write(repo, &format!("pkg/m{m:02}.py"), &body);
        }
        if later > 0 {
            write(repo, "pkg/zz.py", &module("zz_", later, "", value));
        }
        if tests > 0 {
            let body = module("helper_", tests, "", value);
            write(repo, "aaa/test_first.py", &body);
        }
    };

    let mut calls = Vec::new();
    if modules > 0 {
        let (last_module, last) = (modules - 1, PER_MODULE - 1);
        calls.push(("use_first", "pkg.m00".to_string(), "m0_0".to_string()));
        calls.push((
            "use_last",
            format!("pkg.m{last_module:02}"),
            format!("m{last_module}_{last}"),
        ));
    }
    if later > 0 {
        calls.push(("use_later", "pkg.zz".to_string(), "zz_0".to_string()));
    }
    if tests > 0 {
        calls.push((
            "use_helper",
            "aaa.test_first".to_string(),
            "helper_0".to_string(),
        ));
    }
    let mut app = String::new();
    for (_, from, name) in &calls {
        writeln!(app, "from {from} import {name}").expect("string write");
    }
    for (user, _, name) in &calls {
        writeln!(app, "\n\ndef {user}():\n    return {name}()").expect("string write");
    }
    write(repo, "app.py", &app);

    change("", 1);
    commit_all(repo, "base");
    change("    # reviewed\n", 2);
    commit_all(repo, "change the functions");
    tmp
}

/// Room for every row of an answer, and for none.
const UNCAPPED: &str = "1000000";
const TIGHTEST: &str = "1";

fn impact(repo: &Path, format: &str) -> String {
    run(&mut diffctx_unclocked(), repo, format, UNCAPPED)
}

fn run(command: &mut Command, repo: &Path, format: &str, budget: &str) -> String {
    let out = command
        .current_dir(repo)
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact"])
        .args(["--budget", budget, "-f", format, "-q"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf-8")
}

fn callers_of(doc: &Value, symbol: &str) -> Vec<String> {
    doc["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["symbol"] == symbol)
        .flat_map(|d| d["rows"].as_array().into_iter().flatten())
        .filter_map(|row| row["symbol"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn definitions_past_the_bound_are_named_or_counted_and_never_said_to_have_no_caller() {
    let (later, tests) = (45, 3);
    let tmp = repository(1, MODULES, later, tests);
    let left_out = later + tests;

    let doc: Value = serde_json::from_str(&impact(tmp.path(), "json")).expect("impact JSON");
    let coverage = &doc["coverage"];
    assert_eq!(coverage["not_searched"], left_out - LISTED, "{coverage}");
    assert!(
        coverage["limits"].to_string().contains("candidate_limit"),
        "{coverage}"
    );
    assert_eq!(coverage["scope"]["complete"], false, "{coverage}");
    assert_eq!(doc["summary"]["traced"], SEARCHED, "{}", doc["summary"]);
    // Set aside as layout, so neither searched nor among the ones left out.
    let layout_only = &doc["unlisted"]["layout_only"]["total"];
    assert_eq!(*layout_only, PER_MODULE, "{}", doc["summary"]);

    assert_eq!(callers_of(&doc, "m0_0"), ["use_first"]);
    // The test file sorts first: were its definitions not the first left out,
    // the last of `pkg/` would be left out in their place.
    assert_eq!(callers_of(&doc, "m19_99"), ["use_last"]);
    let claimed = format!("{}{}", doc["definitions"], doc["unlisted"]);
    assert!(claimed.contains("m0_1"), "{claimed}");
    // The ones left out are listed as never searched, those of test files last.
    let first: BTreeSet<usize> = (0..LISTED).collect();
    assert_eq!(removed(&doc, "zz_"), (first.clone(), first));
    assert!(callers_of(&doc, "zz_0").is_empty(), "{claimed}");
    assert!(removed(&doc, "helper_").0.is_empty(), "{claimed}");
    for unsearched in ["zz_", "helper_"] {
        let unlisted = doc["unlisted"].to_string();
        assert!(!unlisted.contains(unsearched), "{unsearched}: {unlisted}");
    }

    let text = impact(tmp.path(), "md");
    let said = format!(
        "callers not determined for {left_out} changed definition(s): one run searches at most {SEARCHED} definitions"
    );
    assert!(text.contains(&said), "{text}");
    assert!(
        text.contains("contracts they cross are not listed either"),
        "{text}"
    );
    assert!(text.contains("pkg/zz.py::zz_0"), "{text}");
    assert!(!text.contains("::helper_"), "{text}");

    // The listed rows folded into the count, the bound is still the one to name.
    let tight = run(&mut diffctx_unclocked(), tmp.path(), "md", TIGHTEST);
    assert!(tight.contains(&said), "{tight}");
    assert!(!tight.contains("pkg/zz.py::zz_0"), "{tight}");
}

/// `beta_gone` is called only past the lines read per file for removed names: a
/// tight cap leaves of it a count, which must not blame the bound on definitions.
#[test]
fn a_count_of_folded_rows_names_no_bound_it_cannot_know() {
    let lib = "def alpha_gone\n  1\nend\n\ndef beta_gone\n  2\nend\n\ndef kept\n  3\nend\n";
    let calls = "  alpha_gone()\n".repeat(21);
    let app = format!(
        "require_relative 'lib'\n\ndef use_alpha\n{calls}end\n\ndef use_beta\n  beta_gone()\nend\n"
    );
    let tmp = repo(
        &[("lib.rb", lib), ("app.rb", &app)],
        &[("lib.rb", "def kept\n  3\nend\n")],
    );

    let text = run(&mut diffctx_unclocked(), tmp.path(), "md", TIGHTEST);
    let said =
        "callers not determined for 1 changed definition(s): a search limit of this run cut them";
    assert!(text.contains(said), "{text}");
    assert!(!text.contains(&format!("{SEARCHED} definitions")), "{text}");
}

#[test]
fn definitions_changed_only_in_layout_take_none_of_the_bound() {
    let (relaid, later, tests) = (MODULES + 1, 5, 3);
    let tmp = repository(relaid, 0, later, tests);

    let doc: Value = serde_json::from_str(&impact(tmp.path(), "json")).expect("impact JSON");
    let coverage = &doc["coverage"];
    assert_eq!(coverage["not_searched"].as_u64().unwrap_or(0), 0);
    assert!(coverage["limits"].is_null(), "{coverage}");
    assert_eq!(
        doc["summary"]["traced"],
        later + tests,
        "{}",
        doc["summary"]
    );
    let layout_only = &doc["unlisted"]["layout_only"]["total"];
    assert_eq!(*layout_only, relaid * PER_MODULE, "{}", doc["summary"]);
    assert_eq!(callers_of(&doc, "zz_0"), ["use_later"]);
    assert_eq!(callers_of(&doc, "helper_0"), ["use_helper"]);
}

#[test]
fn as_many_definitions_as_the_bound_are_a_complete_answer() {
    let tmp = repository(0, MODULES, 0, 0);

    let doc: Value = serde_json::from_str(&impact(tmp.path(), "json")).expect("impact JSON");
    let coverage = &doc["coverage"];
    assert_eq!(coverage["not_searched"].as_u64().unwrap_or(0), 0);
    assert!(coverage["limits"].is_null(), "{coverage}");
    assert_eq!(coverage["scope"]["complete"], true, "{coverage}");
    assert_eq!(doc["summary"]["traced"], SEARCHED, "{}", doc["summary"]);
    assert_eq!(callers_of(&doc, "m19_99"), ["use_last"]);

    let text = impact(tmp.path(), "md");
    assert!(!text.contains("callers not determined"), "{text}");
}

const GONE: usize = 300;
/// Polls between two stops of the sweep: several stops fall inside the search for
/// the `GONE` removed definitions of either language.
const STRIDE: u64 = 40;

/// `lib.py` and `lib.rb` lose `GONE` functions each. The unchanged `app.py` and
/// `app.rb` still call the eighth of each.
fn removal() -> TempDir {
    let (mut py, mut rb) = (String::new(), String::new());
    for i in 0..GONE {
        writeln!(py, "def py_gone_{i}():\n    return {i}\n\n").expect("string write");
        writeln!(rb, "def rb_gone_{i}\n  {i}\nend\n").expect("string write");
    }
    let app_py = "from lib import py_gone_7\n\n\ndef use_py():\n    return py_gone_7()\n";
    let app_rb = "require_relative \"lib\"\n\ndef use_rb\n  rb_gone_7()\nend\n";
    repo(
        &[
            ("lib.py", &py),
            ("lib.rb", &rb),
            ("app.py", app_py),
            ("app.rb", app_rb),
        ],
        &[("lib.py", "KEPT = 1\n"), ("lib.rb", "KEPT = 1\n")],
    )
}

fn stopped_after(repo: &Path, polls: u64) -> Value {
    let mut command = diffctx_unclocked();
    command.env("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", polls.to_string());
    serde_json::from_str(&run(&mut command, repo, "json", UNCAPPED)).expect("impact JSON")
}

fn says_stopped(coverage: &Value) -> bool {
    let gaps = coverage["gaps"].as_array();
    gaps.into_iter().flatten().any(|g| g["kind"] == "stopped")
}

/// The numbers of the removed `prefix` functions the answer lists, and of those
/// among them it says were never searched.
fn removed(doc: &Value, prefix: &str) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let (mut listed, mut unsearched) = (BTreeSet::new(), BTreeSet::new());
    for d in doc["definitions"].as_array().into_iter().flatten() {
        let Some(number) = d["symbol"].as_str().and_then(|s| s.strip_prefix(prefix)) else {
            continue;
        };
        let number: usize = number.parse().expect("a numbered function");
        listed.insert(number);
        if says_stopped(&d["coverage"]["calls"]) {
            assert_eq!(d["coverage"]["calls"]["complete"], false, "{d}");
            unsearched.insert(number);
        }
    }
    (listed, unsearched)
}

/// The deadline stopped the run before it read any definition of `path`.
fn file_stopped(doc: &Value, path: &str) -> bool {
    let mut definitions = doc["definitions"].as_array().into_iter().flatten();
    definitions
        .any(|d| d["path"] == path && d["kind"] == "file" && says_stopped(&d["coverage"]["calls"]))
}

/// Python definitions are read from the facts and Ruby ones by the grammar alone:
/// both are listed as never searched once the run is over.
#[test]
fn removed_definitions_the_deadline_leaves_unsearched_are_listed() {
    let tmp = removal();
    let cut_short = |doc: &Value| {
        let limits = doc["coverage"]["limits"].as_array();
        limits.into_iter().flatten().any(|l| l == "deadline")
    };
    let mut sweep = sweep_polls(
        |stop| stopped_after(tmp.path(), stop * STRIDE),
        |doc| !cut_short(doc),
    );

    let (_, whole) = sweep.pop().expect("a finished run");
    assert_eq!(callers_of(&whole, "py_gone_7"), ["use_py"]);
    assert_eq!(callers_of(&whole, "rb_gone_7"), ["use_rb"]);
    assert_eq!(removed(&whole, "py_gone_").0.len(), GONE);
    for prefix in ["py_gone_", "rb_gone_"] {
        assert!(removed(&whole, prefix).1.is_empty(), "{prefix}");
    }

    let (mut python_cut, mut ruby_cut, mut ruby_over) = (false, false, false);
    for (stop, doc) in &sweep {
        let polls = stop * STRIDE;
        assert!(!doc["unlisted"].to_string().contains("_gone_"), "{polls}");

        let (listed, unsearched) = removed(doc, "py_gone_");
        assert!(
            listed.len() == GONE || file_stopped(doc, "lib.py"),
            "{polls} polls: {} Python definitions listed",
            listed.len()
        );
        python_cut |= !unsearched.is_empty() && unsearched.len() < GONE;

        // Searched in the order they are declared, and one with no caller is not
        // listed: what is left is every one from the first never searched.
        let (listed, unsearched) = removed(doc, "rb_gone_");
        let first = unsearched.first().copied().unwrap_or(GONE);
        assert!(
            unsearched.iter().copied().eq(first..GONE),
            "{polls} polls: {unsearched:?}"
        );
        let called: Vec<usize> = listed.difference(&unsearched).copied().collect();
        let reached: Vec<usize> = (first > 7).then_some(7).into_iter().collect();
        assert!(
            called == reached || file_stopped(doc, "lib.rb"),
            "{polls} polls: {called:?} searched and listed, {first} the first never searched"
        );
        ruby_cut |= !unsearched.is_empty() && unsearched.len() < GONE;
        ruby_over |= unsearched.len() == GONE;
    }
    assert!(python_cut, "no stop fell inside the Python definitions");
    assert!(ruby_cut, "no stop fell inside the Ruby definitions");
    assert!(ruby_over, "no stop came before the Ruby definitions");
}

/// fj#620: a test that reads a changed file by its path is the only test of it the answer can
/// name, so ordinary callers go before it does.
#[test]
fn the_cap_keeps_the_test_that_reads_a_changed_file_by_its_path() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    let page = |rows: &str| format!("enum Table {{\n    static let page = [{rows}]\n}}\n");
    let part = |at: usize, sign: char| {
        format!("export function part{at}(a: number) {{\n  return a {sign} {at};\n}}\n")
    };
    let reader = "from pathlib import Path\n\nTABLE = Path(__file__).parents[2] / \"phone/App/Table.swift\"\n\n\ndef test_page():\n    assert \"me\" in TABLE.read_text()\n";
    write(repo, "server/tests/test_routes.py", reader);
    write(repo, "phone/App/Table.swift", &page("\"me\""));
    for at in 0..25 {
        write(repo, &format!("web/part{at}.ts"), &part(at, '+'));
        for user in 0..4 {
            let text = format!(
                "import {{ part{at} }} from \"./part{at}\";\nexport const use{at}_{user} = () => part{at}({user});\n"
            );
            write(repo, &format!("web/use{at}_{user}.ts"), &text);
        }
    }
    commit_all(repo, "base");
    write(repo, "phone/App/Table.swift", &page("\"me\", \"talk\""));
    for at in 0..25 {
        write(repo, &format!("web/part{at}.ts"), &part(at, '*'));
    }
    commit_all(repo, "change");
    let named = "server/tests/test_routes.py:3 names phone/App/Table.swift";
    for budget in ["1000", "2000", "3000", UNCAPPED] {
        let text = run(&mut diffctx_unclocked(), repo, "md", budget);
        assert!(text.contains(named), "{budget}: {text}");
        assert!(text.contains("called from web/use"), "{budget}: {text}");
    }
}

/// fj#606: a removed name another project of the repository still spells is the strongest
/// sign of a break, so no crowd of ordinary callers pushes it out of the answer.
#[test]
fn the_cap_keeps_a_removed_name_another_project_still_calls() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    let zone = "def set_zone(db, zone):\n    db[1] = zone\n\n\n";
    for project in ["service", "tools"] {
        let manifest = format!("[project]\nname = \"{project}\"\nversion = \"0\"\n");
        write(repo, &format!("{project}/pyproject.toml"), &manifest);
    }
    write(repo, "service/src/app/__init__.py", "");
    let settings = "service/src/app/settings.py";
    let used = "def used(x):\n    return x\n";
    write(repo, settings, &format!("{zone}{used}"));
    for at in 0..200 {
        let text = format!(
            "from src.app.settings import used\n\n\ndef job_{at}(x):\n    return used(x) + {at}\n"
        );
        write(repo, &format!("service/src/app/job_{at}.py"), &text);
    }
    let seed = "from src.app import settings\n\nsettings.set_zone({}, \"UTC\")\n";
    write(repo, "tools/scripts/seed.py", seed);
    commit_all(repo, "base");
    write(repo, settings, &used.replace("(x)", "(x, y)"));
    commit_all(repo, "change");
    for budget in ["1000", "8000", UNCAPPED] {
        let text = run(&mut diffctx_unclocked(), repo, "md", budget);
        assert!(text.contains("tools/scripts/seed.py"), "{budget}: {text}");
    }
}
