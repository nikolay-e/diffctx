// What an absence claim rests on follows the tier of the language it is about:
// the heuristic model for a modelled language whose cell is not yet precise,
// nothing at all for one no model reads (`unknowns.rs` holds that side). The
// static count stays closed either way.

use std::path::Path;

use diffctx_resolve::vocabulary::{Absence, RelationKind, absence_strength, family::Family};

mod support;
use support::{diffctx_unclocked, repo};

fn impact(repo: &Path, format: &str) -> String {
    let out = diffctx_unclocked()
        .current_dir(repo)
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
    String::from_utf8(out.stdout).expect("utf8")
}

fn symbol(repo: &Path, name: &str) -> String {
    let out = diffctx_unclocked()
        .current_dir(repo)
        .args(["--symbol", name, "-q", "-f", "md"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8")
}

fn impact_json(repo: &Path) -> serde_json::Value {
    serde_json::from_str(&impact(repo, "json")).expect("json")
}

#[test]
fn an_absence_names_the_bound_of_its_languages_tier() {
    let modelled = [
        repo(
            &[("app/users.py", "def orphan(i):\n    return i\n")],
            &[("app/users.py", "def orphan(i):\n    return i + 1\n")],
        ),
        repo(
            &[(
                "svc/users.go",
                "package svc\n\nfunc Orphan(id int) int {\n\treturn id\n}\n",
            )],
            &[(
                "svc/users.go",
                "package svc\n\nfunc Orphan(id int) int {\n\treturn id + 1\n}\n",
            )],
        ),
    ];
    for tree in &modelled {
        let doc = impact_json(tree.path());
        assert_eq!(doc["summary"]["bound"], "model", "{doc:#}");
        // A zero over the model is the model's finding: its count is never exact.
        assert_eq!(doc["summary"]["callers"]["exact"], false, "{doc:#}");
        let md = impact(tree.path(), "md");
        assert!(
            md.contains("0 caller(s) outside the diff (heuristic model)"),
            "{md}"
        );
        assert!(
            md.contains("Changed, no static caller found among the candidates (heuristic model)"),
            "{md}"
        );
        assert!(!md.contains("nothing calls them"), "{md}");
    }

    let ruby = repo(
        &[(
            "lib/users.rb",
            "class Users\n  def orphan(id)\n    id\n  end\nend\n",
        )],
        &[(
            "lib/users.rb",
            "class Users\n  def orphan(id)\n    id + 1\n  end\nend\n",
        )],
    );
    let doc = impact_json(ruby.path());
    assert!(doc["summary"].get("bound").is_none(), "{doc:#}");
    let md = impact(ruby.path(), "md");
    assert!(md.contains("names in ruby are not resolved"), "{md}");
    assert!(!md.contains("heuristic model"), "{md}");
}

/// The bound follows the changed file's tier, not what became of its search: a file
/// not followed or a definition the search left open still has its zero read as the
/// model's finding, in the JSON and in every line of the text that states one.
#[test]
fn a_tier_two_orphan_states_the_model_bound_however_its_search_ended() {
    let orphans = [
        (
            "deploy/users.yaml",
            "kind: ConfigMap\nmetadata:\n  name: orphan\ndata:\n  retries: \"@\"\n",
        ),
        ("web/index.html", "<div id=\"orphan\">@</div>\n"),
        (
            "infra/main.tf",
            "variable \"orphan\" {\n  type    = number\n  default = @\n}\n",
        ),
        (
            "Dockerfile",
            "FROM alpine\nARG ORPHAN=@\nRUN echo $ORPHAN\n",
        ),
    ];
    for (path, template) in orphans {
        let tree = repo(
            &[(path, &template.replace('@', "1"))],
            &[(path, &template.replace('@', "2"))],
        );
        let doc = impact_json(tree.path());
        assert_eq!(doc["summary"]["callers"]["n"], 0, "{path}: {doc:#}");
        assert_eq!(doc["summary"]["bound"], "model", "{path}: {doc:#}");
        let md = impact(tree.path(), "md");
        for line in md.lines().filter(|l| {
            ["no caller found", "0 caller(s)", "nothing calls them"]
                .iter()
                .any(|claim| l.contains(claim))
        }) {
            assert!(line.contains("(heuristic model)"), "{path}: {md}");
        }
    }
}

/// A file no tier names has no absence to state, however its search ended: a changed
/// definition outside any tracked one, or a file not followed, names the file as
/// unresolved and no line says that nothing calls it.
#[test]
fn a_tier_three_orphan_claims_no_absence_however_its_search_ended() {
    let claim = regex::Regex::new(r"no (static )?callers? found|0 caller\(s\)|nothing calls them")
        .expect("regex");
    let orphans = [
        (
            "lib/users.ex",
            "defmodule Users do\n  def orphan(i), do: i + @\nend\n",
        ),
        ("conf/app.toml", "[orphan]\nretries = @\n"),
    ];
    for (path, template) in orphans {
        let tree = repo(
            &[(path, &template.replace('@', "1"))],
            &[(path, &template.replace('@', "2"))],
        );
        let doc = impact_json(tree.path());
        assert!(doc["summary"].get("bound").is_none(), "{path}: {doc:#}");
        let md = impact(tree.path(), "md");
        assert!(
            md.contains(&format!("callers unresolved for `{path}`")),
            "{path}: {md}"
        );
        if let Some(line) = md.lines().find(|l| claim.is_match(l)) {
            panic!("{path}: {line}\n{md}");
        }
    }
}

/// An answer that speaks of no tier counts no caller exactly: a deleted module or an
/// edited document no model reads has callers nobody searched for (fj#499).
#[test]
fn a_tier_three_only_answer_never_counts_its_callers_exactly() {
    let deleted = repo(
        &[
            (
                "lib/users.ex",
                "defmodule Users do\n  def orphan(i), do: i + 1\nend\n",
            ),
            ("lib/use.exs", "x = Users.orphan(1)\n"),
        ],
        &[],
    );
    support::git(deleted.path(), &["rm", "-q", "lib/users.ex"]);
    support::commit_all(deleted.path(), "drop the module");
    let edited = repo(&[("NOTES.md", "# a\n")], &[("NOTES.md", "# b\n")]);
    for tree in [deleted, edited] {
        let doc = impact_json(tree.path());
        assert_eq!(doc["summary"]["callers"]["n"], 0, "{doc:#}");
        assert_eq!(doc["summary"]["callers"]["exact"], false, "{doc:#}");
    }
}

/// The heading of definitions nothing was found to call, the scope cut by a withheld
/// file, carries the model bound of the header: a Go zero is the model's (fj#499).
#[test]
fn an_unreached_definition_beside_a_withheld_file_states_the_model_bound() {
    let orphan =
        |k: u32| format!("package svc\n\nfunc Orphan(id int) int {{\n\treturn id + {k}\n}}\n");
    let tree = repo(
        &[
            (".diffctx/ignore", "secret/\n"),
            ("svc/users.go", &orphan(1)),
        ],
        &[("svc/users.go", &orphan(2)), ("secret/s.txt", "x\n")],
    );
    let md = impact(tree.path(), "md");
    let heading = md
        .lines()
        .find(|l| l.starts_with("Changed, no caller found"))
        .unwrap_or_else(|| panic!("no heading\n{md}"));
    assert!(heading.contains("(heuristic model)"), "{md}");
}

/// A deleted module no tier reads is named unresolved beside a modelled count, and
/// the answer is never empty: a file still calls it (fj#408, fj#499).
#[test]
fn a_deleted_unmodelled_module_beside_a_modelled_change_is_named() {
    let discount = |k: u32| format!("def compute_discount_total(x):\n    return x + {k}\n");
    let tree = repo(
        &[
            (
                "lib/users.ex",
                "defmodule Users do\n  def orphan(i), do: i + 1\nend\n",
            ),
            ("lib/use.exs", "x = Users.orphan(1)\n"),
            ("a.py", &discount(1)),
        ],
        &[],
    );
    support::git(tree.path(), &["rm", "-q", "lib/users.ex"]);
    support::write(tree.path(), "a.py", &discount(2));
    support::commit_all(tree.path(), "drop the module");
    let md = impact(tree.path(), "md");
    assert!(md.contains("callers unresolved for `lib/users.ex`"), "{md}");
    assert_eq!(impact_json(tree.path())["empty"], false, "{md}");
}

/// The bound is the answer's basis, not a property of an empty list: one resolved
/// caller leaves the count a model finding, in the words and in the JSON.
#[test]
fn a_resolved_caller_leaves_the_model_bound_on_the_count() {
    let rates = |k: u32| format!("def quote(x):\n    return x * {k}\n");
    let python = repo(
        &[
            ("app/__init__.py", ""),
            ("app/rates.py", &rates(2)),
            (
                "app/api.py",
                "from app.rates import quote\n\n\ndef handler(x):\n    return quote(x)\n",
            ),
        ],
        &[("app/rates.py", &rates(3))],
    );
    let doc = impact_json(python.path());
    assert_eq!(doc["summary"]["callers"]["n"], 1, "{doc:#}");
    assert_eq!(doc["summary"]["callers"]["exact"], false, "{doc:#}");
    assert_eq!(doc["summary"]["bound"], "model", "{doc:#}");
    let search = &doc["definitions"][0]["coverage"]["calls"];
    assert_eq!(search["complete"], true, "{doc:#}");
    let md = impact(python.path(), "md");
    assert!(
        md.contains("1 caller(s) outside the diff (heuristic model)"),
        "{md}"
    );
}

/// Two classes define `speak`; only the one the annotation names has a caller.
/// The other's row must not read as a bare definition: its absence is the model's.
#[test]
fn a_definition_with_no_caller_under_a_model_bound_says_so() {
    let source = "class Cat:\n    def speak(self):\n        pass\n\n\nclass Robot:\n    def speak(self):\n        pass\n\n\ndef talk(speaker: Cat) -> None:\n    speaker.speak()\n\n\ntalk(Robot())\n";
    let wrong_annotation = repo(&[("main.py", "")], &[("main.py", source)]);
    let md = symbol(wrong_annotation.path(), "speak");
    let marker = "  - no static caller found among the candidates (heuristic model)";
    let lines: Vec<&str> = md.lines().collect();
    let row = |header: &str| {
        lines
            .iter()
            .position(|l| *l == header)
            .unwrap_or_else(|| panic!("no row {header}\n{md}"))
    };
    assert_eq!(lines[row("- main.py::speak (7-8)") + 1], marker, "{md}");
    assert!(
        lines[row("- main.py::speak (2-3)") + 1].contains("called from main.py::talk"),
        "{md}"
    );
    assert_eq!(md.matches(marker).count(), 1, "{md}");
}

/// A module a `CronWorkflow` names by value (gh#328): the value is listed as text, never
/// counted as a caller, instead of the answer ending at "0 caller(s)".
#[test]
fn a_module_named_by_a_yaml_value_lists_the_value_as_text() {
    let cron = "kind: CronWorkflow\nspec:\n  arguments:\n    parameters:\n      - {name: control, value: foo_check}\n";
    let tree = repo(
        &[("controls/foo_check.py", "LIMIT = 5\n")],
        &[("deploy/cron-foo-check.yaml", cron)],
    );
    let md = symbol(tree.path(), "foo_check");
    assert!(md.contains("0 caller(s)"), "{md}");
    assert!(md.contains("Named in code"), "{md}");
    assert!(
        md.contains("  - deploy/cron-foo-check.yaml:5 names controls/foo_check.py\n"),
        "{md}"
    );
}

/// A reader of a renamed Terraform variable may spell the name the variable left: its
/// hit is not labelled as the new name's.
#[test]
fn a_hit_for_a_renamed_definition_does_not_claim_the_new_spelling() {
    let module = |name: &str| format!("variable \"{name}\" {{\n  type = number\n}}\n");
    let tree = repo(
        &[
            ("modules/db/main.tf", &module("db_port")),
            (
                "live/prod/terragrunt.hcl",
                "inputs = {\n  db_port = 5432\n}\n",
            ),
        ],
        &[("modules/db/main.tf", &module("port"))],
    );
    let md = impact(tree.path(), "md");
    assert!(
        md.contains("  - live/prod/terragrunt.hcl:2 names var.port or the name it left "),
        "{md}"
    );
}

/// The families the engine reads and the README's tiers are two tables: a
/// family a tier row does not name would answer with a model and be told it
/// has none.
#[test]
fn every_family_the_engine_reads_has_a_tier_row() {
    let sample = |family: Family| match family {
        Family::Python => "a.py",
        Family::TypeScript => "a.ts",
        Family::Rust => "a.rs",
        Family::Kotlin => "a.kt",
        Family::Java => "a.java",
        Family::Go => "a.go",
        Family::Php => "a.php",
        Family::C => "a.c",
        Family::Config => "a.yaml",
        Family::Terraform => "a.tf",
        Family::Dockerfile => "Dockerfile",
        Family::Shell => "a.sh",
        Family::Swift => "a.swift",
        Family::Sql => "a.sql",
    };
    for family in Family::ALL {
        let path = sample(family);
        assert!(
            family == Family::Config || family.has_path(path),
            "{path} is no file of {}",
            family.name()
        );
        assert_ne!(
            absence_strength(path, RelationKind::Calls),
            Absence::Never,
            "{} has no row in TIERS",
            family.name()
        );
    }
}

/// The README's Tier 1 and 2 languages, one file each, keep a bound; a language
/// no row names claims none. A misspelled name in the tier table would drop a
/// language to "never" without any answer failing.
#[test]
fn every_tiered_language_has_a_bound_and_an_untiered_one_none() {
    let tiered = [
        "a.py",
        "a.ts",
        "a.tsx",
        "a.js",
        "a.jsx",
        "a.rs",
        "a.kt",
        "a.go",
        "a.java",
        "a.php",
        "a.c",
        "a.cpp",
        "a.swift",
        "a.sql",
        "a.sh",
        "a.zsh",
        "a.yaml",
        "a.tf",
        "Dockerfile",
        "a.html",
        "a.astro",
    ];
    for path in tiered {
        assert_eq!(
            absence_strength(path, RelationKind::Calls),
            Absence::Modelled,
            "{path}"
        );
    }
    for path in ["a.rb", "a.cs", "a.scala", "notes.md", "a.json"] {
        assert_eq!(
            absence_strength(path, RelationKind::Calls),
            Absence::Never,
            "{path}"
        );
    }
}
