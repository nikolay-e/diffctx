use std::path::Path;

use regex::Regex;
use rustc_hash::FxHashSet;
use std::sync::LazyLock;

use diffctx_base::types::Fragment;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, discover_by_refs, named_edges};

fn is_graphql_file(path: &Path) -> bool {
    base::has_ext(path, &[".graphql", ".gql"])
}

static TYPE_DEF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:type|input|interface|enum|union|scalar)\s+(\w+)").unwrap()
});
static EXTEND_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*extend\s+(?:type|input|interface|enum|union)\s+(\w+)").unwrap()
});
static FIELD_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":\s*\[?([A-Z]\w+)").unwrap());
static IMPLEMENTS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"implements\s+([\w\s&]+)").unwrap());
static UNION_MEMBERS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"union\s+\w+\s*=\s*([\w\s|]+)").unwrap());

static GQL_BUILTINS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
    ["String", "Int", "Float", "Boolean", "ID"]
        .iter()
        .copied()
        .collect()
});

fn extract_defs(content: &str) -> FxHashSet<String> {
    base::captures1(&TYPE_DEF_RE, content).collect()
}

fn extract_type_refs(content: &str) -> FxHashSet<String> {
    let mut refs: FxHashSet<String> = base::captures1(&FIELD_TYPE_RE, content)
        .filter(|n| !GQL_BUILTINS.contains(n.as_str()))
        .collect();
    for cap in IMPLEMENTS_RE.captures_iter(content) {
        for part in cap[1].split('&') {
            let name = part.trim();
            if !name.is_empty() {
                refs.insert(name.to_string());
            }
        }
    }
    for cap in UNION_MEMBERS_RE.captures_iter(content) {
        for part in cap[1].split('|') {
            let name = part.trim();
            if !name.is_empty() {
                refs.insert(name.to_string());
            }
        }
    }
    refs
}

fn extract_extends(content: &str) -> FxHashSet<String> {
    base::captures1(&EXTEND_RE, content).collect()
}

pub(crate) struct GraphqlEdgeBuilder;

impl EdgeBuilder for GraphqlEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        named_edges(
            fragments,
            repo_root,
            is_graphql_file,
            extract_defs,
            "graphql_type_ref",
            |n, f, own| {
                n.uses(
                    f,
                    extract_extends(&f.content),
                    &FxHashSet::default(),
                    "graphql_extend",
                );
                n.uses(f, extract_type_refs(&f.content), own, "graphql_type_ref");
            },
        )
    }

    discover_by_refs!(is_graphql_file, |c| extract_type_refs(c)
        .into_iter()
        .chain(extract_extends(c)));
}
