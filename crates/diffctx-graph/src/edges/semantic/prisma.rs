use std::path::Path;

use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

use diffctx_base::types::Fragment;
use diffctx_config::config::weights::EDGE_WEIGHTS;

use super::super::EdgeDict;
use super::super::base::{self, EdgeBuilder, add_edge, discover_by_refs};

fn is_prisma_file(path: &Path) -> bool {
    base::has_ext(path, &[".prisma"])
}

fn is_prisma_consumer(path: &Path) -> bool {
    let ext = diffctx_base::languages::file_ext(path);
    matches!(ext.as_str(), ".ts" | ".js" | ".tsx" | ".jsx")
}

static MODEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*model\s+(\w+)").unwrap());
static ENUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*enum\s+(\w+)").unwrap());
static TYPE_REF_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Z]\w+)\b").unwrap());
static CLIENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:prisma\.\w+|@prisma/client)").unwrap());

static PRISMA_BUILTINS: LazyLock<FxHashSet<&str>> =
    LazyLock::new(|| base::kw("String Int Float Boolean DateTime Json Bytes BigInt Decimal"));
fn extract_defs(content: &str) -> FxHashSet<String> {
    let mut defs = FxHashSet::default();
    defs.extend(base::captures1(&MODEL_RE, content));
    defs.extend(base::captures1(&ENUM_RE, content));
    defs
}

fn extract_type_refs(content: &str) -> FxHashSet<String> {
    base::captures1(&TYPE_REF_RE, content)
        .filter(|t| !PRISMA_BUILTINS.contains(t.as_str()))
        .collect()
}

pub(crate) struct PrismaEdgeBuilder;

impl EdgeBuilder for PrismaEdgeBuilder {
    fn build(&self, fragments: &[Fragment], _repo_root: Option<&Path>) -> EdgeDict {
        let Some(schema_frags) =
            base::frags_where(fragments, |f| is_prisma_file(Path::new(f.path())))
        else {
            return FxHashMap::default();
        };

        let schema_w = EDGE_WEIGHTS["prisma_schema"].forward;
        let client_w = EDGE_WEIGHTS["prisma_client"].forward;
        let schema_rev = EDGE_WEIGHTS["prisma_schema"].reverse_factor;
        let client_rev = EDGE_WEIGHTS["prisma_client"].reverse_factor;

        let schemas = base::DefIndex::new(&schema_frags, schema_rev, extract_defs);

        let mut edges: EdgeDict = FxHashMap::default();

        for f in &schema_frags {
            let self_defs = extract_defs(&f.content);
            let trefs = extract_type_refs(&f.content);
            schemas.link_except(&mut edges, &f.id, trefs, &self_defs, schema_w);
        }

        let consumer_frags: Vec<&Fragment> = fragments
            .iter()
            .filter(|f| is_prisma_consumer(Path::new(f.path())) && CLIENT_RE.is_match(&f.content))
            .collect();
        for cf in &consumer_frags {
            for sf in &schema_frags {
                if cf.id != sf.id {
                    add_edge(&mut edges, &cf.id, &sf.id, client_w, client_rev);
                }
            }
        }

        edges
    }

    discover_by_refs!(is_prisma_file, |c| {
        extract_type_refs(c)
            .into_iter()
            .chain(["prisma".to_string()])
    });
}
