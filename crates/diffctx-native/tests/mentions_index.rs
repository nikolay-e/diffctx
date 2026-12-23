// A line's path is asked about only the changed files it can name, so every road by which a
// token names a file has to reach it, among hundreds of files it cannot name.
#![cfg(unix)]

use std::os::unix::fs::symlink;
use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx_unclocked, init_repo, write};

/// Every changed file a line below names, and `run.sh`, which none does.
const NAMED: [(&str, &str); 11] = [
    ("run.sh", "#!/bin/sh\necho run\n"),
    ("apps/deploy.sh", "#!/bin/sh\necho apps\n"),
    ("ops/deploy", "#!/bin/sh\necho ops\n"),
    ("real/t.sh", "#!/bin/sh\necho t\n"),
    ("real/long-name.sh", "#!/bin/sh\necho long\n"),
    ("nix/lib/default.nix", "{ answer = 1; }\n"),
    ("web/widgets/index.js", "module.exports = 1;\n"),
    ("tools/backup.sh", "#!/bin/sh\necho backup\n"),
    ("site/public/img/logo.svg", "<svg></svg>\n"),
    ("pkg/probes", "probe = 1\n"),
    ("scripts/only_here.sh", "#!/bin/sh\necho only\n"),
];

/// The lines that stay as they were: the ones that name a changed file, and beside them
/// the ones that only end like one.
const REFERRERS: [(&str, &str); 12] = [
    (
        "ci/equal.sh",
        "#!/bin/sh\npython jobs/n001/task.py\npython jobs/n003/task.py\n",
    ),
    ("jobs/n002/start.sh", "#!/bin/sh\npython ./task.py\n"),
    ("ci/linked_dir.sh", "#!/bin/sh\nbash link/t.sh\n"),
    ("ci/linked_file.sh", "#!/bin/sh\nbash ./shortcut.sh\n"),
    ("nix/flake.nix", "{ lib = import ./lib; }\n"),
    (
        "ci/web.sh",
        "#!/bin/sh\nnode web/widgets\nnode web/widgets/index.js\n",
    ),
    (
        "ci/installed.sh",
        "#!/bin/sh\n~/.local/bin/deploy\n/usr/local/bin/backup\n",
    ),
    ("site/nav.yaml", "logo: /img/logo.svg\n"),
    ("elsewhere/nav.yaml", "logo: /img/logo.svg\n"),
    ("pkg/load.py", "runner = load(\".probes\")\n"),
    ("ci/word.sh", "#!/bin/sh\nbash only_here.sh\n"),
    (
        "ci/suffix.sh",
        "#!/bin/sh\nbash tools/my-run.sh\nbash my-run.sh\n",
    ),
];

/// `(path, line, target)` of each line that names a changed file by its path.
/// `~/.local/bin/deploy` is how both `apps/deploy.sh` and `ops/deploy` run once
/// installed: the first of the two in the change's order has the line.
const BY_PATH: [(&str, u64, &str); 11] = [
    ("ci/equal.sh", 2, "jobs/n001/task.py"),
    ("ci/equal.sh", 3, "jobs/n003/task.py"),
    ("ci/installed.sh", 2, "apps/deploy.sh"),
    ("ci/installed.sh", 3, "tools/backup.sh"),
    ("ci/linked_dir.sh", 2, "real/t.sh"),
    ("ci/linked_file.sh", 2, "real/long-name.sh"),
    ("ci/web.sh", 3, "web/widgets/index.js"),
    ("jobs/n002/start.sh", 2, "jobs/n002/task.py"),
    ("nix/flake.nix", 1, "nix/lib/default.nix"),
    ("pkg/load.py", 1, "pkg/probes"),
    ("site/nav.yaml", 1, "site/public/img/logo.svg"),
];

const BY_WORD: [(&str, u64, &str); 1] = [("ci/word.sh", 2, "scripts/only_here.sh")];

/// A change of `NAMED` and of twice `jobs` other files: one `task.py` in each of
/// `jobs` directories, and as many scripts of their own name.
fn repository(jobs: usize) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    let changed: Vec<(String, String)> = NAMED
        .iter()
        .map(|(path, text)| ((*path).to_string(), (*text).to_string()))
        .chain((0..jobs).flat_map(|n| {
            [
                (format!("jobs/n{n:03}/task.py"), format!("STEP = {n}\n")),
                (format!("data/d{n:03}.sh"), format!("#!/bin/sh\necho {n}\n")),
            ]
        }))
        .collect();
    for (path, text) in &changed {
        write(repo, path, text);
    }
    for (path, text) in REFERRERS {
        write(repo, path, text);
    }
    symlink("real", repo.join("link")).expect("directory link");
    symlink("real/long-name.sh", repo.join("shortcut.sh")).expect("file link");
    commit_all(repo, "base");
    for (path, text) in &changed {
        write(repo, path, &format!("{text}# changed\n"));
    }
    commit_all(repo, "change");
    tmp
}

fn impact(repo: &Path) -> Value {
    let cache = TempDir::new().expect("cache dir");
    let out = diffctx_unclocked()
        .args([".", "--diff", "HEAD~1..HEAD", "--mode", "impact"])
        .args(["-f", "json", "--budget", "1000000", "-q"])
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache.path())
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("impact JSON")
}

fn rows(doc: &Value, group: &str) -> Vec<(String, u64, String)> {
    let group = &doc["named"][group];
    let mut rows: Vec<(String, u64, String)> = group["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            (
                row["path"].as_str().unwrap_or_default().to_string(),
                row["line"].as_u64().unwrap_or_default(),
                row["target"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert_eq!(group["total"].as_u64(), Some(rows.len() as u64), "{group}");
    rows.sort();
    rows
}

fn expected(rows: &[(&str, u64, &str)]) -> Vec<(String, u64, String)> {
    rows.iter()
        .map(|(path, line, target)| ((*path).to_string(), *line, (*target).to_string()))
        .collect()
}

#[test]
fn every_way_of_naming_a_changed_file_is_found_among_hundreds_of_them() {
    for jobs in [4, 150] {
        let tmp = repository(jobs);
        let doc = impact(tmp.path());
        assert_eq!(rows(&doc, "by_path"), expected(&BY_PATH), "jobs={jobs}");
        assert_eq!(rows(&doc, "by_key"), expected(&BY_WORD), "jobs={jobs}");
    }
}
