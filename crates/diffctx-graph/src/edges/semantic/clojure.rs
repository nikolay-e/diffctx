use std::path::Path;

use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

use diffctx_base::types::Fragment;
use diffctx_config::config::weights::EDGE_WEIGHTS;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, add_edges_from_ids, discover_by_refs};

fn is_clojure_file(path: &Path) -> bool {
    base::has_ext(path, &[".clj", ".cljs", ".cljc", ".edn"])
}

static NS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(ns\s+([\w.\-]+)").unwrap());
static REQUIRE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r":require\s*\[([^\]]+)\]").unwrap());
static REQUIRE_SINGLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[?([\w.\-]+)(?:\s+:as\s+(\w+))?").unwrap());
static USE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":use\s*\[([^\]]+)\]").unwrap());
static IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r":import\s*\[([^\]]+)\]").unwrap());
static DEFN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*\((?:defn-?|def|defmacro|defprotocol|defrecord|deftype|defmulti|defmethod|defonce)\s+([\w\-!?*+<>=]+)").unwrap()
});
static CALL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(([\w.\-]+/[\w\-!?*+<>=]+)").unwrap());

static CLJ_KEYWORDS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
    base::kw(concat!(
        "if do let fn def defn defmacro when cond case loop recur throw try catch finally quote var ",
        "ns require use import in-ns refer nil true false println pr prn str first rest cons conj ",
        "assoc dissoc get count map filter reduce apply partial comp identity not ",
    ))
});
fn extract_requires(content: &str) -> FxHashSet<String> {
    let mut refs = FxHashSet::default();
    for cap in REQUIRE_RE.captures_iter(content) {
        for single in REQUIRE_SINGLE_RE.captures_iter(&cap[1]) {
            let name = &single[1];
            if !name.starts_with(':') {
                refs.insert(name.to_string());
                if let Some(leaf) = name.split('.').next_back() {
                    refs.insert(leaf.to_string());
                }
            }
        }
    }
    for cap in USE_RE.captures_iter(content) {
        for single in REQUIRE_SINGLE_RE.captures_iter(&cap[1]) {
            refs.insert(single[1].to_string());
        }
    }
    for cap in IMPORT_RE.captures_iter(content) {
        for word in cap[1].split_whitespace() {
            let w = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '.');
            if !w.is_empty() {
                refs.insert(w.to_string());
            }
        }
    }
    refs
}

fn extract_ns(content: &str) -> Option<String> {
    NS_RE.captures(content).map(|c| c[1].to_string())
}

fn extract_defs(content: &str) -> FxHashSet<String> {
    base::captures1(&DEFN_RE, content).collect()
}

pub(crate) struct ClojureEdgeBuilder;

impl EdgeBuilder for ClojureEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        let Some(frags) = base::frags_where(fragments, |f| is_clojure_file(Path::new(f.path())))
        else {
            return FxHashMap::default();
        };

        let require_w = EDGE_WEIGHTS["clojure_require"].forward;
        let fn_w = EDGE_WEIGHTS["clojure_fn"].forward;
        let reverse_factor = EDGE_WEIGHTS["clojure_require"].reverse_factor;

        let idx = base::FragmentIndex::new(fragments, repo_root);
        let mut ns_to_frags: FxHashMap<String, Vec<_>> = FxHashMap::default();
        let defs = base::DefIndex::new(&frags, reverse_factor, extract_defs);
        for f in &frags {
            if let Some(ns) = extract_ns(&f.content) {
                let leaf = ns.split('.').next_back().unwrap_or(&ns).to_lowercase();
                ns_to_frags.entry(leaf).or_default().push(f.id.clone());
                ns_to_frags
                    .entry(ns.to_lowercase())
                    .or_default()
                    .push(f.id.clone());
            }
        }

        let mut edges: EdgeDict = FxHashMap::default();

        for f in &frags {
            let self_defs = extract_defs(&f.content);
            for req in extract_requires(&f.content) {
                let leaf = req.split('.').next_back().unwrap_or(&req).to_lowercase();
                if let Some(targets) = ns_to_frags.get(&leaf) {
                    add_edges_from_ids(&mut edges, &f.id, targets, require_w, reverse_factor);
                } else {
                    base::link_by_name(&f.id, &req, &idx, &mut edges, require_w, reverse_factor);
                }
            }
            let calls = base::captures1(&CALL_RE, &f.content)
                .filter_map(|full| full.rsplit('/').next().map(str::to_string))
                .filter(|func| !CLJ_KEYWORDS.contains(func.as_str()));
            defs.link_except(&mut edges, &f.id, calls, &self_defs, fn_w);
            let idents = f.identifiers.iter();
            let idents = idents.filter(|id| !CLJ_KEYWORDS.contains(id.as_str()));
            defs.link_except(&mut edges, &f.id, idents, &self_defs, fn_w);
        }
        edges
    }

    discover_by_refs!(is_clojure_file, extract_requires);
}
