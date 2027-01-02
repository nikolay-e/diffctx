use std::path::Path;

use regex::Regex;
use rustc_hash::FxHashSet;
use std::sync::LazyLock;

use diffctx_base::types::Fragment;
use diffctx_config::config::weights::EDGE_WEIGHTS;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, named_edges};

fn is_nim_file(path: &Path) -> bool {
    base::has_ext(path, &[".nim", ".nims"])
}

// One line only: across a newline the read was `palette\n\nconst width` (#285).
static IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[ \t]*import[ \t]+([^\n#]+)").unwrap());
static FROM_IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*from\s+([\w/]+)\s+import\s+(.+)").unwrap());
static INCLUDE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*include\s+([\w/]+)").unwrap());
static PROC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:proc|func|method|iterator|converter|template|macro)\s+(\w+)").unwrap()
});
static TYPE_SINGLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s+(\w+)\*?\s*=\s*(?:object|ref|enum|distinct|concept)").unwrap()
});
static CALL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\w+)\s*[\(\[]").unwrap());

static NIM_KEYWORDS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
    base::kw(concat!(
        "if elif else when case of for while block break continue return result proc func method ",
        "var let const type import from include export template macro iterator converter object ref ",
        "ptr nil true false and or not xor div mod echo assert doAssert len add del new newSeq ",
    ))
});
/// The module paths a file imports, as written: `import a/b, c`, the
/// bracket form `import a/[b, c]`, `import x as y`, `from a/b import c`,
/// `include a/b`. The standard library (`std/…`) is no file of the repo.
fn extract_imports(content: &str) -> FxHashSet<String> {
    let mut refs = FxHashSet::default();
    for cap in IMPORT_RE.captures_iter(content) {
        let line = cap[1].trim();
        let mut parts: Vec<String> = Vec::new();
        let mut depth = 0;
        let mut cur = String::new();
        for c in line.chars() {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(std::mem::take(&mut cur));
                    continue;
                }
                _ => {}
            }
            cur.push(c);
        }
        parts.push(cur);
        for part in parts {
            let part = part.split(" as ").next().unwrap_or("").trim().to_string();
            match part.split_once('[') {
                Some((prefix, rest)) => {
                    for member in rest.trim_end_matches(']').split(',') {
                        refs.insert(format!("{prefix}{}", member.trim()));
                    }
                }
                None => {
                    refs.insert(part);
                }
            }
        }
    }
    refs.extend(base::captures1(&FROM_IMPORT_RE, content));
    refs.extend(INCLUDE_RE.captures_iter(content).map(|c| c[1].to_string()));
    refs.retain(|r| !r.is_empty() && !r.starts_with("std/") && !r.starts_with("pkg/"));
    refs
}

const NIM_SUFFIXES: &[&str] = &[".nim"];

fn extract_defs(content: &str) -> FxHashSet<String> {
    let mut defs: FxHashSet<String> = base::captures1(&PROC_RE, content).collect();
    defs.extend(base::captures1(&TYPE_SINGLE_RE, content));
    defs
}

pub(crate) struct NimEdgeBuilder;

impl EdgeBuilder for NimEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        named_edges(
            fragments,
            repo_root,
            is_nim_file,
            extract_defs,
            "nim_import",
            |n, f, own| {
                let import = EDGE_WEIGHTS["nim_import"];
                for imp in extract_imports(&f.content) {
                    base::link_module_path(
                        &f.id,
                        &imp,
                        NIM_SUFFIXES,
                        &n.idx,
                        &mut n.edges,
                        import.forward,
                        import.reverse_factor,
                    );
                }
                let calls = base::captures1(&CALL_RE, &f.content)
                    .filter(|name| !NIM_KEYWORDS.contains(name.as_str()));
                let (types, calls): (Vec<_>, Vec<_>) =
                    calls.partition(|name| name.starts_with(char::is_uppercase));
                n.uses(f, types, own, "nim_type");
                n.uses(f, calls, own, "nim_fn");
            },
        )
    }

    base::discover_by_refs!(
        discover_by_module_paths,
        is_nim_file,
        extract_imports,
        NIM_SUFFIXES
    );
}
