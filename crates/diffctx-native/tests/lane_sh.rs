// Shell and SQL callers (#506, shell+SQL lane): each gate pairs the true
// answer with look-alikes that must not join it — a same-named function of
// a script nobody sources, the name in an `echo` argument, a string or a
// comment, a same-named function of another schema, a table named like the
// routine — and a control that has to come back exactly.

use std::collections::BTreeSet;
use std::path::Path;

mod support;
use support::{NO_WALL_DEADLINE, diffctx, repo_steps, set};

fn run(repo: &Path, args: &[&str]) -> serde_json::Value {
    let out = diffctx()
        .current_dir(repo)
        .args(args)
        .args(["-q", "-f", "json", "--timeout", NO_WALL_DEADLINE])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("impact JSON")
}

fn impact(repo: &Path) -> serde_json::Value {
    run(repo, &["--diff", "HEAD~1..HEAD", "--mode", "impact"])
}

fn symbol(repo: &Path, name: &str) -> serde_json::Value {
    run(repo, &[".", "--symbol", name])
}

fn changed<'a>(out: &'a serde_json::Value, path: &str, name: &str) -> &'a serde_json::Value {
    out["definitions"]
        .as_array()
        .expect("changed")
        .iter()
        .find(|c| c["path"] == path && c["symbol"] == name)
        .unwrap_or_else(|| panic!("{path}::{name} not in {out:#}"))
}

/// The callers listed under `path::name`: `path::symbol`, or `path@sites`
/// for one without a name, `possibly … (reason)` for a candidate.
fn callers(out: &serde_json::Value, path: &str, name: &str) -> BTreeSet<String> {
    changed(out, path, name)["rows"]
        .as_array()
        .expect("callers")
        .iter()
        .map(|c| {
            let file = c["path"].as_str().unwrap();
            let at = match c["symbol"].as_str() {
                Some(s) => format!("{file}::{s}"),
                None => {
                    let sites: Vec<String> = c["sites"]
                        .as_array()
                        .map(|s| s.iter().map(ToString::to_string).collect())
                        .unwrap_or_default();
                    format!("{file}@{}", sites.join(","))
                }
            };
            match c["standing"].as_str() {
                Some("candidate") => format!("possibly {at} ({})", c["reason"].as_str().unwrap()),
                _ => at,
            }
        })
        .collect()
}

/// #533: a script that sources a path computed at run time may load any
/// library, so its call is a candidate, and says why.
#[test]
fn a_call_after_a_source_of_a_computed_path_is_a_candidate_that_says_why() {
    let tmp = repo_steps(&[&[
        ("lib.sh", "login() {\n  echo token\n}\n"),
        ("config.sh", "source \"$CONFIG_FILE\"\nlogin\n"),
    ]]);
    let out = symbol(tmp.path(), "login");
    assert_eq!(
        callers(&out, "lib.sh", "login"),
        set(&["possibly config.sh@2 (import_unresolved)"]),
        "{out:#}"
    );
}

/// #533: a file name two libraries carry, behind a directory nothing
/// resolves, is said to be ambiguous rather than bound or dropped; a path
/// relative to the script names one of them.
#[test]
fn a_library_name_two_files_carry_is_said_to_be_ambiguous() {
    let files = [
        ("a/util.sh", "helper() {\n  echo a\n}\n"),
        ("b/util.sh", "helper() {\n  echo b\n}\n"),
        ("c/use.sh", "source \"$ROOT/util.sh\"\nhelper\n"),
        (
            "d/pinned.sh",
            "source \"$(dirname \"$0\")/../a/util.sh\"\nhelper\n",
        ),
    ];
    let tmp = repo_steps(&[&files]);
    let out = symbol(tmp.path(), "helper");
    assert_eq!(
        callers(&out, "a/util.sh", "helper"),
        set(&["d/pinned.sh@2", "possibly c/use.sh@2 (ambiguous_module)"]),
        "{out:#}"
    );
    assert_eq!(
        callers(&out, "b/util.sh", "helper"),
        set(&["possibly c/use.sh@2 (ambiguous_module)"]),
        "{out:#}"
    );
}

/// #533: a library calling a function of another library, which the
/// scripts that source it source beside it, calls it; a script nothing
/// sources calling the same name does not.
#[test]
fn a_library_calls_what_its_sourcing_script_sources_beside_it() {
    let files = [
        ("lib/log-lib.sh", "log() {\n  echo \"$*\" >&2\n}\n"),
        ("lib/util.sh", "tidy() {\n  log \"tidying\"\n}\n"),
        (
            "bin/deploy",
            "#!/bin/bash\nDIR=\"$(dirname \"$0\")/../lib\"\n. \"$DIR/log-lib.sh\"\n. \"$DIR/util.sh\"\ntidy\n",
        ),
        ("lib/orphan.sh", "sweep() {\n  log \"sweeping\"\n}\n"),
    ];
    let tmp = repo_steps(&[&files]);
    let out = symbol(tmp.path(), "log");
    assert_eq!(
        callers(&out, "lib/log-lib.sh", "log"),
        set(&["lib/util.sh::tidy"]),
        "{out:#}"
    );
}

const DISPATCHER: &str = "#!/bin/bash\nfield() { python3 -c \"import json,sys; print(json.load(sys.stdin)[sys.argv[1]])\" \"$1\"; }\ncase \"${1:-}\" in\n  status) echo \"{}\" | field state ;;\n  restart) report ;;\nesac\nreport() {\n  echo ok\n}\n";

const DAEMON: &str = "#!/bin/bash\ndevices_ready() {\n  test -e /dev/null\n}\nfallback_output() {\n  echo \"$1\"\n}\nrestore_output() {\n  echo \"$1\"\n}\nprobe_loopback() {\n  true\n}\nlesson_check() {\n  echo lesson\n}\nunused_fn() {\n  echo never\n}\nmain() {\n  local ok=1\n  if ! devices_ready; then\n    exit 1\n  fi\n  until devices_ready; do sleep 1; done\n  target=\"$(fallback_output \"$chain\")\"\n  probe_loopback || ok=0\n  while true; do\n    if [ -e \"$marker\" ]; then\n      restore_output \"$chain\" && rm -f \"$marker\"\n    fi\n  done\n}\n# unused_fn is kept for later\necho unused_fn\nsudo unused_fn\ncase \"${1:-}\" in\n  lesson) time -p lesson_check; exit ;;\nesac\nmain \"$@\"\n";

/// #541: a call in a `case` arm, a pipeline, an `if`/`until` condition, a
/// command substitution, an `&&`/`||` list or after `time` is a caller, in
/// an extensionless script too; a name in a comment, an `echo` or after
/// `sudo` is not.
#[test]
fn calls_inside_compound_commands_are_callers() {
    let tmp = repo_steps(&[
        &[("bin/call", DISPATCHER), ("bin/daemon.sh", DAEMON)],
        &[
            (
                "bin/call",
                &DISPATCHER
                    .replace("print(json", "print( json")
                    .replace("echo ok", "echo fine"),
            ),
            (
                "bin/daemon.sh",
                &DAEMON
                    .replace("test -e", "test -r")
                    .replace("echo \"$1\"\n}\nrestore", "printf '%s' \"$1\"\n}\nrestore")
                    .replace("echo never", "echo nothing"),
            ),
        ],
    ]);
    let out = impact(tmp.path());
    assert_eq!(
        callers(&out, "bin/call", "field"),
        set(&["bin/call@4"]),
        "{out:#}"
    );
    assert_eq!(
        callers(&out, "bin/call", "report"),
        set(&["bin/call@5"]),
        "{out:#}"
    );
    for name in ["devices_ready", "fallback_output"] {
        assert_eq!(
            callers(&out, "bin/daemon.sh", name),
            set(&["bin/daemon.sh::main"]),
            "{name}: {out:#}"
        );
    }
    assert!(
        out["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["symbol"] != "unused_fn"),
        "{out:#}"
    );
    assert!(
        out["coverage"]["unanalysed"]["items"]
            .as_array()
            .is_none_or(|u| u.iter().all(|f| f["path"] != "bin/call")),
        "an extensionless script read whole is no unanalysed file: {out:#}"
    );
    let daemon = symbol(tmp.path(), "restore_output");
    assert_eq!(
        callers(&daemon, "bin/daemon.sh", "restore_output"),
        set(&["bin/daemon.sh::main"]),
        "{daemon:#}"
    );
    let probe = symbol(tmp.path(), "probe_loopback");
    assert_eq!(
        callers(&probe, "bin/daemon.sh", "probe_loopback"),
        set(&["bin/daemon.sh::main"]),
        "{probe:#}"
    );
    let lesson = symbol(tmp.path(), "lesson_check");
    assert_eq!(
        callers(&lesson, "bin/daemon.sh", "lesson_check"),
        set(&["bin/daemon.sh@38"]),
        "{lesson:#}"
    );
    let unused = symbol(tmp.path(), "unused_fn");
    assert_eq!(
        callers(&unused, "bin/daemon.sh", "unused_fn"),
        set(&[]),
        "{unused:#}"
    );
}

/// #521: tree-sitter-bash breaks on an escaped quote in `"${VAR:=…}"`. By the
/// plan (Rev 17 phase 1: any loss takes a file out of "bound") a broken file
/// that spells the name is hedged, wherever on its lines the name stands; a
/// broken file that does not spell it, and a file that parses, are not.
#[test]
fn a_broken_file_is_hedged_when_it_spells_the_name_and_not_otherwise() {
    let tmp = repo_steps(&[
        &[
            ("lib.sh", "helper() {\n  echo one\n}\n"),
            (
                "a.sh",
                "#!/bin/bash\n: \"${SEL:=input[type=\\\"text\\\"], input[type=\\\"email\\\"]}\"\necho \"$SEL\" helper\n",
            ),
            (
                "b.sh",
                "#!/bin/bash\n: \"${SEL:=input[type=text], input[type=email]}\"\necho \"$SEL\" helper\n",
            ),
            (
                "c.sh",
                "#!/bin/bash\n: \"${SEL:=a[x=\\\"t\\\"], helper[y=\\\"u\\\"]}\"\n",
            ),
            (
                "d.sh",
                "#!/bin/bash\n: \"${SEL:=input[type=\\\"text\\\"], input[type=\\\"email\\\"]}\"\necho \"$SEL\"\n",
            ),
        ],
        &[("lib.sh", "helper() {\n  echo two\n}\n")],
    ]);
    let out = impact(tmp.path());
    let missed: Vec<&str> = changed(&out, "lib.sh", "helper")["missed_in"]
        .as_array()
        .map(|m| m.iter().filter_map(|f| f["path"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(missed, ["a.sh", "c.sh"], "{out:#}");
}

const V1: &str = "CREATE SCHEMA lib;\n\nCREATE FUNCTION lib.refresh_book(target_album UUID) RETURNS INTEGER\nLANGUAGE plpgsql AS $$\nDECLARE\n  n INTEGER;\nBEGIN\n  UPDATE books SET refreshed = now() WHERE album = target_album;\n  GET DIAGNOSTICS n = ROW_COUNT;\n  RETURN n;\nEND;\n$$;\n";
const V2: &str = "CREATE OR REPLACE FUNCTION lib.refresh_all() RETURNS void\nLANGUAGE plpgsql AS $$\nDECLARE\n  album UUID;\nBEGIN\n  FOR album IN SELECT id FROM albums LOOP\n    PERFORM lib.refresh_book(album);\n  END LOOP;\nEND;\n$$;\n\nSELECT lib.refresh_book(b.album_id) FROM books b;\n";
const DECOYS: &str = "-- lib.refresh_book(x) in a comment\nSELECT 'lib.refresh_book(y)' AS s, $tag$lib.refresh_book(z)$tag$ AS t;\nSELECT other.refresh_book(1);\nCREATE TABLE refresh_book (id int);\nINSERT INTO refresh_book (id) VALUES (1);\nDROP FUNCTION IF EXISTS lib.refresh_book(uuid);\n";
const VIEW: &str = "CREATE OR REPLACE VIEW lib.book_view AS\n  SELECT b.id, lib.refresh_book(b.album) AS n FROM books b;\n";
const PROCEDURE: &str = "CREATE PROCEDURE lib.rebuild()\nLANGUAGE plpgsql AS $body$\nBEGIN\n  IF true THEN\n    PERFORM refresh_book(NULL);\n  END IF;\nEND;\n$body$;\n";
const JDBC: &str =
    "class Refresh {\n    static final String SQL = \"SELECT lib.refresh_book(?)\";\n}\n";

fn migrations() -> Vec<(&'static str, &'static str)> {
    vec![
        ("db/V1__fn.sql", V1),
        ("db/V2__use.sql", V2),
        ("db/V4__decoys.sql", DECOYS),
        ("db/V5__view.sql", VIEW),
        ("db/V7__proc.sql", PROCEDURE),
        ("worker/Refresh.java", JDBC),
    ]
}

/// #459: a routine named without its schema is found and has the callers the
/// qualified name has: PL/pgSQL, a view and a top-level statement; an
/// unqualified call is left to the search path; a comment, a string, another
/// schema's routine, a table of that name, a DROP and a JDBC string are none.
#[test]
fn a_sql_routine_is_found_by_its_bare_name_with_its_callers() {
    let files = migrations();
    let tmp = repo_steps(&[&files]);
    let out = symbol(tmp.path(), "refresh_book");
    assert_eq!(
        callers(&out, "db/V1__fn.sql", "refresh_book"),
        set(&[
            "db/V2__use.sql::refresh_all",
            "db/V2__use.sql@12",
            "db/V5__view.sql::book_view",
            "possibly db/V7__proc.sql::rebuild (search_path)",
        ]),
        "{out:#}"
    );
    assert!(
        out["contracts"]["items"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "a query changes no schema: {out:#}"
    );
}
