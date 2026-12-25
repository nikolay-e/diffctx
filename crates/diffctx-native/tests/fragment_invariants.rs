//! What the fragmenter owes every file the corpus seeds, whatever it chooses
//! to emit: the same bytes fragment the same way twice, and no fragment lies
//! outside the file it was cut from. A fragment past the last line is read as
//! text that is not there, and an answer built on it names a range no reader
//! can open. The 2.0.0 hash snapshot that stood here recorded the fragmenter's
//! own rows; it could say that something moved, never that something was wrong.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::PathBuf;

use serde::Deserialize;
use walkdir::WalkDir;

mod support;
use support::memory::fragment_rows;

#[derive(Deserialize, Default)]
struct Case {
    #[serde(default)]
    repo: Repo,
}

#[derive(Deserialize, Default)]
struct Repo {
    #[serde(default)]
    initial_files: BTreeMap<String, String>,
    #[serde(default)]
    changed_files: BTreeMap<String, String>,
}

fn cases_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("repository root")
        .join("tests")
        .join("cases")
        .join("diff")
}

fn rows_of(path: &str, content: &str) -> String {
    let mut out = String::new();
    for r in fragment_rows(path, content) {
        let _ = writeln!(
            out,
            "{}-{} {} {}",
            r.start_line,
            r.end_line,
            r.kind,
            r.symbol.as_deref().unwrap_or("-")
        );
    }
    out
}

#[test]
fn every_corpus_file_fragments_deterministically_and_inside_itself() {
    let mut files = 0;
    let mut problems = Vec::new();
    for entry in WalkDir::new(cases_dir()).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        if !path.extension().is_some_and(|e| e == "yaml" || e == "yml") {
            continue;
        }
        let raw = fs::read_to_string(path).unwrap();
        let case: Case = diffctx_base::yaml::from_str(&raw)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("?");
        for (file, content) in case
            .repo
            .initial_files
            .iter()
            .chain(&case.repo.changed_files)
        {
            files += 1;
            if rows_of(file, content) != rows_of(file, content) {
                problems.push(format!(
                    "{name}: {file} fragments differently on a second run"
                ));
            }
            let lines = content.split('\n').count() as u32;
            for r in fragment_rows(file, content) {
                if r.start_line < 1 || r.start_line > r.end_line || r.end_line > lines {
                    problems.push(format!(
                        "{name}: {file} has a fragment at {}-{} in a file of {lines} lines",
                        r.start_line, r.end_line
                    ));
                }
            }
        }
    }
    assert!(files > 1000, "the corpus walk found {files} files");
    assert!(
        problems.is_empty(),
        "{} problems; first ten:\n{}",
        problems.len(),
        problems
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
