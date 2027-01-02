//! A definition whose callers cannot all be named says why: a value handed to a callee
//! names the callee, a call the language makes without the name written says so.
//! Run on real git repositories through the binary.

mod support;
use support::{claims, diffctx_unclocked, repo, write};
use tempfile::TempDir;

const HANDLERS: &str = "def on_event(e):\n    return e\n";
const HANDLERS_CHANGED: &str = "def on_event(e):\n    return e + 1\n";
const BUS: &str =
    "from app.handlers import on_event\n\n\ndef setup(bus):\n    bus.register(on_event)\n";
const APP: &str = "package app\n\nvar ready bool\n\nfunc init() {\n\tready = false\n}\n";
const APP_CHANGED: &str = "package app\n\nvar ready bool\n\nfunc init() {\n\tready = true\n}\n";
const USE: &str = "package app\n\nfunc Ready() bool {\n\treturn ready\n}\n";

fn impact(repo: &std::path::Path, format: &str) -> std::process::Output {
    impact_with(repo, format, &[])
}

fn impact_with(repo: &std::path::Path, format: &str, env: &[(&str, &str)]) -> std::process::Output {
    impact_in(repo, None, format, env)
}

fn impact_in(
    repo: &std::path::Path,
    subtree: Option<&str>,
    format: &str,
    env: &[(&str, &str)],
) -> std::process::Output {
    let out = diffctx_unclocked()
        .envs(env.iter().copied())
        .current_dir(repo)
        .args(subtree)
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "--mode",
            "impact",
            "-q",
            "-f",
            format,
        ])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn gaps_of(repo: &std::path::Path, symbol: &str) -> Vec<serde_json::Value> {
    gaps_under(repo, symbol, &[])
}

fn gaps_under(
    repo: &std::path::Path,
    symbol: &str,
    env: &[(&str, &str)],
) -> Vec<serde_json::Value> {
    let doc: serde_json::Value =
        serde_json::from_slice(&impact_with(repo, "json", env).stdout).expect("impact JSON");
    let definition = doc["definitions"]
        .as_array()
        .and_then(|all| all.iter().find(|d| d["symbol"] == symbol))
        .unwrap_or_else(|| panic!("no definition {symbol}: {doc:#}"));
    definition["gaps"].as_array().cloned().unwrap_or_default()
}

#[test]
fn a_callback_handed_to_a_callee_names_the_callee() {
    let tmp = repo(
        &[
            ("app/__init__.py", ""),
            ("app/handlers.py", HANDLERS),
            ("app/bus.py", BUS),
        ],
        &[("app/handlers.py", HANDLERS_CHANGED)],
    );
    let gaps = gaps_of(tmp.path(), "on_event");
    assert_eq!(
        gaps,
        [serde_json::json!({"kind": "passed_as_value", "to": ["bus.register"]})]
    );
    let text = String::from_utf8(impact(tmp.path(), "md").stdout).expect("utf8");
    assert!(
        text.contains("passed as a value to `bus.register`"),
        "{text}"
    );
}

#[test]
fn an_initializer_a_language_calls_says_it_is_constructed_implicitly() {
    let tmp = repo(
        &[("app.go", APP), ("use.go", USE)],
        &[("app.go", APP_CHANGED)],
    );
    let gaps = gaps_of(tmp.path(), "init");
    assert_eq!(
        gaps,
        [serde_json::json!({"kind": "implicitly_constructed"})]
    );
    let text = String::from_utf8(impact(tmp.path(), "md").stdout).expect("utf8");
    assert!(text.contains("constructed implicitly"), "{text}");
}

const TOOLTIPS: &str =
    "export function renderTip(text: string): string {\n  return text.slice(0, 20);\n}\n";
const TOOLTIPS_CHANGED: &str =
    "export function renderTip(text: string): string {\n  return text.slice(0, 40);\n}\n";
const PAGE: &str = "import { renderTip } from './tooltips';\nimport { Tip } from './Tip';\n\nexport function Page() {\n  return (\n    <section>\n      <Tip content={renderTip} />\n    </section>\n  );\n}\n";

#[test]
fn a_value_handed_to_a_component_in_a_returned_group_names_no_return() {
    let tmp = repo(
        &[("src/tooltips.ts", TOOLTIPS), ("src/Page.tsx", PAGE)],
        &[("src/tooltips.ts", TOOLTIPS_CHANGED)],
    );
    let gaps = gaps_of(tmp.path(), "renderTip");
    assert_eq!(gaps, [serde_json::json!({"kind": "passed_as_value"})]);
    let text = String::from_utf8(impact(tmp.path(), "md").stdout).expect("utf8");
    assert!(
        text.contains("passed as a value to a callee the text does not name"),
        "{text}"
    );
    assert!(!text.contains("`return`"), "{text}");
}

#[test]
fn uses_no_binding_settles_are_counted_with_the_ones_beside_a_resolved_call() {
    let tmp = repo(
        &[
            ("lib.py", "def f(a):\n    return a\n"),
            (
                "app.py",
                "from lib import f\n\n\ndef main(y):\n    f(1); y.f(2)\n    y.f(3)\n",
            ),
        ],
        &[("lib.py", "def f(a):\n    return a + 1\n")],
    );
    assert_eq!(
        gaps_of(tmp.path(), "f"),
        [serde_json::json!({
            "kind": "unlanded", "name": "f", "uses": 2,
            "sites": [{"path": "app.py", "line": 6, "via": "call"}]
        })]
    );
}

#[test]
fn files_that_did_not_parse_are_one_gap_counting_them() {
    let go_mod = "module example.com/p\n\ngo 1.22\n";
    let tmp = repo(
        &[
            ("go.mod", go_mod),
            ("p.go", "package p\n\nfunc F() int { return 1 }\n"),
            (
                "q.go",
                "package p\n\nfunc G() int {\n    return F()\n}\n\nfunc Broken( {\n",
            ),
            (
                "r.go",
                "package p\n\nfunc H() int {\n    return F()\n}\n\nfunc Broken2( {\n",
            ),
        ],
        &[("p.go", "package p\n\nfunc F() int { return 2 }\n")],
    );
    assert_eq!(
        gaps_of(tmp.path(), "F"),
        [serde_json::json!({"kind": "unaccounted", "reason": "unparsed", "files": 2})]
    );
}

/// A break between two healthy items sits on its own line: the unread line is named, not the first.
#[test]
fn a_file_that_broke_names_the_line_it_broke_on() {
    let tmp = repo(
        &[("a.rs", "fn ok() {}\n\nfn tail() { ok(); }\n")],
        &[(
            "a.rs",
            "fn ok() {}\n\nfn tail() { ok(); }\n\nfn bad( {\n\nfn z() {}\n",
        )],
    );
    let doc: serde_json::Value =
        serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON");
    assert_eq!(
        doc["coverage"]["unanalysed"]["items"],
        serde_json::json!([{
            "path": "a.rs", "language": "rust", "reason": "parse_partial", "lines": [5]
        }])
    );
}

const LIB: &str = "def f(a):\n    return a\n";
const LIB_CHANGED: &str = "def f(a):\n    return a + 1\n";
const CALLER: &str = "from lib import f\n\n\ndef main():\n    return f(1)\n";

#[test]
fn a_file_the_run_could_not_read_is_named_by_the_search_it_may_hold_a_caller_of() {
    let tmp = repo(
        &[("lib.py", LIB), ("app.py", CALLER)],
        &[("lib.py", LIB_CHANGED)],
    );
    assert_eq!(
        gaps_under(tmp.path(), "f", &[("DIFFCTX_TEST_LOSS", "read_failed:1")]),
        [serde_json::json!({
            "kind": "unaccounted", "reason": "read_failed", "files": 1, "detail": "lib.py"
        })]
    );
}

#[test]
fn a_deadline_stops_the_search_for_that_reason() {
    let tmp = repo(
        &[("lib.py", LIB), ("app.py", CALLER)],
        &[("lib.py", LIB_CHANGED)],
    );
    assert_eq!(
        gaps_under(tmp.path(), "f", &[("DIFFCTX_TEST_LOSS", "deadline:1")]),
        [serde_json::json!({"kind": "stopped", "reasons": ["deadline"]})]
    );
}

#[test]
fn changed_statements_no_definition_holds_are_named_as_runs_of_lines() {
    let tmp = repo(
        &[(
            "cfg.py",
            "def f():\n    return 1\n\n\nregister(f)\nregister(f, 2)\n\nsetup(1)\n",
        )],
        &[(
            "cfg.py",
            "def f():\n    return 1\n\n\nregister(f, 3)\nregister(f, 4)\n\nsetup(2)\n",
        )],
    );
    let doc: serde_json::Value =
        serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON");
    assert_eq!(
        doc["coverage"]["unanalysed"]["items"],
        serde_json::json!([{
            "path": "cfg.py", "language": "python", "reason": "outside_definitions",
            "lines": [5, 6, 8, 8]
        }])
    );
}

fn limits_under_loss(repo: &std::path::Path) -> serde_json::Value {
    let doc: serde_json::Value = serde_json::from_slice(
        &impact_with(repo, "json", &[("DIFFCTX_TEST_LOSS", "read_failed:1")]).stdout,
    )
    .expect("impact JSON");
    doc["coverage"]["limits"].clone()
}

const TWO_PYTHON: [(&str, &str); 2] = [
    ("a.py", "def a():\n    return 1\n"),
    ("b.py", "def b():\n    return 2\n"),
];

#[test]
fn a_family_no_changed_file_belongs_to_is_not_read_so_it_cannot_lose_a_file() {
    let rust = ("src/lib.rs", "pub fn f(a: i64) -> i64 {\n    a\n}\n");
    let rust_changed = ("src/lib.rs", "pub fn f(a: i64) -> i64 {\n    a + 1\n}\n");
    let mut base = TWO_PYTHON.to_vec();
    base.push(rust);
    let tmp = repo(&base, &[rust_changed]);
    assert_eq!(limits_under_loss(tmp.path()), serde_json::Value::Null);

    let note = ("notes.xyz", "#!/usr/bin/env python3\nprint(1)\n");
    let mut base = TWO_PYTHON.to_vec();
    base.push(note);
    let tmp = repo(
        &base,
        &[("notes.xyz", "#!/usr/bin/env python3\nprint(2)\n")],
    );
    assert_eq!(
        limits_under_loss(tmp.path()),
        serde_json::Value::Null,
        "a shebang counts only in a file without an extension"
    );

    let script = ("bin/run", "echo 1\n");
    let mut base = TWO_PYTHON.to_vec();
    base.push(script);
    let tmp = repo(&base, &[("bin/run", "echo 2\n")]);
    assert_eq!(
        limits_under_loss(tmp.path()),
        serde_json::Value::Null,
        "a file without an extension and without a shebang is of no family"
    );
}

#[test]
fn a_run_asked_about_a_subtree_names_the_files_outside_it_and_reads_none() {
    let tmp = repo(
        &[
            ("pkg/lib.py", "def f(a):\n    return a\n"),
            ("other/app.py", "def go(o):\n    return o.f(1)\n"),
        ],
        &[("pkg/lib.py", "def f(a):\n    return a + 1\n")],
    );
    let doc: serde_json::Value =
        serde_json::from_slice(&impact_in(tmp.path(), Some("pkg"), "json", &[]).stdout)
            .expect("impact JSON");
    let gaps = doc["definitions"][0]["gaps"].clone();
    assert_eq!(
        gaps,
        serde_json::json!([{"kind": "outside_scope", "files": 1}]),
        "{doc:#}"
    );
}

#[test]
fn a_run_asked_about_a_subtree_counts_a_file_outside_it_only_when_it_spells_every_word_of_the_name()
{
    let tmp = repo(
        &[
            ("other/a.yaml", "labels: 1\n"),
            ("other/b.yaml", "ref: pod-labels\n"),
            ("other/c.yaml", "pod: 1\n"),
            ("other/d.yaml", "ref: POD-LABELS\n"),
            ("other/e.yaml", "ref: $pod$labels\n"),
            ("pkg/values.yaml", "pod-labels: a\n"),
        ],
        &[("pkg/values.yaml", "pod-labels: b\n")],
    );
    // A cache of its own: a token set outlives the build that stored it.
    let cache = TempDir::new().expect("tempdir");
    let env = [(
        "DIFFCTX_CACHE_DIR",
        cache.path().to_str().expect("utf-8 path"),
    )];
    let doc: serde_json::Value =
        serde_json::from_slice(&impact_in(tmp.path(), Some("pkg"), "json", &env).stdout)
            .expect("impact JSON");
    let outside: Vec<&serde_json::Value> = doc["definitions"][0]["gaps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|gap| gap["kind"] == "outside_scope")
        .collect();
    assert_eq!(
        outside,
        [&serde_json::json!({"kind": "outside_scope", "files": 3})],
        "{doc:#}"
    );
}

fn files_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// The token store is a cache, never a source: a set cut short on disk is read again and not taken
/// for a set with fewer tokens, whose file outside the subtree would then go uncounted.
#[test]
fn a_token_set_cut_short_on_disk_is_read_again_and_the_outside_files_are_still_counted() {
    let tmp = repo(
        &[
            ("other/a.yaml", "labels: 1\n"),
            ("other/b.yaml", "ref: pod-labels\n"),
            ("pkg/values.yaml", "pod-labels: a\n"),
        ],
        &[("pkg/values.yaml", "pod-labels: b\n")],
    );
    let corrupted = |change: &dyn Fn(&str) -> Option<String>, why: &str| {
        let cache = TempDir::new().expect("tempdir");
        let dir = cache.path().to_str().expect("utf-8 path");
        let env = [("DIFFCTX_CACHE_DIR", dir)];
        let run = || impact_in(tmp.path(), Some("pkg"), "json", &env).stdout;
        let warm = run();
        assert!(
            String::from_utf8_lossy(&warm).contains("\"outside_scope\""),
            "the file outside the subtree is counted"
        );
        let stored = files_under(&cache.path().join("diffctx").join("facts").join("tokens"));
        assert!(!stored.is_empty(), "the run stored token sets");
        for path in &stored {
            let text = std::fs::read_to_string(path).expect("a stored set");
            if let Some(cut) = change(&text) {
                std::fs::write(path, cut).expect("write");
            }
        }
        assert_eq!(
            String::from_utf8_lossy(&run()),
            String::from_utf8_lossy(&warm),
            "{why}"
        );
    };
    corrupted(
        &|text| (!text.starts_with("0\n")).then(|| text[..text.len() - 2].to_string()),
        "last token cut mid-word",
    );
    corrupted(
        &|text| (!text.starts_with("0\n")).then(|| text[..text.len() - 1].to_string()),
        "closing newline missing",
    );
    for dropped in 0..3 {
        corrupted(
            &|text| {
                let (count, body) = text.split_once('\n')?;
                let mut tokens: Vec<&str> = body.lines().collect();
                (dropped < tokens.len() && tokens.len() > 1).then(|| {
                    tokens.remove(dropped);
                    format!("{count}\n{}\n", tokens.join("\n"))
                })
            },
            &format!("token line {dropped} missing"),
        );
    }
}

/// A set that decodes is the set, and a set cut inside its last token is none: the tokens of a file
/// are sorted, so a name that sorts last is the token the cut takes.
#[test]
fn a_token_set_on_disk_is_trusted_whole_and_dropped_when_cut_inside_its_last_token() {
    let tmp = repo(
        &[
            ("other/b.yaml", "ref: zebra\n"),
            ("pkg/values.yaml", "zebra: a\n"),
        ],
        &[("pkg/values.yaml", "zebra: b\n")],
    );
    let counts_outside = |stored: &str| {
        let cache = TempDir::new().expect("tempdir");
        let dir = cache.path().to_str().expect("utf-8 path");
        let env = [("DIFFCTX_CACHE_DIR", dir)];
        let run = || impact_in(tmp.path(), Some("pkg"), "json", &env).stdout;
        assert!(String::from_utf8_lossy(&run()).contains("\"outside_scope\""));
        let tokens = cache.path().join("diffctx").join("facts").join("tokens");
        for path in files_under(&tokens) {
            if std::fs::read_to_string(&path).is_ok_and(|text| text == "2\nref\nzebra\n") {
                std::fs::write(&path, stored).expect("write");
            }
        }
        String::from_utf8_lossy(&run()).contains("\"outside_scope\"")
    };
    assert!(
        counts_outside("2\nref\nzebr"),
        "a set cut inside its last token is read again, so the file still spells the name"
    );
    assert!(
        !counts_outside("1\nref\n"),
        "a set that decodes is trusted: the file does not spell the name"
    );
}

/// What a function binds is in force in that function only, unless it declares the name `global`: a
/// call of the same-named module variable in another function is then a use of the alias.
#[test]
fn a_name_a_function_binds_an_alias_to_is_in_force_in_its_body_and_where_it_is_declared_global() {
    let app = |global: &str| {
        format!(
            "from lib import f\n\nh = None\n\n\ndef other():\n    return 1\n\n\ndef m():\n{global}    h = f\n    return h(2)\n\n\ndef use():\n    return h(1)\n"
        )
    };
    let sites = |global: &str| {
        let tmp = repo(
            &[
                ("lib.py", "def f(x):\n    return x\n"),
                ("app.py", app(global).as_str()),
            ],
            &[("lib.py", "def f(x):\n    return x + 1\n")],
        );
        sites_of_unlanded(&gaps_of(tmp.path(), "f"))
    };
    let local = sites("");
    assert!(
        local.contains(&"app.py:12".to_string()),
        "the call of the alias in its own body: {local:?}"
    );
    assert!(
        !local.contains(&"app.py:16".to_string()),
        "the module variable of that name in another function is no alias: {local:?}"
    );
    let global = sites("    global h\n");
    assert!(
        global.contains(&"app.py:13".to_string()) && global.contains(&"app.py:17".to_string()),
        "a name declared global is the alias wherever it is called: {global:?}"
    );
}

/// `Annotated[type, metadata...]` hands its metadata back as values, so a function named there may be
/// called later, however many brackets and calls lie between the name and the `Annotated[` it is in.
#[test]
fn a_function_in_annotated_metadata_is_not_traced_past_nested_brackets_and_calls() {
    let source = |body: &str| {
        format!(
            "from typing import Annotated, Optional\n\n\ndef positive(value):\n    return value {body}\n\n\ndef limit(value):\n    return value {body}\n\n\ndef inert(value):\n    return value {body}\n\n\ndef set_price(price: Annotated[int, table[0], positive]):\n    pass\n\n\ndef set_size(size: Annotated[int, Field(ge=0), limit]):\n    pass\n\n\ndef set_name(name: Optional[inert]):\n    pass\n"
        )
    };
    let tmp = repo(
        &[("main.py", source("> 0").as_str())],
        &[("main.py", source(">= 0").as_str())],
    );
    for name in ["positive", "limit"] {
        assert_eq!(
            gaps_of(tmp.path(), name),
            [serde_json::json!({"kind": "not_traced"})],
            "{name}"
        );
    }
    assert!(
        gaps_of(tmp.path(), "inert").is_empty(),
        "a type position outside `Annotated` is no value"
    );
}

fn missed_paths(repo: &std::path::Path, symbol: &str) -> Vec<String> {
    let doc: serde_json::Value =
        serde_json::from_slice(&impact(repo, "json").stdout).expect("impact JSON");
    let definition = doc["definitions"]
        .as_array()
        .and_then(|all| all.iter().find(|d| d["symbol"] == symbol))
        .unwrap_or_else(|| panic!("no definition {symbol}: {doc:#}"));
    (definition["missed_in"].as_array().into_iter().flatten())
        .map(|file| {
            format!(
                "{}:{}",
                file["path"].as_str().unwrap_or_default(),
                file["reason"].as_str().unwrap_or_default()
            )
        })
        .collect()
}

/// A spelling in a string is listed as not traced unless the same line holds a quoted name that
/// resolved to another definition. A bare name that resolved there, with the byte after it the one
/// before it, is no quoted string.
#[test]
fn a_literal_spelling_stays_listed_beside_a_bare_name_that_resolved_to_another_definition() {
    let tmp = repo(
        &[
            ("pricing.py", "def total(x):\n    return x\n"),
            ("other.py", "def total(x):\n    return x * 2\n"),
            (
                "use.py",
                "from pricing import total\n\n\ndef go():\n    return total(1)\n",
            ),
            (
                "app.py",
                "from other import total\n\n\ndef run(mod, ok):\n    return total if ok else getattr(mod, \"total\")\n",
            ),
        ],
        &[("pricing.py", "def total(x):\n    return x + 1\n")],
    );
    assert_eq!(missed_paths(tmp.path(), "total"), ["app.py:not_traced"]);
}

/// A name too short to be searched as text, spelled only inside a string of a parsed file, is a
/// reflective use no tree reads: nothing calling it is qualified. The same name nobody spells is
/// listed as having no caller.
#[test]
fn a_short_name_spelled_only_inside_a_string_is_not_said_to_have_no_caller() {
    let tmp = repo(
        &[
            (
                "lib.py",
                "def go(x):\n    return x\n\n\ndef tap(x):\n    return x\n",
            ),
            ("app.py", "MESSAGE = \"go\"\n"),
        ],
        &[(
            "lib.py",
            "def go(x):\n    return x + 1\n\n\ndef tap(x):\n    return x + 1\n",
        )],
    );
    assert_eq!(
        gaps_of(tmp.path(), "go"),
        [serde_json::json!({"kind": "name_unsearched", "name": "go"})]
    );
    let doc: serde_json::Value =
        serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON");
    let unlisted: Vec<&str> = (doc["unlisted"]["no_caller"]["items"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| item["symbol"].as_str())
        .collect();
    assert_eq!(unlisted, ["tap"]);
}

const OTHER_FILE_CALLS_INNER: (&str, &str) = ("app.py", "def go(o):\n    return o.inner(1)\n");

fn sites_of_unlanded(gaps: &[serde_json::Value]) -> Vec<String> {
    gaps.iter()
        .filter(|gap| gap["kind"] == "unlanded")
        .flat_map(|gap| gap["sites"].as_array().into_iter().flatten())
        .map(|site| format!("{}:{}", site["path"].as_str().unwrap_or(""), site["line"]))
        .collect()
}

/// A function nested in another exists only while the outer one runs: the `o.inner(1)`
/// of another file is a call of some other `inner`, and a top-level `inner` is where
/// that same call is a use the binding model cannot place.
#[test]
fn a_nested_function_lists_only_the_uses_of_its_own_file_as_unlanded() {
    let nested = repo(
        &[
            (
                "lib.py",
                "def make(prefix):\n    def inner(m):\n        return prefix + m\n\n    return inner\n",
            ),
            OTHER_FILE_CALLS_INNER,
        ],
        &[(
            "lib.py",
            "def make(prefix):\n    def inner(m):\n        return prefix + m.strip()\n\n    return inner\n",
        )],
    );
    assert_eq!(
        sites_of_unlanded(&gaps_of(nested.path(), "inner")),
        ["lib.py:5"]
    );
    let top_level = repo(
        &[
            ("lib.py", "def inner(m):\n    return m\n"),
            OTHER_FILE_CALLS_INNER,
        ],
        &[("lib.py", "def inner(m):\n    return m.strip()\n")],
    );
    assert_eq!(
        sites_of_unlanded(&gaps_of(top_level.path(), "inner")),
        ["app.py:2"]
    );
}

const GADGET: &str = "class Gadget:\n    def run(self):\n        return 1\n\n    def stop(self):\n        return 0\n";
const GADGET_WITHOUT_RUN: &str = "class Gadget:\n    def stop(self):\n        return 0\n";

/// A removed method's callers are read in the base to know that `gadget.run()` was a call
/// of `Gadget.run`. A base read that fails is a loss the row names twice: the file whose
/// read failed, and the stop of the base the row's uses were accounted against. Each base
/// read after the run's own is struck in turn; the cache is off so that every blob is read.
#[test]
fn a_removed_method_names_a_base_read_that_failed_on_its_own_row() {
    let callers: Vec<(String, String)> = (1..=3)
        .map(|k| {
            (
                format!("caller{k}.py"),
                format!(
                    "from gadget import Gadget\n\n\ndef drive{k}():\n    gadget = Gadget()\n    return gadget.run()\n"
                ),
            )
        })
        .collect();
    let mut base: Vec<(&str, &str)> = vec![("gadget.py", GADGET)];
    base.extend(
        callers
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    let tmp = repo(&base, &[("gadget.py", GADGET_WITHOUT_RUN)]);
    let scratch = TempDir::new().expect("tempdir");
    let no_cache = scratch.path().join("no-cache");
    std::fs::write(&no_cache, "").expect("write");
    let no_cache = no_cache.to_str().expect("utf-8 path");
    let (mut stop_named, mut file_named) = (false, false);
    for n in 0..200 {
        let strike = format!("base:{n}");
        let out = diffctx_unclocked()
            .envs([
                ("DIFFCTX_CACHE_DIR", no_cache),
                ("DIFFCTX_TEST_READ_FAULT", strike.as_str()),
            ])
            .current_dir(tmp.path())
            .args([
                "--diff",
                "HEAD~1..HEAD",
                "--mode",
                "impact",
                "-q",
                "-f",
                "json",
            ])
            .output()
            .expect("run diffctx");
        if !String::from_utf8_lossy(&out.stderr).contains("failed on purpose") {
            break;
        }
        let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
            continue;
        };
        let gaps: Vec<&serde_json::Value> = doc["definitions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["change"]["kind"] == "removed" && d["symbol"] == "run")
            .flat_map(|d| d["gaps"].as_array().into_iter().flatten())
            .collect();
        stop_named |= gaps
            .iter()
            .any(|g| g["kind"] == "stopped" && g["reasons"] == serde_json::json!(["read_failed"]));
        file_named |= gaps
            .iter()
            .any(|g| g["kind"] == "unaccounted" && g["reason"] == "read_failed");
    }
    assert!(
        stop_named,
        "no struck base read left a stop on the row of `run`"
    );
    assert!(
        file_named,
        "no struck base read left a lost file on the row of `run`"
    );
}

const PRICING: &str = "def normalize_total(amount):\n    return round(amount, 2)\n";
const PRICING_EDITED: &str = "def normalize_total(amount):\n    return round(amount, 4)\n";
const REPORT: &str = "from shop.pricing import normalize_total\n\n\ndef main():\n    print(normalize_total(3.14159))\n\n\nif __name__ == \"__main__\":\n    main()\n";

fn transcript_over_the_size_cap() -> String {
    let mut text = String::from("{\"text\": \"ran normalize_total on the nightly batch\"}\n");
    let line = format!("{{\"pad\": \"{}\"}}\n", "a".repeat(100));
    while text.len() < 5_100_000 {
        text.push_str(&line);
    }
    text
}

/// A file over the size cap that spells a changed name is listed, not read (fj#205): the
/// run used to take that for a failed read and answer `partial: read_failed` for a
/// one-file commit, with no path to act on.
#[test]
fn a_namer_over_the_size_cap_is_no_failed_read() {
    let transcript = transcript_over_the_size_cap();
    let tmp = repo(
        &[
            ("shop/pricing.py", PRICING),
            ("shop/report.py", REPORT),
            ("logs/session.jsonl", &transcript),
        ],
        &[("shop/pricing.py", PRICING_EDITED)],
    );
    let doc: serde_json::Value =
        serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON");
    assert_eq!(
        claims(&doc),
        ["normalize_total <- shop/report.py"],
        "{doc:#}"
    );
    assert!(!doc.to_string().contains("read_failed"), "{doc:#}");
    assert_eq!(
        doc["definitions"][0]["coverage"]["calls"]["complete"], true,
        "{doc:#}"
    );
    let md = String::from_utf8(impact(tmp.path(), "md").stdout).expect("impact text");
    assert!(!md.contains("read_failed"), "{md}");
}

#[test]
fn an_unread_manifest_is_named_with_why_it_failed() {
    let project = |name: &str| format!("[project]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
    let (core, web) = (project("core"), project("web"));
    let money = "def total(x):\n    return x\n";
    let views = "from core_lib.money import total\n\n\ndef show(x):\n    return total(x)\n";
    let tmp = repo(
        &[
            ("libs/core/pyproject.toml", core.as_str()),
            ("libs/core/core_lib/__init__.py", ""),
            ("libs/core/core_lib/money.py", money),
            ("apps/web/pyproject.toml", web.as_str()),
            ("apps/web/web/__init__.py", ""),
            ("apps/web/web/views.py", views),
            (
                "Dockerfile",
                "FROM python:3.12\nENV PYTHONPATH=/srv/shared\n",
            ),
        ],
        &[(
            "libs/core/core_lib/money.py",
            "def total(x):\n    return x + 0\n",
        )],
    );
    let why = "Dockerfile: PYTHONPATH names /srv/shared, which no COPY places from the repository";
    let gaps = gaps_of(tmp.path(), "total");
    let manifest = gaps.iter().find(|gap| gap["reason"] == "manifest");
    assert_eq!(
        manifest.map(|gap| gap["detail"].as_str()),
        Some(Some(why)),
        "{gaps:?}"
    );
    let md = String::from_utf8(impact(tmp.path(), "md").stdout).expect("impact text");
    assert!(md.contains(why), "{md}");
}

/// A repository of `a.py` (two functions), their callers and `locked.py`, `a.py` rewritten in the
/// working tree.
#[cfg(unix)]
fn locked_repo() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    support::fill_steps(
        tmp.path(),
        &[&[
            (
                "a.py",
                "def alpha():\n    return 1\n\n\ndef beta():\n    return 2\n",
            ),
            (
                "ua.py",
                "from a import alpha\n\n\ndef ua():\n    return alpha()\n",
            ),
            (
                "ub.py",
                "from a import beta\n\n\ndef ub():\n    return beta()\n",
            ),
            ("locked.py", "x = 1\n"),
            ("locked.tsx", "export const x = 1;\n"),
        ]],
    );
    write(
        tmp.path(),
        "a.py",
        "def alpha():\n    return 10\n\n\ndef beta():\n    return 20\n",
    );
    tmp
}

/// What the binary answers with the file `name` unreadable. Root reads it anyway and proves nothing.
#[cfg(unix)]
fn run_with_locked_file(repo: &std::path::Path, name: &str, args: &[&str]) -> std::process::Output {
    use std::os::unix::fs::PermissionsExt;
    let locked = repo.join(name);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let readable = std::fs::read(&locked).is_ok();
    let out = diffctx_unclocked().current_dir(repo).args(args).output();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    assert!(
        !readable,
        "{name} is read whatever its mode: run as a user that is not root"
    );
    out.expect("run diffctx")
}

#[cfg(unix)]
fn impact_with_locked_file(repo: &std::path::Path, name: &str) -> serde_json::Value {
    let args = ["--diff", "--mode", "impact", "-q", "-f", "json"];
    serde_json::from_slice(&run_with_locked_file(repo, name, &args).stdout).expect("impact JSON")
}

#[cfg(unix)]
fn definition_of<'a>(doc: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    doc["definitions"]
        .as_array()
        .and_then(|all| all.iter().find(|d| d["symbol"] == name))
        .unwrap_or_else(|| panic!("no definition {name}: {doc:#}"))
}

/// One file outside the change that the run cannot read may hold a caller of any Python name, so
/// each search names it; none is stopped, and the callers the other files hold are found.
#[cfg(unix)]
#[test]
fn an_unreadable_file_is_named_by_the_searches_it_may_hold_a_caller_of_and_stops_none() {
    let tmp = locked_repo();
    // git would read an unreadable file to see whether it changed, and call it changed when it
    // cannot; the file is outside the change, so git is told not to look: only `a.py` changes.
    support::git(
        tmp.path(),
        &["update-index", "--assume-unchanged", "locked.py"],
    );
    let doc = impact_with_locked_file(tmp.path(), "locked.py");
    for (name, caller) in [("alpha", "ua.py"), ("beta", "ub.py")] {
        let definition = definition_of(&doc, name);
        let rows = definition["rows"].as_array().expect("rows");
        assert!(rows.iter().any(|r| r["path"] == caller), "{doc:#}");
        let gaps = definition["gaps"].as_array().expect("gaps");
        assert!(
            !gaps.iter().any(|g| g["kind"] == "stopped"),
            "{name} stopped: {doc:#}"
        );
        assert!(
            gaps.iter().any(|g| g["kind"] == "unaccounted"
                && g["reason"] == "manifest"
                && g["detail"] == "locked.py: not read: io error: Permission denied (os error 13)"),
            "{name} does not name locked.py and the cause: {doc:#}"
        );
    }
}

/// A changed file the run cannot read costs what it may hold: the searches of its own language name
/// it, those of another language are answered in full, and the callers the other files hold are
/// found for both.
#[cfg(unix)]
#[test]
fn a_changed_file_nobody_can_read_stops_no_definition_beside_it() {
    for (locked, named) in [("locked.py", true), ("locked.tsx", false)] {
        let tmp = locked_repo();
        // git cannot read the file to compare it, so it lists the file as changed.
        let doc = impact_with_locked_file(tmp.path(), locked);
        for (name, caller) in [("alpha", "ua.py"), ("beta", "ub.py")] {
            let definition = definition_of(&doc, name);
            let rows = definition["rows"].as_array().expect("rows");
            assert!(rows.iter().any(|r| r["path"] == caller), "{doc:#}");
            let gaps = definition["gaps"].as_array().cloned().unwrap_or_default();
            assert!(
                !gaps.iter().any(|g| g["kind"] == "stopped"),
                "{name} stopped by {locked}: {doc:#}"
            );
            assert_eq!(
                gaps.iter().any(|g| g.to_string().contains(locked)),
                named,
                "{name} beside {locked}: {doc:#}"
            );
        }
    }
}

/// A file over the cap is unread only for what it spells: a binary and a table that holds none of
/// the changed keys hide no reader, one that spells a key may.
#[test]
fn a_file_over_the_cap_is_unread_only_where_it_spells_a_changed_key() {
    let long = "x".repeat(1_100_000);
    let binary = format!("\0OTTO{long}\nAPI_URL\n");
    let other = format!("{long}\nNOTHING\n");
    let spelling = format!("{long}\nAPI_URL\n");
    let tmp = support::repo(
        &[
            ("settings.yaml", "API_URL: http://a\n"),
            ("app.py", "import os\n\nURL = os.environ[\"API_URL\"]\n"),
            ("assets/face.ttf", &binary),
            ("assets/other.xyz", &other),
            ("assets/spelling.xyz", &spelling),
        ],
        &[("settings.yaml", "API_URL: http://b\n")],
    );
    let out = diffctx_unclocked()
        .current_dir(tmp.path())
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "--mode",
            "impact",
            "-q",
            "-f",
            "json",
        ])
        .output()
        .expect("run diffctx");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("impact JSON");
    assert_eq!(
        doc["coverage"]["unanalysed"]["items"],
        serde_json::json!([{"path": "assets/spelling.xyz", "reason": "too_large"}]),
        "{doc:#}"
    );
}

/// `git grep` keeps searching the other files when it cannot read one, and exits 0 on a match or 1
/// on none: the search answers either way, from the files it could read. A grep that took the
/// unreadable file for a failed search would answer "no match" with an error, so the caller of a
/// name it did not find would read as absent.
#[cfg(unix)]
#[test]
fn a_search_meeting_an_unreadable_file_answers_whether_it_matched_elsewhere_or_not() {
    let tmp = locked_repo();
    let asked = |name: &str| {
        let out = run_with_locked_file(tmp.path(), "locked.py", &["--symbol", name, "-f", "md"]);
        (
            out.status.code(),
            String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned(),
        )
    };
    let (found, text) = asked("alpha");
    assert_eq!(found, Some(0), "{text}");
    assert!(text.contains("called from ua.py"), "{text}");
    assert!(text.contains("locked.py (could not be read)"), "{text}");
    let (absent, text) = asked("absent");
    assert_eq!(absent, Some(1), "{text}");
    assert!(text.contains("no definition of \"absent\" found"), "{text}");
    assert!(text.contains("read_failed"), "{text}");
}

/// A changed file the run cannot read is an honest stop of the whole answer: no definition reads
/// as complete.
#[cfg(unix)]
#[test]
fn a_changed_file_the_run_cannot_read_leaves_no_definition_complete() {
    let tmp = locked_repo();
    let doc = impact_with_locked_file(tmp.path(), "locked.py");
    for name in ["alpha", "beta"] {
        let definition = definition_of(&doc, name);
        assert_eq!(
            definition["coverage"]["calls"]["complete"], false,
            "{doc:#}"
        );
    }
}

/// A queried name has no diff: the section that lists the files naming it says nothing about one.
#[test]
fn a_symbol_answer_names_its_textual_matches_without_mentioning_a_diff() {
    let tmp = repo(
        &[
            ("pkg/__init__.py", ""),
            ("pkg/seed.py", "def seed_rows():\n    return [1]\n"),
            (
                "scripts/check.sh",
                "#!/bin/sh\npython3 - <<'PY'\nfrom pkg.seed import seed_rows\nseed_rows()\nPY\n",
            ),
        ],
        &[],
    );
    let out = diffctx_unclocked()
        .current_dir(tmp.path())
        .args([".", "--symbol", "seed_rows", "-q", "-f", "md"])
        .output()
        .expect("run diffctx");
    let md = String::from_utf8(out.stdout).expect("utf8");
    assert!(md.contains("scripts/check.sh:2 names seed_rows"), "{md}");
    assert!(
        md.contains("Named in code (a textual match, not a resolved binding):"),
        "{md}"
    );
    assert!(!md.contains("outside the diff"), "{md}");
}

/// `DIFFCTX_DISABLE_BUILDERS` changes what the run selects, so it changes the configuration hash the
/// answer names; its spelling does not.
#[test]
fn a_disabled_builder_is_part_of_the_configuration_hash() {
    let tmp = repo(
        &[("a.py", "def f():\n    return 1\n")],
        &[("a.py", "def f():\n    return 2\n")],
    );
    let hash = |disabled: Option<&str>| {
        let mut cmd = diffctx_unclocked();
        cmd.current_dir(tmp.path())
            .args([".", "--diff", "HEAD~1..HEAD", "-q", "-f", "json"]);
        if let Some(list) = disabled {
            cmd.env("DIFFCTX_DISABLE_BUILDERS", list);
        }
        let out = cmd.output().expect("run diffctx");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
        doc["provenance"]["effective_config_hash"]
            .as_str()
            .unwrap_or_else(|| panic!("{doc:#}"))
            .to_string()
    };
    let plain = hash(None);
    let python = hash(Some("python"));
    assert_ne!(plain, python);
    assert_eq!(python, hash(Some(" Python,, ")));
    assert_eq!(plain, hash(Some("")));
}

fn symbol_gap_sites(repo: &std::path::Path, symbol: &str) -> Vec<String> {
    let out = diffctx_unclocked()
        .current_dir(repo)
        .args([".", "--symbol", symbol, "-q", "-f", "json"])
        .output()
        .expect("run diffctx");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("symbol JSON");
    let mut sites: Vec<String> = (doc["definitions"].as_array().into_iter().flatten())
        .flat_map(|definition| {
            sites_of_unlanded(definition["gaps"].as_array().map_or(&[][..], Vec::as_slice))
        })
        .collect();
    sites.sort();
    sites.dedup();
    sites
}

/// A read of a local that is no call is a use the accounting cannot place, and it stays listed
/// wherever it sits in the body: the last spelling of the body ends exactly where the body does, and
/// a same-named local of an inner function hides only the spellings inside that function.
#[test]
fn a_read_of_a_local_is_listed_at_the_end_of_its_body_and_beside_a_hidden_inner_local() {
    let at_the_end = repo(
        &[(
            "m.py",
            "def lone(a):\n    def tax(x):\n        return x\n\n    assert tax\n",
        )],
        &[],
    );
    assert_eq!(
        symbol_gap_sites(at_the_end.path(), "tax"),
        ["m.py:5"],
        "the read ending at the end of the body is a candidate, not out of scope"
    );
    let hidden = repo(
        &[(
            "m.py",
            "def total(items):\n    def tax(x):\n        return x\n\n    def other():\n        def tax(y):\n            return y\n\n        return tax(1)\n\n    assert tax\n    return items\n",
        )],
        &[],
    );
    assert_eq!(
        symbol_gap_sites(hidden.path(), "tax"),
        ["m.py:11"],
        "the call the inner local hides is not listed; the read beside it is"
    );
}

/// A module is used where an import that landed on it spells its name; any other spelling of the
/// name, before the import or after it, is a candidate no import explains.
#[test]
fn a_spelling_of_a_module_is_a_use_only_inside_the_import_that_landed_on_it() {
    let tmp = repo(
        &[
            ("util.py", "def f():\n    return 1\n"),
            ("app.py", "x = util.f()\nimport util\n"),
        ],
        &[],
    );
    assert_eq!(symbol_gap_sites(tmp.path(), "util"), ["app.py:1"]);
}

/// A call of a name the language provides is no call of a definition of that name, unless an import
/// may have bound the name: a glob import may bind any, so the call it could cover stays listed.
#[test]
fn a_call_of_a_builtin_name_stays_listed_beside_a_glob_import_that_may_bind_it() {
    let tmp = repo(
        &[
            ("lib.py", "def len(x):\n    return 1\n"),
            (
                "app.py",
                "from ext import *\n\n\ndef f(a):\n    return len(a)\n",
            ),
            ("plain.py", "def h(a):\n    return len(a)\n"),
        ],
        &[],
    );
    assert_eq!(
        symbol_gap_sites(tmp.path(), "len"),
        ["app.py:5"],
        "the call beside a glob import is a candidate; the one with no import is the builtin"
    );
}

/// A name is a local's declaration only at the local's own site: a read of the same name after a
/// block-scoped local ended is a use no definition explains, and stays listed beside reads that
/// no local of the name covers.
#[test]
fn a_read_after_the_block_of_a_same_named_local_is_listed_not_taken_for_its_declaration() {
    let tmp = repo(
        &[
            (
                "Lib.java",
                "class Lib {\n    static int total(int x) {\n        return x;\n    }\n}\n",
            ),
            (
                "A.java",
                "class A {\n    int one() {\n        int y = total;\n        return y;\n    }\n\n    int two() {\n        int total = 5;\n        return total;\n    }\n\n    int three() {\n        { int total = 1; }\n        return total;\n    }\n\n    int four() {\n        return total;\n    }\n}\n",
            ),
        ],
        &[],
    );
    assert_eq!(
        symbol_gap_sites(tmp.path(), "total"),
        ["A.java:14", "A.java:18", "A.java:3"],
        "the read after the inner block (line 14) is not the declaration on line 13"
    );
}

/// A call through a path is never the call of a closure held in a local of the same name: the local
/// call beside it is no use of the definition, the path call is a candidate no import explains.
#[test]
fn a_call_through_a_path_is_not_taken_for_the_call_of_a_local_closure_of_that_name() {
    let tmp = repo(
        &[
            ("lib.rs", "pub fn read(p: u32) -> u32 {\n    p\n}\n"),
            (
                "app.rs",
                "use ext::*;\n\nfn f() -> u32 {\n    let read = |p: u32| p;\n    let a = read(1);\n    let c = crate::q::read(2);\n    a + c\n}\n",
            ),
        ],
        &[],
    );
    assert_eq!(symbol_gap_sites(tmp.path(), "read"), ["app.rs:6"]);
}

/// A module a named Python project publishes is imported by code outside the snapshot: a read in it
/// of the subject's name may be handed the object, while the same read in a module nothing
/// publishes or imports is cut.
#[test]
fn a_read_in_a_module_a_python_project_publishes_stays_listed_beside_an_unpublished_one() {
    let read = "def g(load):\n    a = load()\n    return a.config\n";
    let tmp = repo(
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"mypkg\"\nversion = \"1\"\n",
            ),
            ("mypkg/__init__.py", ""),
            ("mypkg/lib.py", "def config():\n    return {}\n"),
            ("mypkg/app.py", read),
            ("tools/app.py", read),
        ],
        &[],
    );
    assert_eq!(symbol_gap_sites(tmp.path(), "config"), ["mypkg/app.py:3"]);
}

/// A classic page that loads scripts sees the globals of those it names, so a call of the subject's
/// global in it is no use of it; a page that also imports by a computed name may load any script.
#[test]
fn a_page_that_imports_by_a_computed_name_may_see_a_global_the_scripts_it_names_lack() {
    let tmp = repo(
        &[
            ("lib.js", "function serveShell(x) {\n  return x;\n}\n"),
            ("other.js", "var other = 1;\n"),
            (
                "a.html",
                "<html>\n<body>\n<script src=\"other.js\"></script>\n<script>\nserveShell(1);\n</script>\n</body>\n</html>\n",
            ),
            (
                "b.html",
                "<html>\n<body>\n<script src=\"other.js\"></script>\n<script>\nimport(name);\nserveShell(2);\n</script>\n</body>\n</html>\n",
            ),
        ],
        &[],
    );
    assert_eq!(symbol_gap_sites(tmp.path(), "serveShell"), ["b.html:6"]);
}

#[cfg(unix)]
const TEST_OF_LIB: &str = "from lib import f\n\n\ndef test_f():\n    assert f(1) == 1\n";

/// Every file of the group spells the name: a read of any of them that fails may be one of a caller.
#[cfg(unix)]
fn lib_spellers() -> TempDir {
    repo(
        &[
            ("lib.py", LIB),
            ("app.py", CALLER),
            ("tests/test_lib.py", TEST_OF_LIB),
        ],
        &[("lib.py", LIB_CHANGED)],
    )
}

/// The JSON answers of `HEAD~1..HEAD` with the n-th head blob read of the run failed on purpose,
/// for n = 0, 1, ... until no read is left to fail, of the runs whose limits say a read failed.
/// No disk cache serves a blob, so every read of the run is counted.
#[cfg(unix)]
fn runs_with_a_head_read_struck(
    repo: &std::path::Path,
    env: &[(&str, &str)],
) -> Vec<(usize, serde_json::Value)> {
    let scratch = TempDir::new().expect("tempdir");
    let no_cache = scratch.path().join("no-cache");
    std::fs::write(&no_cache, "").expect("write");
    let no_cache = no_cache.to_str().expect("utf-8 path");
    let mut runs = Vec::new();
    for n in 0..500 {
        let strike = format!("head:{n}");
        let out = diffctx_unclocked()
            .envs(env.iter().copied())
            .envs([
                ("DIFFCTX_CACHE_DIR", no_cache),
                ("DIFFCTX_TEST_READ_FAULT", strike.as_str()),
            ])
            .current_dir(repo)
            .args([
                "--diff",
                "HEAD~1..HEAD",
                "--mode",
                "impact",
                "-q",
                "-f",
                "json",
            ])
            .output()
            .expect("run diffctx");
        if !String::from_utf8_lossy(&out.stderr).contains("failed on purpose") {
            break;
        }
        let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
            continue;
        };
        let recorded = doc["coverage"]["limits"]
            .as_array()
            .is_some_and(|limits| limits.iter().any(|reason| reason == "read_failed"));
        if recorded {
            runs.push((n, doc));
        }
    }
    runs
}

/// The definition of `f` of an answer, when the run reached it: a struck read of `lib.py`
/// itself leaves none.
#[cfg(unix)]
fn definition_f(doc: &serde_json::Value) -> Option<&serde_json::Value> {
    doc["definitions"]
        .as_array()?
        .iter()
        .find(|d| d["symbol"] == "f")
}

#[cfg(unix)]
fn stopped_by_a_read(definition: &serde_json::Value) -> bool {
    definition["gaps"].as_array().is_some_and(|gaps| {
        gaps.iter()
            .any(|g| g["kind"] == "stopped" && g["reasons"] == serde_json::json!(["read_failed"]))
    })
}

/// fj#397, risk 1. A head file of the definition's own cell group whose read fails is excused from
/// stopping the definition because its search names the file in an unaccounted gap. The excuse
/// tests the path alone: a file the search read whole, whose later read (the test link, the
/// caller's lines, discovery) fails, is named by no search, so the definition read complete with
/// the loss only in the run's limits. Each struck read the run records leaves the definition
/// either a gap or not complete.
#[cfg(unix)]
#[test]
fn fj397_a_group_file_read_no_search_names_leaves_no_definition_complete() {
    let tmp = lib_spellers();
    let runs = runs_with_a_head_read_struck(tmp.path(), &[]);
    assert!(
        !runs.is_empty(),
        "no struck head read was recorded as a loss"
    );
    let complete: Vec<String> = runs
        .iter()
        .filter_map(|(n, doc)| {
            let definition = definition_f(doc)?;
            let claims_all = definition["coverage"]["calls"]["complete"] == true
                && definition["gaps"].as_array().is_none_or(Vec::is_empty);
            claims_all.then(|| format!("head read {n}: {definition:#}"))
        })
        .collect();
    assert!(
        complete.is_empty(),
        "a lost head read left a definition complete and gapless: {complete:#?}"
    );
}

/// The environment of a `git` that fails every `git grep` and runs the real one for the rest: a
/// read the answer depends on that no path records, so only the run's own note carries it.
#[cfg(unix)]
fn git_that_fails_grep(dir: &std::path::Path) -> Vec<(String, String)> {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("mkdir");
    let fake = bin.join("git");
    support::fake_git::install(&fake, support::fake_git::FAKE_GIT);
    let real = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("locate git");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let file = |name: &str| dir.join(name).to_string_lossy().into_owned();
    vec![
        ("PATH".into(), path),
        (
            "REAL_GIT".into(),
            String::from_utf8_lossy(&real.stdout).trim().to_string(),
        ),
        ("FAKE_GIT_TARGET".into(), "grep".into()),
        ("FAKE_GIT_MODE".into(), "fail".into()),
        ("FAKE_GIT_PIDS".into(), file("pids")),
        ("FAKE_GIT_CALLS".into(), file("calls")),
    ]
}

/// fj#397, risk 2. A search that fails (`git grep`) notes `read_failed` on the run with no path,
/// and the definition is stopped. When a head read of its own group also fails, `reasons` finds
/// every recorded failure excused and drops that note too: the stop of the definition goes with
/// it. A struck read must leave the stop the note already made.
#[cfg(unix)]
#[test]
fn fj397_a_group_file_read_does_not_hide_a_failed_search_noted_without_a_path() {
    let tmp = lib_spellers();
    let scratch = TempDir::new().expect("tempdir");
    let shim = git_that_fails_grep(scratch.path());
    let env: Vec<(&str, &str)> = shim
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let alone = gaps_under(tmp.path(), "f", &env);
    assert!(
        alone.contains(&serde_json::json!({"kind": "stopped", "reasons": ["read_failed"]})),
        "a failed search alone must stop the definition: {alone:#?}"
    );
    let runs = runs_with_a_head_read_struck(tmp.path(), &env);
    let reached: Vec<_> = runs
        .iter()
        .filter_map(|(n, doc)| Some((n, definition_f(doc)?)))
        .collect();
    assert!(
        !reached.is_empty(),
        "no struck head read was recorded beside the failed search"
    );
    let hidden: Vec<String> = reached
        .iter()
        .filter(|(_, definition)| !stopped_by_a_read(definition))
        .map(|(n, definition)| format!("head read {n}: {definition:#}"))
        .collect();
    assert!(
        hidden.is_empty(),
        "a struck head read hid the stop a failed search made: {hidden:#?}"
    );
}

/// A limit line says "callers not resolved" once: the sentence of a search limit does not
/// open with a second label of its own ("callers not resolved: callers not determined: ...").
#[test]
fn a_limit_line_carries_one_label() {
    let tmp = repo(
        &[
            (
                "app.py",
                "# totals: compute_total\n\n\ndef banner():\n    return 'cart'\n",
            ),
            (
                "cart.py",
                "class Cart:\n    def compute_total(self):\n        return 1\n",
            ),
            (
                "run.py",
                "def run(cart):\n    return cart.compute_total()\n",
            ),
        ],
        &[(
            "cart.py",
            "class Cart:\n    def compute_total(self):\n        return 2\n",
        )],
    );
    let md = String::from_utf8_lossy(
        &impact_with(tmp.path(), "md", &[("DIFFCTX_TEST_LOSS", "read_failed:0")]).stdout,
    )
    .into_owned();
    assert!(md.contains("callers not resolved: "), "{md}");
    assert!(!md.contains("not resolved: callers not determined"), "{md}");
}

/// A run narrowed to a directory the range left alone names that directory and the change
/// elsewhere; it does not blame a clean tree, a binary file or the size cap. Exit 4 stays.
#[test]
fn a_subtree_the_range_left_alone_is_named_as_the_cause() {
    let tmp = repo(
        &[
            ("pkg/a.py", "def a():\n    return 1\n"),
            ("other/b.py", "def b():\n    return 1\n"),
        ],
        &[("other/b.py", "def b():\n    return 2\n")],
    );
    let run = |subtree: Option<&str>, mode: &str| {
        diffctx_unclocked()
            .current_dir(tmp.path().join(subtree.unwrap_or(".")))
            .args([".", "--diff", "HEAD~1..HEAD", "--mode", mode])
            .output()
            .expect("run diffctx")
    };
    for mode in ["pack", "impact", "locate"] {
        assert!(run(None, mode).status.success(), "{mode} from the root");
        let out = run(Some("pkg"), mode);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(4), "{mode}: {stderr}");
        assert!(stderr.contains("no semantic context"), "{mode}: {stderr}");
        assert!(
            stderr.contains("pkg") && stderr.contains("1 file(s) elsewhere"),
            "{mode}: {stderr}"
        );
        for false_cause in ["clean working tree", "binary-only", "size cap"] {
            assert!(!stderr.contains(false_cause), "{mode}: {stderr}");
        }
    }
}

/// A file no parser reads that spells the name keeps the definition's first gap an
/// unaccounted one, so the candidate gap behind it is told from the gap list.
const UNPARSED_SPELLER: (&str, &str) = ("bad.py", "def broken(:\n    o.inner(7)\n");

fn uncalled_inner_with_uses(count: usize) -> TempDir {
    let calls: String = (1..=count)
        .map(|k| format!("def f{k}(o):\n    o.inner({k})\n\n\n"))
        .collect();
    repo(
        &[
            ("lib.py", "def inner(m):\n    return m\n"),
            ("app.py", &calls),
            UNPARSED_SPELLER,
        ],
        &[("lib.py", "def inner(m):\n    return m.strip()\n")],
    )
}

fn definition_under_budget(repo: &std::path::Path, budget: &str) -> serde_json::Value {
    let out = diffctx_unclocked()
        .current_dir(repo)
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "--mode",
            "impact",
            "-q",
            "-f",
            "json",
            "--budget",
            budget,
        ])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("impact JSON")
}

fn unlanded_of(doc: &serde_json::Value) -> Option<serde_json::Value> {
    let gaps = doc["definitions"]
        .as_array()?
        .iter()
        .find(|d| d["symbol"] == "inner")?["gaps"]
        .as_array()?
        .clone();
    gaps.into_iter().find(|g| g["kind"] == "unlanded")
}

/// A cap that binds takes the names of the uses no binding settles before it takes a
/// definition: the count stays, the sites go.
#[test]
fn a_cap_sheds_the_sites_of_a_candidate_gap_and_keeps_its_count() {
    let tmp = uncalled_inner_with_uses(5);
    let named = unlanded_of(&definition_under_budget(tmp.path(), "100000")).expect("unlanded gap");
    assert_eq!(named["uses"], 5);
    assert_eq!(named["sites"].as_array().map(Vec::len), Some(3), "{named}");
    let shed = unlanded_of(&definition_under_budget(tmp.path(), "440")).expect("unlanded gap");
    assert_eq!(shed["uses"], 5, "{shed}");
    assert!(shed.get("sites").is_none(), "{shed}");
}

/// A gap that names every use has nothing to shed: a cap too tight for it takes the
/// definition into the omitted entry whole, never leaves it with a count and no sites.
#[test]
fn a_cap_does_not_shed_the_sites_of_a_gap_that_names_every_use() {
    let tmp = uncalled_inner_with_uses(3);
    let doc = definition_under_budget(tmp.path(), "440");
    assert!(unlanded_of(&doc).is_none(), "{doc:#}");
    let omitted = &doc["omitted"]["definitions"]["items"];
    assert_eq!(omitted[0]["def"]["symbol"], "inner", "{doc:#}");
}

/// A deleted module names its first three importers and counts the rest.
#[test]
fn a_deleted_module_names_three_importers_and_counts_the_others() {
    let models: String = (0..10)
        .map(|k| format!("class Model{k}:\n    name = \"\"\n    id = 0\n\n\n"))
        .collect();
    let users: Vec<(String, String)> = (1..=5)
        .map(|k| {
            (
                format!("app/use{k}.py"),
                format!(
                    "from pkg.schema import Model0\n\n\ndef build{k}():\n    return Model0()\n"
                ),
            )
        })
        .collect();
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path();
    support::init_repo(dir);
    write(dir, "pkg/__init__.py", "");
    write(dir, "pkg/schema.py", &models);
    for (path, text) in &users {
        write(dir, path, text);
    }
    support::commit_all(dir, "initial");
    std::fs::remove_file(dir.join("pkg/schema.py")).expect("delete the module");
    support::commit_all(dir, "drop the schema module");
    let md = String::from_utf8(impact(dir, "md").stdout).expect("markdown");
    assert!(
        md.contains("imported by app/use1.py, app/use2.py, app/use3.py and 2 more"),
        "{md}"
    );
}

/// A file only of a language no cell binds is a generic "no model": the candidate use
/// the definition has is named before it, and the file is counted among the other limits.
#[test]
fn a_candidate_use_is_named_before_a_file_of_a_language_no_cell_binds() {
    let tmp = repo(
        &[
            (
                "cart.py",
                "class Cart:\n    def compute_total(self):\n        return 1\n",
            ),
            (
                "run.py",
                "def run(cart):\n    return cart.compute_total()\n",
            ),
            ("conf.yaml", "hook: compute_total\n"),
        ],
        &[(
            "cart.py",
            "class Cart:\n    def compute_total(self):\n        return 2\n",
        )],
    );
    let md = String::from_utf8(impact(tmp.path(), "md").stdout).expect("markdown");
    assert!(
        md.contains("callers not resolved: possibly called from run.py:2; 1 other limit(s)"),
        "{md}"
    );
}

/// A removed overload is told from the ones its holder kept by its parameters, as an
/// edited one is (gh#1122): the contract it was names the one that went.
#[test]
fn a_removed_overload_is_named_by_its_parameters() {
    let mapper = |second: &str| {
        format!(
            "package a;\n\npublic class Mapper {{\n    public String toData(String name) {{\n        return name;\n    }}\n{second}}}\n"
        )
    };
    let both = mapper(
        "\n    public String toData(String name, int count) {\n        return name + count;\n    }\n",
    );
    let one = mapper("");
    let tmp = repo(
        &[
            ("src/Mapper.java", both.as_str()),
            (
                "src/Use.java",
                "package a;\n\npublic class Use {\n    String go(Mapper m) {\n        return m.toData(\"x\", 2);\n    }\n}\n",
            ),
        ],
        &[("src/Mapper.java", one.as_str())],
    );
    let md = String::from_utf8(impact(tmp.path(), "md").stdout).expect("markdown");
    assert!(
        md.contains("removed_api src/Mapper.java::toData(String name, int count)"),
        "{md}"
    );
}

/// A class that lost a field is changed in its own place: its kind and lines are the
/// head's, whatever row the removed field has.
#[test]
fn a_class_that_lost_a_field_is_listed_as_the_class_it_is_where_it_stands() {
    let tmp = repo(
        &[
            (
                "m.py",
                "\n\nclass Cfg:\n    a: int = 1\n    b: int = 2\n    c: int = 3\n",
            ),
            (
                "u.py",
                "from m import Cfg\n\n\ndef make():\n    return Cfg(1, 2, 3)\n",
            ),
        ],
        &[("m.py", "\n\nclass Cfg:\n    a: int = 1\n    c: int = 3\n")],
    );
    let doc: serde_json::Value =
        serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON");
    let class = doc["definitions"]
        .as_array()
        .and_then(|all| all.iter().find(|d| d["symbol"] == "Cfg"))
        .unwrap_or_else(|| panic!("no definition Cfg: {doc:#}"));
    assert_eq!(class["kind"], "class", "{doc:#}");
    assert_eq!(class["lines"], "3-5", "{doc:#}");
}

/// A field that moved to another class, its old holder's readers still naming it: the
/// removal row is the field's, at the lines it had, and an accessor a reader spells for
/// a field (`getTimeout`) is a possible reader of it.
#[test]
fn a_field_that_moved_is_removed_at_its_old_lines_with_the_readers_a_field_has() {
    let foo = |field: &str| {
        format!("package a;\n\npublic class Foo {{\n    public int one = 1;\n{field}}}\n")
    };
    let bar = |field: &str| format!("package a;\n\npublic class Bar {{\n{field}}}\n");
    let timeout = "    public int timeout = 30;\n";
    let (before, after) = (foo(timeout), foo(""));
    let (bar_before, bar_after) = (bar(""), bar(timeout));
    let tmp = repo(
        &[
            ("src/Foo.java", before.as_str()),
            ("src/Bar.java", bar_before.as_str()),
            (
                "src/Use.java",
                "package a;\n\npublic class Use {\n    int go(Foo f) {\n        return f.timeout;\n    }\n    int via(Foo f) {\n        return f.getTimeout();\n    }\n}\n",
            ),
        ],
        &[
            ("src/Foo.java", after.as_str()),
            ("src/Bar.java", bar_after.as_str()),
        ],
    );
    let md = String::from_utf8(impact(tmp.path(), "md").stdout).expect("markdown");
    assert!(
        md.contains("- src/Foo.java::Foo.timeout (removed; was 5-5)\n  - callers not resolved: possibly called from src/Use.java:8"),
        "{md}"
    );
}

/// Where an impact answer names `symbol`: the kind of its `definitions` row, or `no_caller`
/// when only `unlisted.no_caller` lists it (a definition nothing calls has no row of its own).
fn named_as<'a>(doc: &'a serde_json::Value, symbol: &str) -> Option<&'a str> {
    let row = (doc["definitions"].as_array().into_iter().flatten())
        .find(|d| d["symbol"] == symbol)
        .and_then(|d| d["change"]["kind"].as_str());
    let unlisted = (doc["unlisted"]["no_caller"]["items"]
        .as_array()
        .into_iter()
        .flatten())
    .any(|u| u["symbol"] == symbol);
    row.or(unlisted.then_some("no_caller"))
}

/// A field lifted into a base class that already existed is the same field in another
/// holder: never an addition. Read from outside the range it is an `edited` row; with no
/// reader it is still named, in `unlisted.no_caller`, and not as an `added` row.
#[test]
fn a_field_lifted_into_an_existing_base_is_an_edit_with_or_without_readers() {
    const BEFORE: &str = "class Parameter:\n    name = \"p\"\n\n\nclass Argument(Parameter):\n    kind = 1\n\n\nclass Option(Parameter):\n    flag = 2\n    help = None\n";
    const AFTER: &str = "class Parameter:\n    name = \"p\"\n    help = None\n\n\nclass Argument(Parameter):\n    kind = 1\n\n\nclass Option(Parameter):\n    flag = 2\n";
    const READER: &str =
        "from params import Option\n\n\ndef option(o: Option) -> str:\n    return str(o.help)\n";
    let impact_of = |files: &[(&str, &str)]| -> serde_json::Value {
        let tmp = repo(files, &[("params.py", AFTER)]);
        serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON")
    };
    let doc = impact_of(&[("params.py", BEFORE)]);
    let named = named_as(&doc, "Parameter.help");
    assert!(
        named.is_some_and(|kind| kind != "added"),
        "no reader: {named:?}: {doc:#}"
    );
    let doc = impact_of(&[("params.py", BEFORE), ("page.py", READER)]);
    assert_eq!(
        named_as(&doc, "Parameter.help"),
        Some("edited"),
        "a reader outside the range: {doc:#}"
    );
}

/// A class whose first member is typed by another class names that class at the byte the
/// member starts, past the class's own header: it does not extend it, so a field that
/// moved from the one to the other still left its old holder.
#[test]
fn a_field_that_moved_to_the_class_a_first_member_is_typed_by_is_still_removed() {
    let foo = |field: &str| {
        format!(
            "package a;\n\npublic class Foo {{\n    Bar peer;\n    Bar make() {{ return peer; }}\n{field}}}\n"
        )
    };
    let bar = |field: &str| format!("package a;\n\npublic class Bar {{\n{field}}}\n");
    let timeout = "    public int timeout = 30;\n";
    let (before, after) = (foo(timeout), foo(""));
    let (bar_before, bar_after) = (bar(""), bar(timeout));
    let tmp = repo(
        &[
            ("src/Foo.java", before.as_str()),
            ("src/Bar.java", bar_before.as_str()),
        ],
        &[
            ("src/Foo.java", after.as_str()),
            ("src/Bar.java", bar_after.as_str()),
        ],
    );
    let md = String::from_utf8(impact(tmp.path(), "md").stdout).expect("markdown");
    assert!(
        md.contains("- src/Foo.java::Foo.timeout (removed; was 6-6)"),
        "{md}"
    );
}

/// A Go string constant names a callable only where its package resolves names by string: a
/// lookup in another directory is another package's, and says nothing of this one's strings.
#[test]
fn a_go_string_constant_is_a_possible_call_only_in_a_package_that_looks_names_up() {
    const GO_MOD: &str = "module example.com/app\n\ngo 1.22\n";
    const PRICING: &str = "package pricing\n\ntype Pricing struct{}\n\nfunc (Pricing) Total(items []int) int {\n\treturn len(items)\n}\n";
    const PRICING_CHANGED: &str = "package pricing\n\ntype Pricing struct{}\n\nfunc (Pricing) Total(items []int) int {\n\treturn len(items) + 1\n}\n";
    const LABELS: &str = "package labels\n\nconst Heading = \"Total\"\n";
    const LABELS_LOOKING: &str = "package labels\n\nimport \"reflect\"\n\nconst Heading = \"Total\"\n\nfunc Find(p any, name string) {\n\treflect.ValueOf(p).MethodByName(name).Call(nil)\n}\n";
    const DISPATCH: &str = "package app\n\nimport \"reflect\"\n\nfunc Go(p any, name string) {\n\treflect.ValueOf(p).MethodByName(name).Call(nil)\n}\n";
    let missed = |labels: &str| {
        let tmp = repo(
            &[
                ("go.mod", GO_MOD),
                ("pricing/pricing.go", PRICING),
                ("labels/labels.go", labels),
                ("app/dispatch.go", DISPATCH),
            ],
            &[("pricing/pricing.go", PRICING_CHANGED)],
        );
        let doc: serde_json::Value =
            serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON");
        let definition = doc["definitions"]
            .as_array()
            .and_then(|all| all.iter().find(|d| d["symbol"] == "Total"))
            .unwrap_or_else(|| panic!("no definition Total: {doc:#}"));
        (definition["missed_in"].as_array().into_iter().flatten())
            .filter_map(|file| file["path"].as_str().map(str::to_string))
            .collect::<Vec<_>>()
    };
    assert_eq!(missed(LABELS_LOOKING), ["labels/labels.go"]);
    assert_eq!(missed(LABELS), Vec::<String>::new());
}

/// A field the subclass keeps while the base gains one of the same name is a lift only when the
/// subclass's own copy changed: one whose tokens held (a comment) is no source, so the base's
/// field is new and named nowhere without a reader, and one whose value changed is paired with
/// it and arrives as an edit, named whether or not anything reads it.
#[test]
fn a_kept_subclass_field_pairs_with_the_base_field_only_when_its_own_tokens_changed() {
    const BEFORE: &str = "class Parameter:\n    name = 1\n\n\nclass Option(Parameter):\n    help = None\n    flag = 2\n";
    let after = |base_help: &str, sub_help: &str| {
        format!(
            "class Parameter:\n    name = 1\n{base_help}\n\nclass Option(Parameter):\n{sub_help}    flag = 2\n"
        )
    };
    let impact_of = |head: &str| -> serde_json::Value {
        let tmp = repo(&[("params.py", BEFORE)], &[("params.py", head)]);
        serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON")
    };
    let doc = impact_of(&after("    help = None\n", "    help = None  # doc\n"));
    assert_eq!(
        named_as(&doc, "Parameter.help"),
        None,
        "a comment on the kept copy pairs nothing: {doc:#}"
    );
    let doc = impact_of(&after("    help = None\n", "    help = \"x\"\n"));
    let named = named_as(&doc, "Parameter.help");
    assert!(
        matches!(named, Some("edited" | "no_caller")),
        "a revalued kept copy pairs: {named:?}: {doc:#}"
    );
}

/// A kept subclass field is the source of a base field's lift only when the base field is the
/// copy the subclass held: its value and its annotation are the old ones. A base field of another
/// value, or another type, is a new field, and with no reader it shows no row.
#[test]
fn a_kept_subclass_field_is_lifted_only_into_a_base_field_of_its_old_value_and_type() {
    const BEFORE: &str = "class Parameter:\n    name = 1\n\n\nclass Option(Parameter):\n    help = None\n    flag = 2\n";
    let kind_of_base_field = |base_help: &str| {
        let head = format!(
            "class Parameter:\n    name = 1\n{base_help}\n\nclass Option(Parameter):\n    help = \"x\"\n    flag = 2\n"
        );
        let tmp = repo(&[("params.py", BEFORE)], &[("params.py", head.as_str())]);
        let doc: serde_json::Value =
            serde_json::from_slice(&impact(tmp.path(), "json").stdout).expect("impact JSON");
        let found = doc["definitions"]
            .as_array()
            .and_then(|all| all.iter().find(|d| d["symbol"] == "Parameter.help"))
            .map(|d| d["change"]["kind"].clone());
        (found, doc)
    };
    for (base_help, what) in [
        ("    help = 5\n", "another value"),
        ("    help: int = None\n", "another annotation"),
    ] {
        let (kind, doc) = kind_of_base_field(base_help);
        assert_eq!(kind, None, "{what} is no lift: {doc:#}");
    }
}

/// A read of a file the cells opened that fails is a limit of the run, whichever side it struck
/// and whether or not a search names the file in a gap of its own: the gap says which callers are
/// open, the limit says the run did not finish looking. Every blob read of the run is struck in
/// turn, on each side, and every strike the run reports having made is in the answer's limits.
#[cfg(unix)]
#[test]
fn every_struck_read_of_a_run_is_a_limit_of_it_whichever_side_and_gap_name_the_file() {
    let tmp = lib_spellers();
    let scratch = TempDir::new().expect("tempdir");
    let no_cache = scratch.path().join("no-cache");
    std::fs::write(&no_cache, "").expect("write");
    let no_cache = no_cache.to_str().expect("utf-8 path");
    let (mut struck, mut unrecorded) = (0, Vec::new());
    for side in ["head", "base"] {
        for n in 0..500 {
            let strike = format!("{side}:{n}");
            let out = diffctx_unclocked()
                .envs([
                    ("DIFFCTX_CACHE_DIR", no_cache),
                    ("DIFFCTX_TEST_READ_FAULT", strike.as_str()),
                ])
                .current_dir(tmp.path())
                .args([
                    "--diff",
                    "HEAD~1..HEAD",
                    "--mode",
                    "impact",
                    "-q",
                    "-f",
                    "json",
                ])
                .output()
                .expect("run diffctx");
            if !String::from_utf8_lossy(&out.stderr).contains("failed on purpose") {
                break;
            }
            let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
                continue;
            };
            struck += 1;
            let recorded = doc["coverage"]["limits"]
                .as_array()
                .is_some_and(|limits| limits.iter().any(|reason| reason == "read_failed"));
            if !recorded {
                unrecorded.push(format!("{strike}: {:#}", doc["coverage"]));
            }
        }
    }
    assert!(struck >= 4, "too few struck reads answered: {struck}");
    assert!(
        unrecorded.is_empty(),
        "a lost read is no limit of the run: {unrecorded:#?}"
    );
}
