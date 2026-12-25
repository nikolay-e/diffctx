use std::path::Path;

use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

use diffctx_base::types::Fragment;
use diffctx_config::config::weights::EDGE_WEIGHTS;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, discover_by_refs};

fn is_perl_file(path: &Path) -> bool {
    base::has_ext(path, &[".pl", ".pm", ".t"])
}

static USE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*use\s+([\w:]+)").unwrap());
static REQUIRE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*require\s+(?:['"]([^'"]+)['"]|([\w:]+))"#).unwrap());
static PACKAGE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*package\s+([\w:]+)").unwrap());
static SUB_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*sub\s+(\w+)").unwrap());
static ISA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)(?:use\s+(?:parent|base)\s+.*?['"]([\w:]+)['"]|@ISA\s*=.*?['"]([\w:]+)['"])"#)
        .unwrap()
});
static METHOD_CALL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\w+)->(\w+)").unwrap());

fn extract_uses(content: &str) -> FxHashSet<String> {
    let mut refs = FxHashSet::default();
    for cap in USE_RE.captures_iter(content) {
        let name = &cap[1];
        if !PERL_PRAGMAS.contains(name) {
            refs.insert(name.to_string());
        }
    }
    for cap in REQUIRE_RE.captures_iter(content) {
        if let Some(m) = cap.get(1) {
            refs.insert(m.as_str().to_string());
        }
        if let Some(m) = cap.get(2) {
            refs.insert(m.as_str().to_string());
        }
    }
    refs
}

static PERL_PRAGMAS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
    base::kw(
        "strict warnings utf8 lib constant vars feature Exporter Carp Data::Dumper File::Basename",
    )
});
fn extract_packages(content: &str) -> FxHashSet<String> {
    PACKAGE_RE
        .captures_iter(content)
        .map(|c| {
            let full = &c[1];
            full.split("::").last().unwrap_or(full).to_string()
        })
        .collect()
}

fn extract_subs(content: &str) -> FxHashSet<String> {
    base::captures1(&SUB_RE, content).collect()
}

fn extract_parents(content: &str) -> FxHashSet<String> {
    let mut parents = FxHashSet::default();
    for cap in ISA_RE.captures_iter(content) {
        if let Some(m) = cap.get(1) {
            parents.insert(
                m.as_str()
                    .split("::")
                    .last()
                    .unwrap_or(m.as_str())
                    .to_string(),
            );
        }
        if let Some(m) = cap.get(2) {
            parents.insert(
                m.as_str()
                    .split("::")
                    .last()
                    .unwrap_or(m.as_str())
                    .to_string(),
            );
        }
    }
    parents
}

pub(crate) struct PerlEdgeBuilder;

impl EdgeBuilder for PerlEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        let Some(frags) = base::frags_where(fragments, |f| is_perl_file(Path::new(f.path())))
        else {
            return FxHashMap::default();
        };

        let use_w = EDGE_WEIGHTS["perl_use"].forward;
        let fn_w = EDGE_WEIGHTS["perl_fn"].forward;
        let method_w = EDGE_WEIGHTS["perl_method"].forward;
        let inherit_w = EDGE_WEIGHTS["perl_inheritance"].forward;
        let reverse_factor = EDGE_WEIGHTS["perl_use"].reverse_factor;

        let idx = base::FragmentIndex::new(fragments, repo_root);
        let defs = base::DefIndex::new(&frags, reverse_factor, |c| {
            extract_packages(c).into_iter().chain(extract_subs(c))
        });

        let mut edges: EdgeDict = FxHashMap::default();

        for f in &frags {
            let self_defs = extract_subs(&f.content);
            for use_name in extract_uses(&f.content) {
                let leaf = use_name.split("::").last().unwrap_or(&use_name);
                base::link_by_name(&f.id, leaf, &idx, &mut edges, use_w, reverse_factor);
            }
            defs.link(&mut edges, &f.id, extract_parents(&f.content), inherit_w);
            let methods = METHOD_CALL_RE
                .captures_iter(&f.content)
                .map(|c| c[2].to_string());
            defs.link_except(&mut edges, &f.id, methods, &self_defs, method_w);
            defs.link_except(&mut edges, &f.id, &f.identifiers, &self_defs, fn_w);
        }
        edges
    }

    discover_by_refs!(is_perl_file, extract_uses);
}
