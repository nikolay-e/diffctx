use std::path::Path;

use regex::Regex;
use rustc_hash::FxHashSet;
use std::sync::LazyLock;

use diffctx_base::types::Fragment;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, discover_by_refs, named_edges};

fn is_lua_file(path: &Path) -> bool {
    base::has_ext(path, &[".lua"])
}

static REQUIRE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)require\s*[\(]?\s*['"]([^'"]+)['"]"#).unwrap());
static DOFILE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)dofile\s*\(\s*['"]([^'"]+)['"]"#).unwrap());
static FUNC_DEF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:local\s+)?function\s+([\w.:]+)").unwrap());
static LOCAL_FUNC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*local\s+(\w+)\s*=\s*function").unwrap());
static METHOD_CALL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\w+)[:.]\w+\s*\(").unwrap());

fn extract_requires(content: &str) -> FxHashSet<String> {
    let mut refs: FxHashSet<String> = base::captures1(&REQUIRE_RE, content).collect();
    refs.extend(base::captures1(&DOFILE_RE, content));
    refs
}

fn extract_defs(content: &str) -> FxHashSet<String> {
    let mut defs: FxHashSet<String> = FxHashSet::default();
    for cap in FUNC_DEF_RE.captures_iter(content) {
        let name = &cap[1];
        let leaf = name.split(&['.', ':'][..]).next_back().unwrap_or(name);
        defs.insert(leaf.to_string());
    }
    defs.extend(base::captures1(&LOCAL_FUNC_RE, content));
    defs
}

pub(crate) struct LuaEdgeBuilder;

impl EdgeBuilder for LuaEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        named_edges(
            fragments,
            repo_root,
            is_lua_file,
            extract_defs,
            "lua_require",
            |n, f, own| {
                for name in extract_requires(&f.content) {
                    n.import(f, &name, "lua_require");
                }
                n.uses(
                    f,
                    base::captures1(&METHOD_CALL_RE, &f.content).collect::<FxHashSet<_>>(),
                    own,
                    "lua_method",
                );
                n.uses(f, &f.identifiers, own, "lua_fn");
            },
        )
    }

    discover_by_refs!(is_lua_file, extract_requires);
}
