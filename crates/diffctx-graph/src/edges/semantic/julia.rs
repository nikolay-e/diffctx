use std::path::Path;

use regex::Regex;
use rustc_hash::FxHashSet;
use std::sync::LazyLock;

use diffctx_base::types::Fragment;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, discover_by_refs, named_edges};

fn is_julia_file(path: &Path) -> bool {
    base::has_ext(path, &[".jl"])
}

static USING_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*using\s+([\w.,\s]+)").unwrap());
static IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*import\s+([\w.,:\s]+)").unwrap());
static INCLUDE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*include\s*\(\s*['"]([^'"]+)['"]"#).unwrap());
static STRUCT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:mutable\s+)?struct\s+(\w+)").unwrap());
static ABSTRACT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*abstract\s+type\s+(\w+)").unwrap());
static FUNC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:function|macro)\s+(\w+)").unwrap());
static SHORT_FUNC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(\w+)\s*\(.*\)\s*=").unwrap());
static TYPE_REF_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Z]\w+)\b").unwrap());

fn extract_imports(content: &str) -> FxHashSet<String> {
    let mut refs = FxHashSet::default();
    for cap in USING_RE.captures_iter(content) {
        for part in cap[1].split(',') {
            let name = part.split(':').next().unwrap_or("").trim();
            if !name.is_empty() {
                refs.insert(name.to_string());
            }
        }
    }
    for cap in IMPORT_RE.captures_iter(content) {
        for part in cap[1].split(',') {
            let name = part.split(':').next().unwrap_or("").trim();
            if !name.is_empty() {
                refs.insert(name.to_string());
            }
        }
    }
    refs.extend(base::captures1(&INCLUDE_RE, content));
    refs
}

fn extract_defs(content: &str) -> FxHashSet<String> {
    let mut defs: FxHashSet<String> = base::captures1(&STRUCT_RE, content).collect();
    defs.extend(base::captures1(&ABSTRACT_RE, content));
    defs.extend(base::captures1(&FUNC_RE, content));
    defs.extend(base::captures1(&SHORT_FUNC_RE, content));
    defs
}

pub(crate) struct JuliaEdgeBuilder;

impl EdgeBuilder for JuliaEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        named_edges(
            fragments,
            repo_root,
            is_julia_file,
            extract_defs,
            "julia_using",
            |n, f, own| {
                for imp in extract_imports(&f.content) {
                    let included = INCLUDE_RE.is_match(&format!("include(\"{imp}\")"));
                    let row = if included {
                        "julia_include"
                    } else {
                        "julia_using"
                    };
                    n.import(f, &imp, row);
                }
                n.uses(
                    f,
                    base::captures1(&TYPE_REF_RE, &f.content),
                    own,
                    "julia_type",
                );
                n.uses(f, &f.identifiers, own, "julia_fn");
            },
        )
    }

    discover_by_refs!(is_julia_file, extract_imports);
}
