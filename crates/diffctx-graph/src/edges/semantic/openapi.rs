use std::path::Path;

use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

use diffctx_base::types::Fragment;
use diffctx_config::config::edge_weights::OPENAPI_SEMANTIC;
use diffctx_config::config::weights::EDGE_WEIGHTS;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, discover_by_refs};

fn is_openapi_candidate(path: &Path) -> bool {
    let ext = diffctx_base::languages::file_ext(path);
    matches!(ext.as_str(), ".yaml" | ".yml" | ".json")
}

fn is_openapi_file(content: &str) -> bool {
    content
        .lines()
        .take(OPENAPI_SEMANTIC.marker_scan_lines)
        .any(|l| l.contains("openapi:") || l.contains("swagger:"))
}

static INTERNAL_REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\$ref:\s*['"]?#/components/(\w+)/(\w+)"#).unwrap());
static EXTERNAL_REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\$ref:\s*['"]?([^#'"]+)#"#).unwrap());
fn extract_internal_refs(content: &str) -> FxHashSet<String> {
    INTERNAL_REF_RE
        .captures_iter(content)
        .map(|c| c[2].to_string())
        .collect()
}

fn extract_external_refs(content: &str) -> FxHashSet<String> {
    EXTERNAL_REF_RE
        .captures_iter(content)
        .map(|c| c[1].trim().to_string())
        .collect()
}

fn extract_schema_defs(content: &str) -> FxHashSet<String> {
    let mut defs = FxHashSet::default();
    let mut in_components = false;
    let mut in_schemas = false;
    for line in content.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if indent == 0 && trimmed.starts_with("components:") {
            in_components = true;
            in_schemas = false;
            continue;
        }
        if indent == 0 && !trimmed.is_empty() {
            in_components = false;
            in_schemas = false;
            continue;
        }
        if in_components && indent == 2 && trimmed.starts_with("schemas:") {
            in_schemas = true;
            continue;
        }
        if in_components && indent == 2 && !trimmed.is_empty() {
            in_schemas = false;
            continue;
        }
        if in_schemas && indent == 4 {
            if let Some(name) = trimmed.strip_suffix(':') {
                let name = name.trim();
                if !name.is_empty() {
                    defs.insert(name.to_string());
                }
            }
        }
    }
    defs
}

pub(crate) struct OpenapiEdgeBuilder;

impl EdgeBuilder for OpenapiEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        let Some(frags) = base::frags_where(fragments, |f| {
            is_openapi_candidate(Path::new(f.path())) && is_openapi_file(&f.content)
        }) else {
            return FxHashMap::default();
        };

        let internal_w = EDGE_WEIGHTS["openapi_internal_ref"].forward;
        let external_w = EDGE_WEIGHTS["openapi_external_ref"].forward;
        let reverse_factor = EDGE_WEIGHTS["openapi_internal_ref"].reverse_factor;

        let idx = base::FragmentIndex::new(fragments, repo_root);
        let schemas = base::DefIndex::new(&frags, reverse_factor, extract_schema_defs);

        let mut edges: EdgeDict = FxHashMap::default();

        for f in &frags {
            let irefs = extract_internal_refs(&f.content);
            schemas.link(&mut edges, &f.id, irefs, internal_w);
            for eref in extract_external_refs(&f.content) {
                base::link_by_name(&f.id, &eref, &idx, &mut edges, external_w, reverse_factor);
            }
        }
        edges
    }

    discover_by_refs!(is_openapi_candidate, |c| {
        is_openapi_file(c)
            .then(|| extract_external_refs(c))
            .into_iter()
            .flatten()
    });
}
