use std::path::Path;

use regex::Regex;
use rustc_hash::FxHashSet;
use std::sync::LazyLock;

use diffctx_base::types::Fragment;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, discover_by_refs, named_edges};

fn is_proto_file(path: &Path) -> bool {
    base::has_ext(path, &[".proto"])
}

static IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*import\s+(?:public\s+)?["']([^"']+)["']"#).unwrap());
static MSG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:message|enum|service)\s+(\w+)").unwrap());
static FIELD_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:repeated\s+|optional\s+|required\s+|map<\w+,\s*)?([A-Z]\w+)").unwrap()
});
static RPC_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:returns\s*\(|rpc\s+\w+\s*\()\s*(?:stream\s+)?([A-Z]\w+)").unwrap()
});

fn extract_imports(content: &str) -> FxHashSet<String> {
    base::captures1(&IMPORT_RE, content).collect()
}

fn extract_defs(content: &str) -> FxHashSet<String> {
    base::captures1(&MSG_RE, content).collect()
}

fn extract_type_refs(content: &str) -> FxHashSet<String> {
    let mut refs: FxHashSet<String> = base::captures1(&FIELD_TYPE_RE, content).collect();
    refs.extend(base::captures1(&RPC_TYPE_RE, content));
    refs
}

pub(crate) struct ProtobufEdgeBuilder;

impl EdgeBuilder for ProtobufEdgeBuilder {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict {
        named_edges(
            fragments,
            repo_root,
            is_proto_file,
            extract_defs,
            "proto_import",
            |n, f, own| {
                for name in extract_imports(&f.content) {
                    n.import(f, &name, "proto_import");
                }
                let in_rpc: FxHashSet<String> = base::captures1(&RPC_TYPE_RE, &f.content).collect();
                let (rpc, message): (Vec<_>, Vec<_>) = extract_type_refs(&f.content)
                    .into_iter()
                    .partition(|t| in_rpc.contains(t));
                n.uses(f, rpc, own, "proto_service_rpc");
                n.uses(f, message, own, "proto_message_ref");
            },
        )
    }

    discover_by_refs!(is_proto_file, extract_imports);
}
