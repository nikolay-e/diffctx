use std::path::Path;

use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

use diffctx_base::types::{Fragment, FragmentId};
use diffctx_config::config::weights::EDGE_WEIGHTS;

use super::super::EdgeDict;
use super::super::base::{
    self, EdgeBuilder, FragmentIndex, add_edges_from_ids, discover_by_refs, link_by_name,
};

fn is_dart_file(path: &Path) -> bool {
    base::has_ext(path, &[".dart"])
}

static IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*import\s+['"]([^'"]+)['"]"#).unwrap());
static EXPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*export\s+['"]([^'"]+)['"]"#).unwrap());
static PART_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*part\s+['"]([^'"]+)['"]"#).unwrap());
static PART_OF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*part\s+of\s+['"]([^'"]+)['"]"#).unwrap());
static CLASS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:abstract\s+)?class\s+(\w+)").unwrap());
static MIXIN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*mixin\s+(\w+)").unwrap());
static EXTENSION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*extension\s+(\w+)").unwrap());
static FUNC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:\w+\s+)*(\w+)\s*[<(]").unwrap());
static TYPE_REF_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Z]\w+)\b").unwrap());
static CALL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([a-z_]\w+)\s*\(").unwrap());

static DART_KEYWORDS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
    base::kw(concat!(
        "if else for while do switch case break continue return var final const void null true ",
        "false new this super class extends implements with abstract import export library part ",
        "typedef enum mixin extension async await yield try catch finally throw rethrow assert in ",
        "is as dynamic Function String int double bool List Map Set Future Stream Iterable Object ",
        "Null Never Type print ",
    ))
});
fn extract_refs(content: &str) -> FxHashSet<String> {
    let mut refs = FxHashSet::default();
    refs.extend(base::captures1(&IMPORT_RE, content));
    refs.extend(base::captures1(&EXPORT_RE, content));
    refs.extend(base::captures1(&PART_RE, content));
    refs.extend(base::captures1(&PART_OF_RE, content));
    refs
}

fn extract_defines(content: &str) -> FxHashSet<String> {
    let mut defs = FxHashSet::default();
    defs.extend(base::captures1(&CLASS_RE, content));
    defs.extend(base::captures1(&MIXIN_RE, content));
    defs.extend(base::captures1(&EXTENSION_RE, content));
    for cap in FUNC_RE.captures_iter(content) {
        let name = &cap[1];
        if !DART_KEYWORDS.contains(name) {
            defs.insert(name.to_string());
        }
    }
    defs
}

fn extract_type_refs(content: &str) -> FxHashSet<String> {
    base::captures1(&TYPE_REF_RE, content)
        .filter(|n| !DART_KEYWORDS.contains(n.as_str()))
        .collect()
}

fn extract_calls(content: &str) -> FxHashSet<String> {
    base::captures1(&CALL_RE, content)
        .filter(|n| !DART_KEYWORDS.contains(n.as_str()))
        .collect()
}

pub(crate) struct DartEdgeBuilder;

impl EdgeBuilder for DartEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        let Some(dart_frags) = base::frags_where(fragments, |f| is_dart_file(Path::new(f.path())))
        else {
            return FxHashMap::default();
        };

        let import_weight = EDGE_WEIGHTS["dart_import"].forward;
        let type_weight = EDGE_WEIGHTS["dart_type"].forward;
        let fn_weight = EDGE_WEIGHTS["dart_fn"].forward;
        let inheritance_weight = EDGE_WEIGHTS["dart_inheritance"].forward;
        let reverse_factor = EDGE_WEIGHTS["dart_import"].reverse_factor;

        let idx = FragmentIndex::new(fragments, repo_root);

        let mut name_to_defs: FxHashMap<String, Vec<FragmentId>> = FxHashMap::default();
        let mut frag_defines: FxHashMap<FragmentId, FxHashSet<String>> = FxHashMap::default();

        for f in &dart_frags {
            let defs = extract_defines(&f.content);
            for name in &defs {
                name_to_defs
                    .entry(name.clone())
                    .or_default()
                    .push(f.id.clone());
            }
            frag_defines.insert(f.id.clone(), defs);
        }

        let mut edges: EdgeDict = FxHashMap::default();

        for f in &dart_frags {
            let self_defs = frag_defines.get(&f.id).cloned().unwrap_or_default();

            let file_refs = extract_refs(&f.content);
            for r in &file_refs {
                link_by_name(&f.id, r, &idx, &mut edges, import_weight, reverse_factor);
            }

            let type_refs = extract_type_refs(&f.content);
            for name in &type_refs {
                if self_defs.contains(name) {
                    continue;
                }
                if let Some(dst_ids) = name_to_defs.get(name) {
                    add_edges_from_ids(&mut edges, &f.id, dst_ids, type_weight, reverse_factor);
                }
            }

            let calls = extract_calls(&f.content);
            for name in &calls {
                if self_defs.contains(name) {
                    continue;
                }
                if let Some(dst_ids) = name_to_defs.get(name) {
                    add_edges_from_ids(&mut edges, &f.id, dst_ids, fn_weight, reverse_factor);
                }
            }

            for ident in &f.identifiers {
                if self_defs.contains(ident) {
                    continue;
                }
                if let Some(dst_ids) = name_to_defs.get(ident) {
                    add_edges_from_ids(
                        &mut edges,
                        &f.id,
                        dst_ids,
                        inheritance_weight,
                        reverse_factor,
                    );
                }
            }
        }

        edges
    }

    discover_by_refs!(is_dart_file, extract_refs);
}
