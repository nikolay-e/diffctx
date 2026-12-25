use std::path::Path;

use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

use diffctx_base::types::Fragment;
use diffctx_config::config::weights::EDGE_WEIGHTS;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, discover_by_refs};

fn is_dbt_file(content: &str) -> bool {
    content.contains("{{ ref(") || content.contains("{{ source(") || content.contains("{{ config(")
}

fn is_sql_file(path: &Path) -> bool {
    base::has_ext(path, &[".sql"])
}

static REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\{\{\s*ref\s*\(\s*['"](\w+)['"]\s*\)\s*\}\}"#).unwrap());
static SOURCE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\{\{\s*source\s*\(\s*['"](\w+)['"]\s*,\s*['"](\w+)['"]\s*\)\s*\}\}"#).unwrap()
});
static MACRO_CALL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*(\w+)\s*\(").unwrap());
static MACRO_DEF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{%-?\s*macro\s+(\w+)").unwrap());

static DBT_BUILTINS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
    base::kw(concat!(
        "ref source config set if for endif endfor else elif block endblock macro endmacro do call ",
        "filter ",
    ))
});
fn extract_refs(content: &str) -> FxHashSet<String> {
    base::captures1(&REF_RE, content).collect()
}

fn extract_sources(content: &str) -> FxHashSet<String> {
    SOURCE_RE
        .captures_iter(content)
        .map(|c| c[2].to_string())
        .collect()
}

fn extract_macro_calls(content: &str) -> FxHashSet<String> {
    base::captures1(&MACRO_CALL_RE, content)
        .filter(|n| !DBT_BUILTINS.contains(n.as_str()))
        .collect()
}

fn extract_macro_defs(content: &str) -> FxHashSet<String> {
    base::captures1(&MACRO_DEF_RE, content).collect()
}

pub(crate) struct DbtEdgeBuilder;

impl EdgeBuilder for DbtEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        let Some(frags) = base::frags_where(fragments, |f| {
            is_sql_file(Path::new(f.path())) && is_dbt_file(&f.content)
        }) else {
            return FxHashMap::default();
        };

        let ref_w = EDGE_WEIGHTS["dbt_ref"].forward;
        let source_w = EDGE_WEIGHTS["dbt_source"].forward;
        let macro_w = EDGE_WEIGHTS["dbt_macro"].forward;
        let ref_rev = EDGE_WEIGHTS["dbt_ref"].reverse_factor;
        let source_rev = EDGE_WEIGHTS["dbt_source"].reverse_factor;
        let macro_rev = EDGE_WEIGHTS["dbt_macro"].reverse_factor;

        let idx = base::FragmentIndex::new(fragments, repo_root);
        let macros = base::DefIndex::new(&frags, macro_rev, extract_macro_defs);

        let mut edges: EdgeDict = FxHashMap::default();

        for f in &frags {
            for r in extract_refs(&f.content) {
                base::link_by_name(&f.id, &r, &idx, &mut edges, ref_w, ref_rev);
            }
            for s in extract_sources(&f.content) {
                base::link_by_name(&f.id, &s, &idx, &mut edges, source_w, source_rev);
            }
            macros.link(&mut edges, &f.id, extract_macro_calls(&f.content), macro_w);
        }
        edges
    }

    discover_by_refs!(is_sql_file, |c| {
        is_dbt_file(c)
            .then(|| {
                extract_refs(c)
                    .into_iter()
                    .chain(extract_sources(c))
                    .chain(extract_macro_calls(c))
            })
            .into_iter()
            .flatten()
    });
}
