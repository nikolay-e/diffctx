//! The stop-rule gate for typed key links: of the links the key table draws
//! to a file the change did not touch, how many land on a file the case asks
//! for.
//!
//! Over the cases in the directories `DIFFCTX_KEY_LINK_CASES` names
//! (comma-separated, relative to `tests/cases/diff`; default
//! `infrastructure/keys` and `infrastructure/xlang`, whichever exist), every
//! typed link with exactly one changed endpoint is scored by what sits at the
//! other end: a file holding a required fragment is right, a forbidden one is
//! wrong, anything else is unlabelled and counted apart. A kind with at least
//! `MIN_LINKS` counted links must reach `MIN_PRECISION`, or the test fails.
//! Recall is reported per kind over the cases tagged for it (`xkeys:<kind>`,
//! `xlang:<kind>`). Run with `-- --nocapture` for the table and the wrong
//! links.

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;

#[allow(dead_code)]
mod common;
mod key_cases;
mod support;
use key_cases::{Label, Tally, far_end};
use support::memory::{MemoryRepo, typed_key_links};

const MIN_PRECISION: f64 = 0.85;
/// Below this many counted links a kind is reported, not gated.
const MIN_LINKS: usize = 5;
const KINDS: [&str; 5] = ["env", "image", "route", "table", "proto"];

#[test]
fn typed_key_links_are_precise() {
    let dirs = key_cases::case_dirs(
        "DIFFCTX_KEY_LINK_CASES",
        &["infrastructure/keys", "infrastructure/xlang"],
    );
    let cases = key_cases::load_cases(&dirs);
    assert!(!cases.is_empty(), "no cases under {dirs:?}");

    let mut by_kind: BTreeMap<&'static str, Tally> = BTreeMap::new();
    let mut required: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut reached: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut wrong: Vec<String> = Vec::new();

    for case in &cases {
        let mut links: BTreeMap<
            (&'static str, String, String),
            (String, &'static str, &'static str),
        > = BTreeMap::new();
        for l in typed_key_links(&case.repo) {
            let (a, b) = if l.a <= l.b { (l.a, l.b) } else { (l.b, l.a) };
            links
                .entry((l.kind, a, b))
                .or_insert((l.key, l.a_mechanism, l.b_mechanism));
        }

        let mut hit: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
        for ((kind, a, b), (key, mech_a, mech_b)) in &links {
            let Some(far) = far_end(case, a, b) else {
                continue;
            };
            let label = case.label(far);
            by_kind.entry(kind).or_default().add(label);
            match label {
                Label::Right => {
                    hit.entry(kind).or_default().insert(far.to_string());
                }
                Label::Wrong => wrong.push(format!(
                    "{}: {kind} `{key}` {a} <-> {b} ({mech_a} / {mech_b})",
                    case.name
                )),
                Label::Unlabelled => {}
            }
        }

        let wanted = case.required_files();
        for kind in KINDS {
            let tagged = case
                .test
                .tags
                .iter()
                .any(|t| t == &format!("xkeys:{kind}") || t == &format!("xlang:{kind}"));
            if !tagged {
                continue;
            }
            *required.entry(kind).or_default() += wanted.len();
            *reached.entry(kind).or_default() +=
                hit.get(kind).map_or(0, |h| h.intersection(&wanted).count());
        }
    }

    println!("\ncases: {}", cases.len());
    for kind in KINDS {
        let tally = by_kind.get(kind).copied().unwrap_or_default();
        println!(
            "  {kind:<6} {}  recall {}/{}",
            tally.describe(),
            reached.get(kind).copied().unwrap_or(0),
            required.get(kind).copied().unwrap_or(0)
        );
    }
    println!(
        "  with n of 20-40 links, 0.85 tolerates 3-6 wrong ones: the gate holds, its power is low"
    );
    for line in &wrong {
        println!("  wrong: {line}");
    }

    let failing: Vec<String> = by_kind
        .iter()
        .filter(|(_, t)| {
            t.counted() >= MIN_LINKS && t.precision().is_some_and(|p| p < MIN_PRECISION)
        })
        .map(|(kind, t)| format!("{kind}: {}", t.describe()))
        .collect();
    assert!(
        failing.is_empty(),
        "typed key links below {MIN_PRECISION} precision:\n{}",
        failing.join("\n")
    );
}

fn repo(initial: &[(&str, &str)], changed: &[(&str, &str)]) -> MemoryRepo {
    let files = |pairs: &[(&str, &str)]| -> FxHashMap<String, String> {
        pairs
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()))
            .collect()
    };
    MemoryRepo {
        name: "key_links".to_string(),
        initial_files: files(initial),
        changed_files: files(changed),
    }
}

/// The files the typed key table links `path` to.
fn partners(repo: &MemoryRepo, path: &str) -> BTreeSet<String> {
    typed_key_links(repo)
        .into_iter()
        .filter_map(|l| {
            if l.a == path {
                Some(l.b)
            } else if l.b == path {
                Some(l.a)
            } else {
                None
            }
        })
        .collect()
}

fn names(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|p| p.to_string()).collect()
}

/// One name defined in two units is not a link between them: the units meet
/// only where a file reads the name, and then only the unit the change is in.
#[test]
fn two_definitions_in_two_units_link_only_through_a_reader() {
    let units = [
        ("svc/api/Dockerfile", "FROM python:3.12\n"),
        ("svc/api/.env.example", "SINK_URL=a\n"),
        ("svc/worker/Dockerfile", "FROM python:3.12\n"),
        ("svc/worker/.env.example", "SINK_URL=b\n"),
    ];
    let change = [("svc/api/.env.example", "SINK_URL=c\n")];

    let bare = repo(&units, &change);
    assert_eq!(
        partners(&bare, "svc/api/.env.example"),
        names(&[]),
        "the other unit's definition of the name is no reader of it"
    );

    let mut with_reader = units.to_vec();
    with_reader.push((
        "svc/api/app.py",
        "import os\nSINK = os.environ[\"SINK_URL\"]\n",
    ));
    let with_reader = repo(&with_reader, &change);
    assert_eq!(
        partners(&with_reader, "svc/api/.env.example"),
        names(&["svc/api/app.py"])
    );
    assert!(
        typed_key_links(&with_reader)
            .iter()
            .all(|l| !l.a.starts_with("svc/worker/") && !l.b.starts_with("svc/worker/")),
        "the worker unit holds no reader and takes no link"
    );
}

/// A changed manifest keeps its untouched variables out of the change: the
/// reader of `LEDGER_URL` in the other unit is not brought by a line that adds
/// `RETRY_LIMIT`.
#[test]
fn only_the_keys_on_changed_lines_drive_manifest_links() {
    let manifest = |extra: &str| {
        format!(
            "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: api\nspec:\n  template:\n    spec:\n      containers:\n        - name: api\n          image: registry.example.com/team/api:1\n          env:\n            - name: LEDGER_URL\n              value: http://ledger.internal\n{extra}"
        )
    };
    let before = manifest("");
    let after = manifest("            - name: RETRY_LIMIT\n              value: \"3\"\n");
    let unchanged = [
        ("services/api/Dockerfile", "FROM golang:1.23\nCOPY . /src\n"),
        (
            "services/api/main.go",
            "package main\n\nimport \"os\"\n\nfunc retries() string { return os.Getenv(\"RETRY_LIMIT\") }\n\nfunc main() { _ = retries() }\n",
        ),
        (
            "services/audit/Dockerfile",
            "FROM golang:1.23\nCOPY . /src\n",
        ),
        (
            "services/audit/main.go",
            "package main\n\nimport \"os\"\n\nfunc ledger() string { return os.Getenv(\"LEDGER_URL\") }\n\nfunc main() { _ = ledger() }\n",
        ),
    ];
    let mut initial = unchanged.to_vec();
    initial.push(("services/api/deploy.yaml", before.as_str()));
    let repo = repo(&initial, &[("services/api/deploy.yaml", after.as_str())]);

    let linked = partners(&repo, "services/api/deploy.yaml");
    assert!(
        linked.contains("services/api/main.go"),
        "the added RETRY_LIMIT reaches its reader: {linked:?}"
    );
    assert!(
        typed_key_links(&repo)
            .iter()
            .all(|l| !l.a.starts_with("services/audit/") && !l.b.starts_with("services/audit/")),
        "the untouched LEDGER_URL brings the other unit's reader"
    );
}

/// A `${demo.item-price:10}` placeholder in a Spring properties file, flat or
/// under `demo:`, names the variable `DEMO_ITEMPRICE` of its own unit and no
/// other unit's.
#[test]
fn a_spring_placeholder_links_to_the_variable_of_its_unit() {
    const APPLICATION: &str = "billing/src/main/resources/application.yml";
    let units = [
        (
            "billing/Dockerfile",
            "FROM eclipse-temurin:21\nCOPY . /srv\n",
        ),
        ("billing/.env.example", "DEMO_ITEMPRICE=10\n"),
        (
            "ledger/Dockerfile",
            "FROM eclipse-temurin:21\nCOPY . /srv\n",
        ),
        ("ledger/.env.example", "DEMO_ITEMPRICE=25\n"),
    ];
    for (before, after) in [
        (
            "currency: EUR\n",
            "currency: EUR\ntotal: ${demo.item-price:10}\n",
        ),
        (
            "demo:\n  currency: EUR\n",
            "demo:\n  currency: EUR\n  total: ${demo.item-price:10}\n",
        ),
    ] {
        let mut initial = units.to_vec();
        initial.push((APPLICATION, before));
        let repo = repo(&initial, &[(APPLICATION, after)]);
        assert_eq!(
            partners(&repo, APPLICATION),
            names(&["billing/.env.example"]),
            "placeholder in {after:?}"
        );
    }
}

/// A bare table name is the table of its own unit: the stems migration meets
/// the stems query and not the library schema's, and a bare name in a unit
/// holding no such table meets nothing.
#[test]
fn a_bare_table_name_follows_its_unit_and_never_crosses_schemas() {
    let schemas = [
        ("stems/Dockerfile", "FROM python:3.12\n"),
        ("stems/db/0007.sql", "CREATE TABLE stems.assets (id int);\n"),
        ("stems/app/q.py", "db.execute(\"SELECT id FROM assets\")\n"),
        ("library/Dockerfile", "FROM python:3.12\n"),
        (
            "library/db/0001.sql",
            "CREATE TABLE library.assets (id int);\n",
        ),
        (
            "library/app/q.py",
            "db.execute(\"SELECT id FROM library.assets\")\n",
        ),
        ("reports/Dockerfile", "FROM python:3.12\n"),
        ("reports/q.py", "db.execute(\"SELECT id FROM assets\")\n"),
    ];
    let changing = |path: &str, text: &str| repo(&schemas, &[(path, text)]);

    assert_eq!(
        partners(
            &changing(
                "stems/db/0007.sql",
                "CREATE TABLE stems.assets (id int, path text);\n"
            ),
            "stems/db/0007.sql"
        ),
        names(&["stems/app/q.py"])
    );
    assert_eq!(
        partners(
            &changing(
                "library/db/0001.sql",
                "CREATE TABLE library.assets (id int, title text);\n"
            ),
            "library/db/0001.sql"
        ),
        names(&["library/app/q.py"])
    );
    assert_eq!(
        partners(
            &changing(
                "reports/q.py",
                "db.execute(\"SELECT id, name FROM assets\")\n"
            ),
            "reports/q.py"
        ),
        names(&[])
    );
}

/// `repo` with every untouched initial file carried into the changed tree, as
/// the corpus builder does: the memory diff reads a file absent from
/// `changed_files` as deleted.
fn whole_tree(initial: &[(&str, &str)], changed: &[(&str, &str)]) -> MemoryRepo {
    let mut tree = repo(initial, changed);
    for (path, text) in &tree.initial_files.clone() {
        tree.changed_files
            .entry(path.clone())
            .or_insert_with(|| text.clone());
    }
    tree
}

/// The corpus twin `keys_table_004`: an ALTER in a new migration meets the raw
/// SQL read of its unit. A required fragment missing passes the corpus
/// (gh#444), so this is the only place the link is proved.
#[test]
fn a_new_migration_meets_the_raw_sql_read_of_its_table() {
    let ledger = [
        ("ledger/Dockerfile", "FROM python:3.12-slim\nCOPY . /srv\n"),
        (
            "ledger/migrations/0003_create_entries.sql",
            "CREATE TABLE ledger.entries (id serial PRIMARY KEY, amount numeric);\n",
        ),
        (
            "ledger/repo.py",
            "def balance(db):\n    return db.execute(\"SELECT sum(amount) FROM entries\")\n",
        ),
    ];
    let migration = "ledger/migrations/0004_entries_memo.sql";
    let alter = [(
        migration,
        "ALTER TABLE ledger.entries ADD COLUMN memo text;\n",
    )];

    assert!(partners(&whole_tree(&ledger, &alter), migration).contains("ledger/repo.py"));
}

/// The schemas test again over the whole tree, to tell a link the product
/// misses from a fixture that reads untouched files as deleted.
#[test]
fn a_bare_table_name_follows_its_unit_in_the_whole_tree() {
    let schemas = [
        ("stems/Dockerfile", "FROM python:3.12\n"),
        ("stems/db/0007.sql", "CREATE TABLE stems.assets (id int);\n"),
        ("stems/app/q.py", "db.execute(\"SELECT id FROM assets\")\n"),
        ("library/Dockerfile", "FROM python:3.12\n"),
        (
            "library/db/0001.sql",
            "CREATE TABLE library.assets (id int);\n",
        ),
        (
            "library/app/q.py",
            "db.execute(\"SELECT id FROM library.assets\")\n",
        ),
        ("reports/Dockerfile", "FROM python:3.12\n"),
        ("reports/q.py", "db.execute(\"SELECT id FROM assets\")\n"),
    ];
    let stems = "stems/db/0007.sql";
    let altered = [(stems, "CREATE TABLE stems.assets (id int, path text);\n")];

    assert_eq!(
        partners(&whole_tree(&schemas, &altered), stems),
        names(&["stems/app/q.py"])
    );
}
