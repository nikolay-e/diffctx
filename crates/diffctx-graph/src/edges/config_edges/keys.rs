//! The key table as an edge builder: the typed links of `crate::keytable`
//! drawn as graph edges, and its counterparts of a change as discovery.

use std::path::{Path, PathBuf};

use rustc_hash::FxHashMap;

use super::super::EdgeDict;
use super::super::base::{EdgeBuilder, add_edge};
use crate::keytable::{Table, related_files};
use diffctx_base::types::Fragment;

pub(super) struct KeyTableEdgeBuilder;

impl EdgeBuilder for KeyTableEdgeBuilder {
    fn is_key_table(&self) -> bool {
        true
    }

    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        self.build_deciding(fragments, repo_root).0
    }

    fn build_deciding(
        &self,
        fragments: &[Fragment],
        repo_root: Option<&Path>,
    ) -> (EdgeDict, Vec<(String, String)>) {
        let table = Table::from_fragments(fragments, repo_root);
        let mut ruled_on = table.ruled_on_pairs();
        ruled_on.extend(table.untyped_spellings(fragments));
        let mut edges = EdgeDict::default();
        let mut reported = 0u64;
        for (n, pair) in table.live_links().into_iter().enumerate() {
            if !diffctx_snapshot::resource::poll_emissions(n, 64, edges.len() as u64, &mut reported)
            {
                break;
            }
            let link = table.link(&pair);
            let (src, dst, forward, reverse_factor) =
                (link.src, link.dst, link.forward, link.reverse_factor);
            match link.src_depends {
                Some(true) => add_edge(&mut edges, src, dst, forward, reverse_factor),
                Some(false) => add_edge(&mut edges, dst, src, forward, reverse_factor),
                None => {
                    add_edge(&mut edges, src, dst, forward, reverse_factor);
                    add_edge(&mut edges, dst, src, forward, reverse_factor);
                }
            }
        }
        (edges, ruled_on)
    }

    fn discover_related_files(
        &self,
        changed: &[PathBuf],
        candidates: &[PathBuf],
        repo_root: Option<&Path>,
        file_cache: Option<&FxHashMap<PathBuf, String>>,
    ) -> Vec<PathBuf> {
        related_files(changed, candidates, repo_root, file_cache)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(files: &[(&str, &str)]) -> FxHashMap<PathBuf, String> {
        files
            .iter()
            .map(|(p, c)| (PathBuf::from(p), (*c).to_string()))
            .collect()
    }

    fn discovered(changed: &[&str], files: &[(&str, &str)]) -> Vec<String> {
        let all: Vec<PathBuf> = files.iter().map(|(p, _)| PathBuf::from(p)).collect();
        let changed: Vec<PathBuf> = changed.iter().map(PathBuf::from).collect();
        KeyTableEdgeBuilder
            .discover_related_files(&changed, &all, Some(Path::new(".")), Some(&cache(files)))
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect()
    }

    fn discovered_with(diff: &str, changed: &[&str], files: &[(&str, &str)]) -> Vec<String> {
        let lines = diffctx_base::changed_lines::ChangedLines::from_diff(diff);
        diffctx_snapshot::resource::with_changed_lines(Some(std::sync::Arc::new(lines)), || {
            discovered(changed, files)
        })
    }

    const UNTOUCHED: &[(&str, &str)] = &[
        ("svc/api/Dockerfile", "FROM python:3.12\n"),
        ("svc/api/.env.example", "DB_URL=x\nTTL=60\n"),
        ("svc/api/app.py", "import os\nT = os.environ[\"TTL\"]\n"),
        ("svc/worker/Dockerfile", "FROM python:3.12\n"),
        (
            "svc/worker/app.py",
            "import os\nD = os.environ[\"DB_URL\"]\n",
        ),
    ];

    #[test]
    fn a_removed_key_still_brings_its_readers() {
        let diff = "diff --git a/svc/api/.env.example b/svc/api/.env.example\n--- a/svc/api/.env.example\n+++ b/svc/api/.env.example\n@@ -2 +1,0 @@\n-TTL=60\n";
        let after: Vec<(&str, &str)> = UNTOUCHED
            .iter()
            .map(|(p, c)| {
                (
                    *p,
                    if *p == "svc/api/.env.example" {
                        "DB_URL=x\n"
                    } else {
                        *c
                    },
                )
            })
            .collect();
        assert_eq!(
            discovered_with(diff, &["svc/api/.env.example"], &after),
            vec!["svc/api/app.py"]
        );
    }

    const SINK_DIFF: &str = "diff --git a/svc/app.env b/svc/app.env\n--- a/svc/app.env\n+++ b/svc/app.env\n@@ -1 +1 @@\n+ZZSINKHOST=http://a\n";

    const SINK: &[(&str, &str)] = &[
        ("svc/app.env", "ZZSINKHOST=http://a\n"),
        (
            "svc/app.py",
            "import os\nSINK = os.environ[\"ZZSINKHOST\"]\n",
        ),
        ("tools/loadtest.py", "ZZSINKHOST = \"http://localhost:9\"\n"),
        ("tools/other.py", "SINK_COUNT = 3\n"),
    ];

    fn untyped_pairs(diff: Option<&str>, files: &[(&str, &str)]) -> Vec<(String, String)> {
        let fragments: Vec<Fragment> = files
            .iter()
            .flat_map(|(p, c)| diffctx_facts::parsers::fragment_file(std::sync::Arc::from(*p), c))
            .collect();
        let lines = diff
            .map(|d| std::sync::Arc::new(diffctx_base::changed_lines::ChangedLines::from_diff(d)));
        diffctx_snapshot::resource::with_changed_lines(lines, || {
            KeyTableEdgeBuilder.build_deciding(&fragments, None).1
        })
    }

    fn holds(pairs: &[(String, String)], a: &str, b: &str) -> bool {
        pairs.iter().any(|(x, y)| x == a && y == b)
    }

    #[test]
    fn a_name_the_table_did_not_resolve_stays_with_the_name_match() {
        let without_reader: Vec<(&str, &str)> = SINK
            .iter()
            .filter(|(p, _)| *p != "svc/app.py")
            .copied()
            .collect();
        assert!(untyped_pairs(Some(SINK_DIFF), &without_reader).is_empty());
        let unmarked = untyped_pairs(None, SINK);
        assert!(
            holds(&unmarked, "svc/app.env", "svc/app.py"),
            "the typed pair is ruled on with or without the change"
        );
        assert!(
            !holds(&unmarked, "svc/app.env", "tools/loadtest.py"),
            "without the change's lines no record is the changed one"
        );
    }
}
