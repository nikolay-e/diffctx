// An answer that lost a read says of no definition of that file's language, unhedged,
// that nothing calls it, nor that it names every caller, whichever read of the run
// failed: those after the definition's own search included, which in this repository
// are the reads a removed module and a second language ask for. The other language,
// whose uses the lost file cannot hold, is answered in full.

use std::path::Path;
use std::process::Output;

use serde_json::Value;

mod support;
use support::{commit_all, diffctx_unclocked, init_repo, write};

const UNCALLED: [&str; 3] = ["no_caller", "called_in_diff", "entered_by"];

// Past the reads of any run of this repository.
const MOST_READS: usize = 200;

fn planted(repo: &Path) {
    init_repo(repo);
    for (rel, text) in [
        ("pkg/orphan.py", "def orphan_total(x):\n    return x\n"),
        ("zz/lonely.py", "def lonely_total():\n    return 1\n"),
        ("zz/old_mod.py", "def old_fn():\n    return 1\n"),
        (
            "zz/uses.py",
            "from zz.old_mod import old_fn\n\nprint(old_fn())\n",
        ),
        (
            "web/a.ts",
            "export function price(x: number) {\n  return x;\n}\n",
        ),
        (
            "web/b.ts",
            "import { price } from './a';\nexport const t = price(1);\n",
        ),
    ] {
        write(repo, rel, text);
    }
    commit_all(repo, "base");
    write(
        repo,
        "pkg/orphan.py",
        "def orphan_total(x):\n    return x * 2\n",
    );
    write(
        repo,
        "web/a.ts",
        "export function price(x: number) {\n  return x * 2;\n}\n",
    );
    for module in ["zz/lonely.py", "zz/old_mod.py"] {
        std::fs::remove_file(repo.join(module)).expect("remove the module");
    }
    commit_all(repo, "head");
}

// Ruby has no resolver: the callers of a removed definition are found by name, in
// whichever file spells it.
fn planted_without_a_resolver(repo: &Path) {
    init_repo(repo);
    for (rel, text) in [
        (
            "lib/totals.rb",
            "def old_total\n  1\nend\n\ndef kept_total\n  2\nend\n",
        ),
        (
            "lib/report.rb",
            "require_relative \"totals\"\n\nputs old_total()\n",
        ),
    ] {
        write(repo, rel, text);
    }
    commit_all(repo, "base");
    write(repo, "lib/totals.rb", "def kept_total\n  2\nend\n");
    commit_all(repo, "head");
}

// A cache of its own, so that every run reads what the first one read.
fn run(repo: &Path, cache: &Path, fault: Option<usize>) -> Output {
    let mut command = diffctx_unclocked();
    command
        .current_dir(repo)
        .args([
            ".",
            "--diff",
            "HEAD~1..HEAD",
            "--mode",
            "impact",
            "-f",
            "json",
        ])
        .env("DIFFCTX_CACHE_DIR", cache);
    if let Some(n) = fault {
        command.env("DIFFCTX_TEST_READ_FAULT", n.to_string());
    }
    command.output().expect("spawn diffctx")
}

fn parsed(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).expect("an answer in JSON")
}

fn lost(doc: &Value) -> bool {
    doc["coverage"]["limits"]
        .as_array()
        .is_some_and(|limits| !limits.is_empty())
}

// Every claim about a definition of a `language` file (its extension) with no gap
// beside it: that nothing calls it, or that every caller of it is in view.
fn unhedged(doc: &Value, language: &str) -> Vec<String> {
    let of = |item: &&Value| item["path"].as_str().is_some_and(|p| p.ends_with(language));
    let listed = UNCALLED.iter().flat_map(|key| {
        doc["unlisted"][key]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(of)
            .map(move |item| format!("unlisted.{key}: {}", item["symbol"]))
    });
    let complete = doc["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(of)
        .filter(|d| d["coverage"]["calls"]["complete"] == true)
        .map(|d| format!("definitions: {} with complete calls", d["symbol"]));
    listed.chain(complete).collect()
}

struct Lost {
    n: usize,
    // The extension of the file whose read failed.
    language: String,
    doc: Value,
}

// The answers that lost a read, over runs that each fail one more read of the repository.
fn lost_answers(repo: &Path, caches: &Path) -> Vec<Lost> {
    let mut answers = Vec::new();
    for n in 0.. {
        assert!(n < MOST_READS, "the sweep found no end of the reads");
        let out = run(repo, &caches.join(format!("cache-{n}")), Some(n));
        let stderr = String::from_utf8_lossy(&out.stderr);
        let struck = format!("blob read {n} failed on purpose: ");
        let Some((_, path)) = stderr.split_once(&struck) else {
            break;
        };
        let path = path.lines().next().expect("the file it names");
        let (_, language) = path.rsplit_once('.').expect("a file with an extension");
        if !out.status.success() {
            continue;
        }
        let doc = parsed(&out);
        if lost(&doc) {
            answers.push(Lost {
                n,
                language: language.to_string(),
                doc,
            });
        }
    }
    answers
}

fn call_gaps<'a>(doc: &'a Value, symbol: &str) -> Option<Vec<&'a str>> {
    let definition = doc["definitions"]
        .as_array()?
        .iter()
        .find(|d| d["symbol"] == symbol)?;
    let gaps = definition["coverage"]["calls"]["gaps"].as_array();
    Some(
        gaps.into_iter()
            .flatten()
            .filter_map(|gap| gap["kind"].as_str())
            .collect(),
    )
}

#[test]
fn a_read_lost_after_the_search_leaves_no_unhedged_claim_about_callers() {
    let tmp = tempfile::tempdir().expect("a directory");
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).expect("the repository");
    planted(&repo);

    let clean = run(&repo, &tmp.path().join("cache-clean"), None);
    let clean = parsed(&clean);
    assert!(!lost(&clean), "the clean run lost nothing\n{clean:#}");
    assert_eq!(
        ["py", "ts"].map(|language| unhedged(&clean, language)),
        [
            vec![
                "unlisted.no_caller: \"orphan_total\"".to_string(),
                "definitions: \"old_fn\" with complete calls".to_string(),
            ],
            vec!["definitions: \"price\" with complete calls".to_string()],
        ],
        "without a loss every claim is made\n{clean:#}"
    );

    let answers = lost_answers(&repo, tmp.path());
    for (language, other) in [("py", "ts"), ("ts", "py")] {
        assert!(
            (answers.iter()).any(|a| a.language == language && !unhedged(&a.doc, other).is_empty()),
            "no lost {language} read left a claim about {other} standing"
        );
    }
    let broken: Vec<String> = answers
        .iter()
        .filter_map(|Lost { n, language, doc }| {
            let claims = unhedged(doc, language);
            (!claims.is_empty()).then(|| format!("DIFFCTX_TEST_READ_FAULT={n}: {claims:?}"))
        })
        .collect();
    assert!(
        broken.is_empty(),
        "an answer that lost a read makes a claim it does not hedge\n{}",
        broken.join("\n")
    );
}

#[test]
fn a_removed_definition_found_by_name_says_that_a_read_was_lost() {
    let tmp = tempfile::tempdir().expect("a directory");
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).expect("the repository");
    planted_without_a_resolver(&repo);

    let clean = run(&repo, &tmp.path().join("cache-clean"), None);
    let clean = parsed(&clean);
    assert_eq!(
        call_gaps(&clean, "old_total"),
        Some(vec!["not_traced"]),
        "without a loss nothing stopped the search\n{clean:#}"
    );

    let listed: Vec<(usize, bool)> = lost_answers(&repo, tmp.path())
        .iter()
        .filter_map(|Lost { n, doc, .. }| {
            call_gaps(doc, "old_total").map(|gaps| (*n, gaps.contains(&"stopped")))
        })
        .collect();
    assert!(!listed.is_empty(), "no run that lost a read listed it");
    assert!(
        listed.iter().all(|&(_, stopped)| stopped),
        "(failed read, hedged): {listed:?}"
    );
}

fn deleted_module<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    let modules = doc["deleted_modules"]["items"].as_array()?;
    modules.iter().find(|m| m["path"] == path)
}

#[test]
fn a_definition_folded_into_a_deleted_module_keeps_its_row_when_a_read_is_lost() {
    let tmp = tempfile::tempdir().expect("a directory");
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).expect("the repository");
    planted(&repo);

    let clean = run(&repo, &tmp.path().join("cache-clean"), None);
    let clean = parsed(&clean);
    let module = deleted_module(&clean, "zz/lonely.py");
    assert_eq!(
        module.map(|m| (&m["definitions"], &m["listed"])),
        Some((&Value::from(1), &Value::Null)),
        "without a loss the definition is folded\n{clean:#}"
    );
    assert_eq!(call_gaps(&clean, "lonely_total"), None, "{clean:#}");

    let listed: Vec<(usize, bool)> = lost_answers(&repo, tmp.path())
        .iter()
        .filter(|a| a.language == "py" && deleted_module(&a.doc, "zz/lonely.py").is_some())
        .map(|Lost { n, doc, .. }| {
            let gaps = call_gaps(doc, "lonely_total");
            (*n, gaps.is_some_and(|gaps| gaps.contains(&"stopped")))
        })
        .collect();
    assert!(
        !listed.is_empty(),
        "no run that lost a read named the module"
    );
    assert!(
        listed.iter().all(|&(_, stopped)| stopped),
        "(failed read, hedged): {listed:?}"
    );
}
