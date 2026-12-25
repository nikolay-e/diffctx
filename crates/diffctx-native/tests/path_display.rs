//! A path git lets hold a line break or another control character is one line of
//! Markdown and text output, escaped; the JSON path stays the raw bytes (fj#414).
//!
//! The CLI answers Markdown in `--mode impact` only; the pack's Markdown and text
//! forms are rendered by `artifact::render`, the one renderer the Python door and
//! the MCP server call. No filesystem holds such a name on Windows, so the fixture
//! repository is built in git's index, never in the working tree, and Git for
//! Windows refuses the name there too: the impact tests are Unix-only.

#[cfg(unix)]
mod support;
use _diffctx::artifact::{Format, render};
use diffctx_answer::answer::envelope::Rename;
use diffctx_answer::answer::v2::Listing;
use diffctx_answer::render::{DiffContextOutput, FragmentEntry};
use std::sync::Arc;

const CHANGED: &str = "shop/ch\u{1}anged\nname.py";
const ESCAPED_CHANGED: &str = "shop/ch\\x01anged\\nname.py";

fn assert_one_line_per_path(text: &str, escaped: &str, tail: &str, what: &str) {
    assert!(text.contains(escaped), "{what}: no `{escaped}` in\n{text}");
    assert!(
        !text.lines().any(|line| line.starts_with(tail)),
        "{what}: a path broke its line at `{tail}` in\n{text}"
    );
    assert!(!text.contains('\u{1}'), "{what}: a raw control character");
}

fn pack_naming(path: &str) -> DiffContextOutput {
    let mut pack = DiffContextOutput::empty("repo");
    let listing = || Listing::of(vec![path.to_string()], 0);
    pack.inventory.changed = listing();
    pack.inventory.deleted = listing();
    pack.inventory.lockfiles = listing();
    pack.inventory.ignored = listing();
    pack.inventory.renamed = Listing::of(
        vec![Rename {
            from: path.to_string(),
            to: path.to_string(),
        }],
        0,
    );
    pack.fragments = vec![FragmentEntry {
        path: path.to_string(),
        lines: "1-1".to_string(),
        role: Some("changed".to_string()),
        kind: "function".to_string(),
        symbol: None,
        content: Some(Arc::from("VALUE = 2\n")),
    }];
    pack
}

#[test]
fn a_pack_path_with_control_characters_stays_on_its_line() {
    let pack = pack_naming(CHANGED);
    for (format, name) in [(Format::Md, "pack md"), (Format::Txt, "pack txt")] {
        let text = render(&pack, format);
        assert_one_line_per_path(&text, ESCAPED_CHANGED, "name.py", name);
    }
}

#[cfg(unix)]
mod impact_paths {
    use super::{CHANGED, ESCAPED_CHANGED, assert_one_line_per_path};
    use crate::support::{diffctx_unclocked, git, init_repo};
    use std::path::Path;
    use tempfile::TempDir;

    const CALLER: &str = "shop/we\nird.py";
    const ESCAPED_CALLER: &str = "shop/we\\nird.py";

    fn commit_index(repo: &Path, files: &[(&str, &str)], message: &str) {
        let blobs = TempDir::new().expect("tempdir");
        for (i, (path, content)) in files.iter().enumerate() {
            let blob = blobs.path().join(i.to_string());
            std::fs::write(&blob, content).expect("write blob");
            let hashed = diffctx_snapshot::snapshot::git_command(repo)
                .args(["hash-object", "-w", "--no-filters"])
                .arg(&blob)
                .output()
                .expect("run git");
            assert!(hashed.status.success(), "git hash-object");
            let id = String::from_utf8(hashed.stdout).expect("utf8");
            git(
                repo,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("100644,{},{path}", id.trim()),
                ],
            );
        }
        git(repo, &["commit", "-q", "-m", message]);
    }

    fn impact_repo() -> TempDir {
        let tmp = TempDir::new().expect("tempdir");
        let repo = tmp.path();
        init_repo(repo);
        let caller = "from shop.pricing import total\n\n\ndef summarize(orders):\n    return [total(o.items) for o in orders]\n";
        commit_index(
            repo,
            &[
                (
                    "shop/pricing.py",
                    "def total(items):\n    return sum(i.price for i in items)\n",
                ),
                (CALLER, caller),
                (CHANGED, "def value():\n    return 1\n"),
            ],
            "initial",
        );
        commit_index(
            repo,
            &[
                (
                    "shop/pricing.py",
                    "def total(items):\n    return round(sum(i.price for i in items) * 1.19, 2)\n",
                ),
                (CHANGED, "def value():\n    return 2\n"),
            ],
            "change",
        );
        tmp
    }

    fn impact(repo: &TempDir, format: &str) -> String {
        let out = diffctx_unclocked()
            .current_dir(repo.path())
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
            "impact {format}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("utf8")
    }

    #[test]
    fn an_impact_path_with_control_characters_stays_on_its_line() {
        let tmp = impact_repo();
        let text = impact(&tmp, "md");
        assert_one_line_per_path(&text, ESCAPED_CALLER, "ird.py", "impact md");
        assert_one_line_per_path(&text, ESCAPED_CHANGED, "name.py", "impact md");
    }

    #[test]
    fn the_json_path_is_the_raw_path() {
        let tmp = impact_repo();
        let doc: serde_json::Value =
            serde_json::from_str(&impact(&tmp, "json")).expect("impact JSON");
        let rows = doc["definitions"]
            .as_array()
            .expect("definitions")
            .iter()
            .flat_map(|d| d["rows"].as_array().into_iter().flatten())
            .filter_map(|r| r["path"].as_str());
        let listed = doc["unlisted"]["no_caller"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["path"].as_str());
        let paths: Vec<&str> = rows.chain(listed).collect();
        assert!(paths.contains(&CALLER), "{paths:?}");
        assert!(paths.contains(&CHANGED), "{paths:?}");
    }
}
