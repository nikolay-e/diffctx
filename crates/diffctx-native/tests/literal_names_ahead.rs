//! The searches for the literal spellings of changed names run side by side, and
//! the files a literal's lines lie in are parsed together before the first line is
//! read. The answer is the one a single thread gives, with one of those files too
//! large to read.

mod snapshot_fixture;

use std::process::Command;

use serde_json::{Value, json};
use snapshot_fixture::Repo;
use tempfile::TempDir;

/// Of each language.
const HOLDERS: usize = 20;
const UNREADABLE: &str = "app/Blind.py";

fn define(repo: &Repo, value: u32) {
    repo.write(
        "billing.py",
        &format!("def total_due(order):\n    return order + {value}\n"),
    );
    repo.write(
        "scripts/lib.sh",
        &format!("ship_parcel() {{\n  echo {value}\n}}\n"),
    );
}

fn repository() -> Repo {
    let repo = Repo::init();
    for i in 0..HOLDERS {
        // One blob, so that several threads save the same facts.
        repo.write(
            &format!("app/H{i:02}.py"),
            "JOB = register(\"total_due\")\n",
        );
        repo.write(
            &format!("app/H{i:02}.java"),
            &format!(
                "package app;\n\npublic class H{i:02} {{\n    void run() {{\n        Jobs.register(\"total_due\");\n    }}\n}}\n"
            ),
        );
    }
    // Past the largest blob that is read.
    let padding = "# padding\n".repeat(1_700_000);
    repo.write(UNREADABLE, &format!("register(\"total_due\")\n{padding}"));
    // A literal of a template on the first line, a handler on the second.
    repo.write(
        "app/Dial.html",
        "<p>{{ order.total_due() }}</p>\n<button onclick=\"total_due(this)\">due</button>\n",
    );
    repo.write("Makefile", "release:\n\tship_parcel --now\n");
    define(&repo, 1);
    repo.commit("base");
    define(&repo, 2);
    repo.commit("change");
    repo
}

/// The answer about the last commit, without the account of how it was made.
fn answer(repo: &Repo, env: &[(&str, &str)]) -> Value {
    let cache = TempDir::new().expect("a cache directory");
    let mut command = Command::new(env!("CARGO_BIN_EXE_diffctx"));
    for name in diffctx_snapshot::snapshot::REPO_LOCATING_ENV {
        command.env_remove(name);
    }
    let out = command
        .current_dir(repo.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("DIFFCTX_CACHE_DIR", cache.path())
        .env_remove("DIFFCTX_TEST_READ_FAULT")
        .env_remove("DIFFCTX_TEST_DEADLINE_AFTER_POLLS")
        .envs(env.iter().copied())
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-f", "json"])
        .args(["-q", "--timeout", "600", "--budget", "100000"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{env:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut answer: Value = serde_json::from_slice(&out.stdout).expect("a JSON answer");
    let fields = answer.as_object_mut().expect("an object");
    fields.remove("provenance");
    answer
}

fn definition<'a>(answer: &'a Value, symbol: &str) -> &'a Value {
    answer["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|d| d["symbol"] == symbol)
        .unwrap_or_else(|| panic!("no {symbol}: {answer}"))
}

/// Each file the answer lists beside `definition`, with the line it names.
fn missed(definition: &Value) -> Vec<(&str, Option<u64>)> {
    definition["missed_in"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|file| {
            (
                file["path"].as_str().expect("a path"),
                file["lines"][0].as_u64(),
            )
        })
        .collect()
}

#[test]
fn literal_names_read_ahead_answer_as_a_serial_run_does() {
    let repo = repository();
    // A read fault past the last read strikes nothing and keeps the run on one thread.
    let serial = answer(&repo, &[("DIFFCTX_TEST_READ_FAULT", "1000000")]);
    assert_eq!(serial, answer(&repo, &[]));

    let total = definition(&serial, "total_due");
    assert_eq!(
        missed(total).get(..4),
        Some(
            &[
                (UNREADABLE, None),
                // The handler's line: its search comes before the literal's.
                ("app/Dial.html", Some(2)),
                ("app/H00.java", Some(5)),
                ("app/H00.py", Some(1)),
            ][..]
        ),
        "{total}"
    );
    assert_eq!(total["missed_in"][0]["reason"], "too_large", "{total}");
    let held = json!({
        "kind": "unaccounted", "reason": "other_language", "files": 2 * HOLDERS + 1
    });
    let gaps = total["coverage"]["calls"]["gaps"].as_array();
    assert!(gaps.is_some_and(|gaps| gaps.contains(&held)), "{total}");

    let ship = definition(&serial, "ship_parcel");
    assert_eq!(missed(ship), [("Makefile", Some(2))], "{ship}");
}
