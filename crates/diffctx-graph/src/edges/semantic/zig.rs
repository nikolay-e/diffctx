use std::path::Path;

use regex::Regex;
use rustc_hash::FxHashSet;
use std::sync::LazyLock;

use diffctx_base::types::Fragment;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, discover_by_refs, named_edges};

fn is_zig_file(path: &Path) -> bool {
    base::has_ext(path, &[".zig"])
}

static IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"@import\s*\(\s*['"]([^'"]+)['"]"#).unwrap());
static FN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:pub\s+)?fn\s+(\w+)").unwrap());
static STRUCT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:pub\s+)?const\s+(\w+)\s*=\s*(?:struct|union|enum|packed struct)")
        .unwrap()
});
static TYPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Z]\w+)\b").unwrap());
static CALL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\w+)\s*\(").unwrap());

static ZIG_KEYWORDS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
    base::kw(concat!(
        "if else while for switch return break continue fn pub const var struct enum union error ",
        "try catch unreachable undefined null true false comptime inline extern export test defer ",
        "errdefer ",
    ))
});
fn extract_imports(content: &str) -> FxHashSet<String> {
    base::captures1(&IMPORT_RE, content).collect()
}

fn extract_defs(content: &str) -> FxHashSet<String> {
    let mut defs: FxHashSet<String> = base::captures1(&FN_RE, content).collect();
    defs.extend(base::captures1(&STRUCT_RE, content));
    defs
}

pub(crate) struct ZigEdgeBuilder;

impl EdgeBuilder for ZigEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        named_edges(
            fragments,
            repo_root,
            is_zig_file,
            extract_defs,
            "zig_import",
            |n, f, own| {
                for name in extract_imports(&f.content) {
                    n.import(f, &name, "zig_import");
                }
                n.uses(f, base::captures1(&TYPE_RE, &f.content), own, "zig_type");
                let calls = base::captures1(&CALL_RE, &f.content)
                    .filter(|name| !ZIG_KEYWORDS.contains(name.as_str()));
                n.uses(f, calls, own, "zig_fn");
            },
        )
    }

    discover_by_refs!(is_zig_file, extract_imports);
}
