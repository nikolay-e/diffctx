pub(crate) mod base;
mod config_edges;
mod document;
mod history;
mod semantic;
mod similarity;
mod structural;

use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use tracing::debug;

use crate::graph::{
    CappedEdges, CompactEdge, EdgeCapStats, RankedCandidate, SourceTopK, SuppressionFactors,
    cap_out_edges_per_source, dedup_compact_edges, intern_fragment_nodes, push_bounded_top_k,
};
use diffctx_base::types::{EdgeCategory, FragmentId};
use diffctx_config::config::limits::read_max_out_edges_per_node;

type EdgeDict = FxHashMap<(FragmentId, FragmentId), f64>;

use diffctx_base::types::Fragment;

use self::base::EdgeBuilder;

/// Raw-weight floor above which a Semantic, Config or TestEdge edge counts as
/// a naming channel (imports/using, calls, type and member refs at >=0.35 and
/// test_direct/test_naming at 0.60/0.50 clear it; tags fallback at 0.30,
/// test_reverse at 0.30 and same-package/namespace markers at 0.05 stay
/// diffuse — `naming_reachable_files` walks undirected, so the reverse arc
/// adds nothing the forward one lacks).
const NAMING_WEIGHT_FLOOR: f64 = 0.30;

const EXPENSIVE_CATEGORIES: &[&str] = &["similarity", "history"];

struct BuilderCategory {
    name: &'static str,
    builders: fn() -> Vec<Box<dyn EdgeBuilder>>,
}

fn builder_categories() -> Vec<BuilderCategory> {
    vec![
        BuilderCategory {
            name: "semantic",
            builders: || semantic::get_semantic_builders(),
        },
        BuilderCategory {
            name: "structural",
            builders: || structural::get_structural_builders(),
        },
        BuilderCategory {
            name: "config",
            builders: || config_edges::get_config_builders(),
        },
        BuilderCategory {
            name: "document",
            builders: || document::get_document_builders(),
        },
        BuilderCategory {
            name: "similarity",
            builders: || similarity::get_similarity_builders(),
        },
        BuilderCategory {
            name: "history",
            builders: || history::get_history_builders(),
        },
    ]
}

/// `DIFFCTX_DISABLE_BUILDERS=python,tags` drops those builders from every
/// run. A measurement knife, not a tuning knob: the nightly builder-knife job
/// disables one builder at a time and asserts the corpus notices, which is
/// the only evidence a builder carries any case at all.
fn disabled_builders() -> FxHashSet<String> {
    std::env::var("DIFFCTX_DISABLE_BUILDERS")
        .unwrap_or_default()
        .split(',')
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect()
}

fn enabled_builders(cat: &BuilderCategory) -> Vec<Box<dyn EdgeBuilder>> {
    let disabled = disabled_builders();
    (cat.builders)()
        .into_iter()
        .filter(|b| !disabled.contains(&b.knife_name()))
        .collect()
}

fn get_all_builders() -> Vec<Box<dyn EdgeBuilder>> {
    let mut all = Vec::new();
    for cat in builder_categories() {
        all.extend(enabled_builders(&cat));
    }
    all
}

fn pack_pair(src: u32, dst: u32) -> u64 {
    ((src as u64) << 32) | dst as u64
}

struct LoggedEmission {
    src: u32,
    dst: u32,
    weight: f64,
}

/// Two-pass edge construction that never retains the raw edge universe
/// as keyed dictionaries and runs every builder exactly once.
///
/// Pass 1 runs every builder and records its emissions into a compact
/// per-builder log of (src, dst, weight) triples (16 bytes/edge, builder
/// tag implicit in the outer index); a first-seen scan in builder
/// registration order reproduces `dedup_compact_edges` semantics exactly
/// (each pair counted once, category from the first builder that
/// produced it) and yields per-node in-degree, per-source out-degree,
/// the semantic distinct-file fan counts, and a sorted `(src, dst) ->
/// category` lookup used only internally by pass 2 (below) — it is
/// *not* returned to the caller; `assemble_graph` derives the exported
/// category table from the post-cap edges instead, which is what keeps
/// it aligned with the CSR (see `graph::assemble_graph`).
///
/// Pass 2 replays the log instead of rerunning the builders, damps each
/// emission on the fly with the pass-1 hub-suppression factors — always
/// under the pair's canonical first-builder category — and keeps at most
/// K candidates per source per builder in a bounded min-heap, freeing
/// each builder's log shard as it is consumed. Any edge evicted from a
/// per-builder heap is outranked by K surviving same-source edges, so
/// the final merge + dedup + cap over the survivors is bit-identical to
/// capping the full materialized universe.
pub fn collect_capped_edges(
    fragments: &[Fragment],
    repo_root: Option<&Path>,
    skip_expensive: bool,
    ctx: &diffctx_snapshot::resource::RunContext,
) -> CappedEdges {
    let mut all_builders: Vec<(&str, Box<dyn EdgeBuilder>)> = Vec::new();
    for cat in builder_categories() {
        if skip_expensive && EXPENSIVE_CATEGORIES.contains(&cat.name) {
            debug!("skipping {} edge builders (skip_expensive=true)", cat.name);
            continue;
        }
        for builder in enabled_builders(&cat) {
            all_builders.push((cat.name, builder));
        }
    }
    collect_capped_edges_from(all_builders, fragments, repo_root, ctx)
}

/// The builder list is a parameter so the merge rules can be exercised with
/// builders that emit exactly the pair under test; the shipped list goes
/// through `collect_capped_edges`.
fn collect_capped_edges_from(
    all_builders: Vec<(&str, Box<dyn EdgeBuilder>)>,
    fragments: &[Fragment],
    repo_root: Option<&Path>,
    ctx: &diffctx_snapshot::resource::RunContext,
) -> CappedEdges {
    let (node_to_idx, idx_to_node) = intern_fragment_nodes(fragments);
    let category_weights = *diffctx_config::config::category_weights::CATEGORY_WEIGHTS;
    let builder_meta: Vec<(EdgeCategory, f64)> = all_builders
        .iter()
        .map(|(cat_name, builder)| {
            let category = EdgeCategory::from_str(builder.category_label().unwrap_or(cat_name));
            (category, category_weights.multiplier(category))
        })
        .collect();
    let fallback_flags: Vec<bool> = all_builders
        .iter()
        .map(|(_, builder)| builder.is_fallback())
        .collect();
    let key_table_flags: Vec<bool> = all_builders
        .iter()
        .map(|(_, builder)| builder.is_key_table())
        .collect();

    let per_builder: Vec<(Vec<LoggedEmission>, Vec<(String, String)>)> = all_builders
        .par_iter()
        .enumerate()
        .map(|(builder_idx, (name, builder))| {
            // A builder that starts after the deadline or the contribution
            // cap has fired contributes nothing: the graph is partial and
            // the coverage block says so.
            if !ctx.check() || ctx.over_contributions() {
                return (Vec::new(), Vec::new());
            }
            let _in_builder = ctx.enter();
            let t = std::time::Instant::now();
            let (edges, decided) = builder.build_deciding(fragments, repo_root);
            ctx.charge_remaining(edges.len() as u64);
            if std::env::var_os("DIFFCTX_TRACE_BUILDERS").is_some() {
                // The index is the registration order within
                // builder_categories(); category names alone cannot tell two
                // semantic builders apart when one of them floods.
                eprintln!(
                    "builder {name}[{builder_idx}]: {:.1}s, {} edges",
                    t.elapsed().as_secs_f64(),
                    edges.len()
                );
            }
            let mut log = Vec::with_capacity(edges.len());
            for ((src, dst), weight) in edges {
                let (Some(&s), Some(&d)) = (node_to_idx.get(&src), node_to_idx.get(&dst)) else {
                    continue;
                };
                log.push(LoggedEmission {
                    src: s,
                    dst: d,
                    weight,
                });
            }
            (log, decided)
        })
        .collect();
    drop(all_builders);
    let (mut per_builder_log, decided): (Vec<_>, Vec<_>) = per_builder.into_iter().unzip();

    // A name match between two files the typed key table has already ruled on
    // adds nothing: it linked them (and the pair has its typed edge) or it
    // refused them, and the shared word is no reason to overrule it. The same
    // holds between a changed environment record and a file that only spells
    // its name (a local constant), since the table resolved that name typed.
    let ruled_on: FxHashSet<(String, String)> = decided.into_iter().flatten().collect();
    if !ruled_on.is_empty() {
        for (builder_idx, log) in per_builder_log.iter_mut().enumerate() {
            if builder_meta[builder_idx].0 != EdgeCategory::KeyMatch {
                continue;
            }
            log.retain(|e| {
                let (a, b) = (
                    idx_to_node[e.src as usize].path.as_ref(),
                    idx_to_node[e.dst as usize].path.as_ref(),
                );
                let key = if a <= b { (a, b) } else { (b, a) };
                !ruled_on.contains(&(key.0.to_string(), key.1.to_string()))
            });
        }
    }

    // Fallback builders (tags) only count where the dedicated builders came
    // back empty: an emission survives only if at least one endpoint file has
    // no dedicated edge. Dedicated means a parsed reference (Semantic) or a
    // typed key link at naming strength — not a proximity channel
    // (structural, sibling, similarity, history), which nearly every file has
    // and would starve the fallback, and not the other config builders'
    // edges, whose pairs the tags mass measurably carries.
    // Dual coverage was measured as pure noise —
    // a tags edge duplicating a real import/call edge adds mass, not reach —
    // while a parser-degraded file genuinely has nothing else (#131).
    // A per-pair cross-language escape was tried and measured net-negative
    // (#217, 2026-08-19: −4/+0 corpus — `.ts`/`.tsx` count as different
    // languages, so same-project pairs slipped back in); a retry needs
    // language-FAMILY granularity first.
    if fallback_flags.iter().any(|&f| f) {
        let mut dedicated_files: FxHashSet<&str> = FxHashSet::default();
        for (builder_idx, log) in per_builder_log.iter().enumerate() {
            // Dedicated coverage is a parsed reference (Semantic) or a typed
            // key link at naming strength: the relation tags would only
            // duplicate. The other config builders' edges are different
            // relations (a selector, a config map) whose pair the tags mass
            // measurably carries, and a weak image key is below the floor.
            let counts = !fallback_flags[builder_idx]
                && (builder_meta[builder_idx].0 == EdgeCategory::Semantic
                    || key_table_flags[builder_idx]);
            if !counts {
                continue;
            }
            for e in log
                .iter()
                .filter(|e| !key_table_flags[builder_idx] || e.weight >= NAMING_WEIGHT_FLOOR)
            {
                dedicated_files.insert(idx_to_node[e.src as usize].path.as_ref());
                dedicated_files.insert(idx_to_node[e.dst as usize].path.as_ref());
            }
        }
        // A file of a language its dedicated builder parsed is not short of
        // edges: no edge there is the builder's answer, and a shared word
        // (a stdlib module name, a keyword) is no reference (#286). The
        // fallback stands in only for a language nobody parses here, or a
        // file the parser could not read.
        //
        // An extensionless file is the language its name or shebang declares
        // (Makefile, Dockerfile, `#!/bin/sh`) and shares its kind with no
        // other file when neither declares one: read off the empty extension,
        // one sourced shell script's edge took the fallback from every
        // Makefile (#412).
        let shebang_languages: FxHashMap<&str, &str> = fragments
            .iter()
            .filter(|f| f.id.start_line == 1 && Path::new(f.path()).extension().is_none())
            .filter_map(|f| {
                let language = diffctx_base::languages::sniff_language(f.path(), &f.content)?;
                Some((f.path(), language))
            })
            .collect();
        let kind_of = |p: &str| -> Option<String> {
            let path = Path::new(p);
            if path.extension().is_some() {
                return Some(diffctx_base::languages::file_ext(path));
            }
            diffctx_base::languages::get_language_for_file(p)
                .or_else(|| shebang_languages.get(p).copied())
                .map(str::to_owned)
        };
        let covered_kinds: FxHashSet<String> =
            dedicated_files.iter().filter_map(|p| kind_of(p)).collect();
        let parsed_files: FxHashSet<&str> = fragments
            .iter()
            .filter(|f| f.kind.is_definition_kind())
            .map(|f| f.path())
            .collect();
        // Declarative files (stylesheets, HCL, SQL, data) refer to each other
        // by names and literals no builder models yet; there the shared word
        // is still the only signal.
        const DECLARATIVE: &[&str] = &[
            ".css", ".scss", ".sass", ".less", ".tf", ".tfvars", ".hcl", ".sql", ".yaml", ".yml",
            ".json", ".toml", ".graphql", ".proto", ".prisma", ".xml",
        ];
        let needs_fallback = |p: &str| {
            !dedicated_files.contains(p)
                && kind_of(p).is_none_or(|kind| {
                    DECLARATIVE.contains(&kind.as_str())
                        || !covered_kinds.contains(&kind)
                        || !parsed_files.contains(p)
                })
        };
        for (builder_idx, log) in per_builder_log.iter_mut().enumerate() {
            if !fallback_flags[builder_idx] {
                continue;
            }
            log.retain(|e| {
                needs_fallback(idx_to_node[e.src as usize].path.as_ref())
                    || needs_fallback(idx_to_node[e.dst as usize].path.as_ref())
            });
        }
    }

    let n_nodes = idx_to_node.len();
    let mut in_degree = vec![0u32; n_nodes];
    let mut out_degree = vec![0u32; n_nodes];
    let mut category_entries: Vec<(u32, u32, EdgeCategory)> = Vec::new();
    let mut sem_out_files: FxHashMap<u32, FxHashSet<&str>> = FxHashMap::default();
    let mut raw_by_category: FxHashMap<EdgeCategory, u64> = FxHashMap::default();
    let mut deduped_by_category: FxHashMap<EdgeCategory, u64> = FxHashMap::default();
    let mut seen: FxHashSet<u64> = FxHashSet::default();
    for (builder_idx, log) in per_builder_log.iter().enumerate() {
        let (category, _) = builder_meta[builder_idx];
        *raw_by_category.entry(category).or_default() += log.len() as u64;
        for e in log {
            if !seen.insert(pack_pair(e.src, e.dst)) {
                continue;
            }
            *deduped_by_category.entry(category).or_default() += 1;
            in_degree[e.dst as usize] += 1;
            out_degree[e.src as usize] += 1;
            category_entries.push((e.src, e.dst, category));
            if category.acts_as_reference() {
                sem_out_files
                    .entry(e.src)
                    .or_default()
                    .insert(idx_to_node[e.dst as usize].path.as_ref());
            }
        }
    }
    drop(seen);
    let mut emissions_by_category: Vec<(EdgeCategory, u64, u64)> = raw_by_category
        .iter()
        .map(|(&category, &raw)| {
            let deduped = deduped_by_category.get(&category).copied().unwrap_or(0);
            (category, raw, deduped)
        })
        .collect();
    emissions_by_category.sort_unstable_by_key(|e| e.0.as_str());
    category_entries.sort_unstable_by_key(|e| (e.0, e.1));

    let mut sem_file_deg = vec![0u32; n_nodes];
    for (&src, files) in &sem_out_files {
        sem_file_deg[src as usize] = files.len() as u32;
    }
    drop(sem_out_files);

    let deduped_edge_count = category_entries.len();
    let factors = SuppressionFactors::from_counters(in_degree, sem_file_deg);
    let max_per_node = read_max_out_edges_per_node();

    let capped_per_builder: Vec<Vec<CompactEdge>> = per_builder_log
        .into_par_iter()
        .enumerate()
        .map(|(builder_idx, log)| {
            let (builder_category, multiplier) = builder_meta[builder_idx];
            let mut per_source: FxHashMap<u32, SourceTopK> = FxHashMap::default();
            for e in log {
                let category = category_entries
                    .binary_search_by_key(&(e.src, e.dst), |c| (c.0, c.1))
                    .map(|k| category_entries[k].2)
                    .unwrap_or(builder_category);
                let damped = factors.damp(e.weight * multiplier, category, e.src, e.dst);
                // Naming classification uses the RAW builder weight: the
                // channel constants are quantized (0.05 markers, 0.30 tags,
                // >=0.35 symbol/file-naming channels), so the floor selects a
                // fixed channel set rather than trading a scalar band; raw
                // rather than damped so a hub-suppressed import keeps its
                // naming status.
                // TestEdge included (#217): a `widget_test.go` in the same
                // package, or a `widget.test.ts` with no import, is related to
                // its source purely by naming convention — the exact relation
                // the admission gate reads — and no Semantic channel carries it.
                //
                // Classified under THIS emission's builder, not the pair's
                // canonical category: the weight is this builder's, so the
                // category the floor is read against must be too. Reading it
                // against the first builder's let a 0.05 semantic marker plus
                // a 0.8 similarity emission on the same pair pass as a naming
                // edge — the similarity weight cleared the floor wearing the
                // semantic label — and the merge ORs naming across builders,
                // so the admission gate then read a text-similarity link as a
                // naming relation.
                let naming = (builder_category == EdgeCategory::Semantic
                    || builder_category == EdgeCategory::Config
                    || builder_category == EdgeCategory::TestEdge)
                    && e.weight > NAMING_WEIGHT_FLOOR;
                push_bounded_top_k(
                    per_source.entry(e.src).or_default(),
                    RankedCandidate {
                        weight: damped,
                        dst: e.dst,
                        category,
                        naming,
                    },
                    max_per_node,
                );
            }
            let mut survivors =
                Vec::with_capacity(per_source.values().map(|h| h.len()).sum::<usize>());
            for (src, heap) in per_source {
                for Reverse(c) in heap {
                    survivors.push(CompactEdge {
                        src,
                        dst: c.dst,
                        weight: c.weight,
                        category: c.category,
                        naming: c.naming,
                    });
                }
            }
            survivors
        })
        .collect();

    let total: usize = capped_per_builder.iter().map(|v| v.len()).sum();
    let mut edges: Vec<CompactEdge> = Vec::with_capacity(total);
    for v in capped_per_builder {
        edges.extend(v);
    }
    dedup_compact_edges(&mut edges);
    cap_out_edges_per_source(&mut edges, max_per_node);
    ctx.record_usage(|u| u.final_edges = edges.len() as u64);

    let nodes_capped = out_degree
        .iter()
        .filter(|&&d| d as usize > max_per_node)
        .count();
    let cap_stats = EdgeCapStats {
        edges_before_cap: deduped_edge_count,
        edges_after_cap: edges.len(),
        edges_dropped_by_cap: deduped_edge_count - edges.len(),
        nodes_capped,
        max_out_edges_per_node: max_per_node,
        emissions_by_category,
    };

    CappedEdges {
        node_to_idx,
        idx_to_node,
        edges,
        cap_stats,
    }
}

pub(crate) fn discover_all_related_files(
    changed_files: &[PathBuf],
    all_candidates: &[PathBuf],
    repo_root: Option<&Path>,
    file_cache: Option<&FxHashMap<PathBuf, String>>,
    run: &diffctx_snapshot::resource::RunContext,
) -> Vec<PathBuf> {
    let mut discovered: FxHashMap<PathBuf, ()> = FxHashMap::default();
    let mut asked = 0u64;
    for builder in run.bounded(get_all_builders()) {
        asked += 1;
        for f in
            builder.discover_related_files(changed_files, all_candidates, repo_root, file_cache)
        {
            discovered.entry(f).or_insert(());
        }
    }
    diffctx_base::profile::count("discovery.builders", asked);
    let mut result: Vec<PathBuf> = discovered.into_keys().collect();
    result.sort();
    result
}

/// Files reachable from the core set through naming-class edges only, within
/// `max_depth` hops (#65 per-file admission). Diffuse channels (markers,
/// tags, similarity, structural stars) do not open a file; a file whose only
/// connection is proximity never enters the admissible set.
pub(crate) fn naming_reachable_files(
    capped: &CappedEdges,
    core_ids: &rustc_hash::FxHashSet<diffctx_base::types::FragmentId>,
    max_depth: usize,
) -> rustc_hash::FxHashSet<std::sync::Arc<str>> {
    reachable_files(capped, core_ids, max_depth, |e| e.naming)
}

/// Files reachable through DECLARED-relation edges — any Semantic, Config,
/// KeyMatch, Document or TestEdge channel — within `max_depth` hops.
/// Wider than `naming_reachable_files`: it admits the low-weight declared
/// channels (config keys, tags at 0.30, latex/terraform references) while
/// still refusing proximity, lexical similarity and co-change. This is the
/// admission bar for the singleton comparators (#211): they recover
/// weak-but-declared relations, which the strict naming floor was measured
/// to starve (8 recall regressions: config→code, terraform data sources,
/// latex packages).
///
/// The `> 0.05` floor is on the DAMPED weight (what CompactEdge carries):
/// same-package/namespace markers emit at exactly 0.05 raw and damping only
/// lowers, so they can never clear it — without the floor they made every
/// same-package sibling "declared" and the gate admitted the same junk it
/// exists to block (measured: 143 of 146 corpus improvements lost).
pub(crate) fn declared_reachable_files(
    capped: &CappedEdges,
    core_ids: &rustc_hash::FxHashSet<diffctx_base::types::FragmentId>,
    max_depth: usize,
) -> rustc_hash::FxHashSet<std::sync::Arc<str>> {
    reachable_files(capped, core_ids, max_depth, |e| {
        e.weight > 0.05
            && matches!(
                e.category,
                EdgeCategory::Semantic
                    | EdgeCategory::Config
                    | EdgeCategory::KeyMatch
                    | EdgeCategory::Document
                    | EdgeCategory::TestEdge
            )
    })
}

fn reachable_files(
    capped: &CappedEdges,
    core_ids: &rustc_hash::FxHashSet<diffctx_base::types::FragmentId>,
    max_depth: usize,
    keep: impl Fn(&CompactEdge) -> bool,
) -> rustc_hash::FxHashSet<std::sync::Arc<str>> {
    let n = capped.idx_to_node.len();
    // Undirected on purpose: a naming edge relates the PAIR of files. For
    // several channels the reverse emission (weight*reverse_factor) lands
    // below the naming floor, so a directed walk would reach the changed
    // set's dependencies but not all of its consumers — measured as 24
    // broken consumer-pull corpus cases (php one-hop, terraform dependents,
    // DI).
    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); n];
    for e in &capped.edges {
        if keep(e) {
            adj[e.src as usize].push(e.dst);
            adj[e.dst as usize].push(e.src);
        }
    }
    let mut seen = vec![false; n];
    let mut frontier: Vec<u32> = Vec::new();
    for (i, id) in capped.idx_to_node.iter().enumerate() {
        if core_ids.contains(id) {
            seen[i] = true;
            frontier.push(i as u32);
        }
    }
    let mut files: rustc_hash::FxHashSet<std::sync::Arc<str>> = frontier
        .iter()
        .map(|&i| capped.idx_to_node[i as usize].path.clone())
        .collect();
    for _ in 0..max_depth {
        let mut next = Vec::new();
        for &u in &frontier {
            for &v in &adj[u as usize] {
                if !seen[v as usize] {
                    seen[v as usize] = true;
                    files.insert(capped.idx_to_node[v as usize].path.clone());
                    next.push(v);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    files
}

#[cfg(test)]
mod fallback_gate_tests {
    use super::*;
    use rustc_hash::FxHashSet as Set;
    use std::sync::Arc;

    fn frag(path: &str, content: &str, idents: &[&str]) -> Fragment {
        Fragment {
            id: diffctx_base::types::FragmentId::new(Arc::from(path), 1, 10),
            kind: diffctx_base::types::FragmentKind::Function,
            content: Arc::from(content),
            identifiers: idents.iter().map(|s| s.to_string()).collect::<Set<_>>(),
            token_count: 10,
            symbol_name: None,
        }
    }

    #[test]
    fn tags_edges_survive_only_where_dedicated_builders_came_back_empty() {
        // a.rb and c.rb each require a sibling (a dedicated edge) and share an
        // identifier, but nothing requires between them. Two .xyz files have
        // no dedicated builder at all and share the same identifier.
        let fragments = vec![
            frag(
                "proj/a.rb",
                "require_relative \"bdep\"\nzzcommonzz = 1\n",
                &["zzcommonzz"],
            ),
            frag("proj/bdep.rb", "def bdecl\nend\n", &["bdecl"]),
            frag(
                "proj/c.rb",
                "require_relative \"ddep\"\nzzcommonzz = 1\n",
                &["zzcommonzz"],
            ),
            frag("proj/ddep.rb", "def ddecl\nend\n", &["ddecl"]),
            frag("proj/u1.xyz", "zzcommonzz here\n", &["zzcommonzz"]),
            frag("proj/u2.xyz", "zzcommonzz there\n", &["zzcommonzz"]),
        ];
        let capped = collect_capped_edges(
            &fragments,
            None,
            false,
            &diffctx_snapshot::resource::RunContext::unbounded(),
        );
        assert!(
            has_fallback_pair(&capped, "u1.xyz", "u2.xyz"),
            "fallback must still connect files no dedicated builder covers"
        );
        assert!(
            !has_fallback_pair(&capped, "a.rb", "c.rb"),
            "a tags-only link between two dedicated-covered files is the measured noise class (#131)"
        );
    }

    /// The files written to a temporary repository: the cells read a snapshot, so a
    /// test of the languages they cover needs one. The fragments name the files by
    /// their repository paths.
    fn repository_of(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        for (path, content) in files {
            let at = dir.path().join(path);
            std::fs::create_dir_all(at.parent().expect("a parent")).expect("a directory");
            std::fs::write(at, content).expect("a file");
        }
        let git = |args: &[&str]| {
            let out = diffctx_snapshot::snapshot::git_command(dir.path())
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .expect("git runs");
            assert!(out.status.success(), "git {args:?} failed");
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-q",
            "-m",
            "tree",
        ]);
        dir
    }

    // Category matters: two files in one directory legitimately share a
    // structural sibling edge; the class under test is the tags fallback link.
    fn has_fallback_pair(capped: &CappedEdges, a: &str, b: &str) -> bool {
        let node_path = |idx: u32| capped.idx_to_node[idx as usize].path.clone();
        capped.edges.iter().any(|e| {
            if e.category != EdgeCategory::KeyMatch {
                return false;
            }
            let s = node_path(e.src);
            let d = node_path(e.dst);
            (s.ends_with(a) && d.ends_with(b)) || (s.ends_with(b) && d.ends_with(a))
        })
    }

    /// A typed key link is a parsed relation like an import: the files it
    /// joins keep no tags edge on top of it, which is the same noise as a
    /// duplicated import edge (#131) on the files that had no import channel.
    #[test]
    fn a_typed_key_link_stands_in_for_the_tags_edge_on_the_same_pair() {
        let files = [
            (
                "app/server.py",
                "import os\n\ndef boot():\n    return os.environ[\"REDIS_URL\"]\n# zzsharedzz\n",
            ),
            (
                "deploy/server.yaml",
                "kind: Deployment\nspec:\n  containers:\n    - name: s\n      env:\n        - name: REDIS_URL\n          value: x\n# zzsharedzz\n",
            ),
            ("notes/a.xyz", "zzsharedzz here\n"),
            ("notes/b.xyz", "zzsharedzz there\n"),
        ];
        let fragments: Vec<Fragment> = files
            .iter()
            .flat_map(|(p, content)| diffctx_facts::parsers::fragment_file(Arc::from(*p), content))
            .collect();
        let capped = collect_capped_edges(
            &fragments,
            None,
            false,
            &diffctx_snapshot::resource::RunContext::unbounded(),
        );
        let categories = |a: &str, b: &str| -> std::collections::BTreeSet<&'static str> {
            let path = |idx: u32| capped.idx_to_node[idx as usize].path.clone();
            capped
                .edges
                .iter()
                .filter(|e| {
                    let (s, d) = (path(e.src), path(e.dst));
                    (s.ends_with(a) && d.ends_with(b)) || (s.ends_with(b) && d.ends_with(a))
                })
                .map(|e| e.category.as_str())
                .collect()
        };
        assert_eq!(
            categories("app/server.py", "deploy/server.yaml"),
            ["config"].into_iter().collect(),
            "the pair keeps the typed link and no tags edge beside it"
        );
        assert!(
            categories("notes/a.xyz", "notes/b.xyz").contains("key_match"),
            "files no dedicated builder covers keep the fallback"
        );
    }

    /// Two definitions of one variable in two units: the typed key table
    /// refuses to link them, and the shared word must not overrule it by
    /// another name.
    #[test]
    fn a_pair_the_key_table_refused_gets_no_name_match() {
        let files = [
            ("svc/api/Dockerfile", "FROM python:3.12\n"),
            ("svc/api/.env.example", "ZZSINKURL=http://a\n"),
            ("svc/worker/Dockerfile", "FROM python:3.12\n"),
            ("svc/worker/.env.example", "ZZSINKURL=http://b\n"),
        ];
        let fragments: Vec<Fragment> = files
            .iter()
            .flat_map(|(p, content)| diffctx_facts::parsers::fragment_file(Arc::from(*p), content))
            .collect();
        let capped = collect_capped_edges(
            &fragments,
            None,
            false,
            &diffctx_snapshot::resource::RunContext::unbounded(),
        );
        assert!(
            !has_fallback_pair(&capped, "svc/api/.env.example", "svc/worker/.env.example"),
            "the table ruled on this pair"
        );
    }

    /// The variable the change sets is tied typed to its reader; a load-test
    /// script that only spells the same word as a local constant is not what
    /// the change reaches, so the name match drops that pair. Without the
    /// reader the key is unresolved and the name match is all there is.
    #[test]
    fn a_resolved_variable_is_not_name_matched_to_a_local_constant() {
        let diff = "diff --git a/svc/app.env b/svc/app.env\n--- a/svc/app.env\n+++ b/svc/app.env\n@@ -1 +1 @@\n+ZZSINKHOST=http://a\n";
        let env = ("svc/app.env", "ZZSINKHOST=http://a\n");
        let reader = (
            "svc/app.py",
            "import os\n\ndef boot():\n    return os.environ[\"ZZSINKHOST\"]\n",
        );
        let constant = ("tools/loadtest.py", "ZZSINKHOST = \"http://localhost:9\"\n");
        let key_match = |files: &[(&str, &str)]| {
            let fragments: Vec<Fragment> = files
                .iter()
                .flat_map(|(p, content)| {
                    diffctx_facts::parsers::fragment_file(Arc::from(*p), content)
                })
                .collect();
            let ctx = diffctx_snapshot::resource::RunContext::unbounded();
            ctx.set_changed_lines(diffctx_base::changed_lines::ChangedLines::from_diff(diff));
            let capped = collect_capped_edges(&fragments, None, false, &ctx);
            has_fallback_pair(&capped, "svc/app.env", "tools/loadtest.py")
        };
        assert!(
            key_match(&[env, constant]),
            "an unresolved key keeps the name match"
        );
        assert!(
            !key_match(&[env, reader, constant]),
            "a typed key owns its name"
        );
    }

    /// `proj/a.rb` is dedicated (it requires a sibling) and shares one name with
    /// each other file, so that file alone decides whether its tags edge
    /// stands. `.rb`, `.proto` and shell are covered by the dedicated edges of
    /// `a.rb`, `s1.proto` and `bin/run`.
    #[test]
    fn each_branch_of_the_gate_decides_the_pair_it_owns() {
        let unread = |path: &str, content: &str, idents: &[&str]| Fragment {
            kind: diffctx_base::types::FragmentKind::Chunk,
            ..frag(path, content, idents)
        };
        let fragments = vec![
            frag(
                "proj/a.rb",
                "require_relative \"bdep\"\n",
                &["zzparsedzz", "zzunreadzz", "zzdeclzz", "zzscriptzz"],
            ),
            frag("proj/bdep.rb", "def bdecl\nend\n", &[]),
            frag("proj/s1.proto", "import \"s2.proto\";\n", &[]),
            frag("proj/s2.proto", "message Bar {}\n", &[]),
            frag("bin/run", "#!/bin/sh\n. ./lib/env.sh\n", &[]),
            frag("lib/env.sh", "export LEVEL=1\n", &[]),
            frag("proj/e.rb", "zzparsedzz = 1\n", &["zzparsedzz"]),
            unread("proj/f.rb", "zzunreadzz = \n", &["zzunreadzz"]),
            frag("proj/g.proto", "message Foo {}\n", &["zzdeclzz"]),
            frag("bin/other", "#!/bin/sh\nzzscriptzz\n", &["zzscriptzz"]),
        ];
        let written: Vec<(&str, &str)> = fragments
            .iter()
            .map(|f| (f.path(), f.content.as_ref()))
            .collect();
        let repository = repository_of(&written);
        let capped = collect_capped_edges(
            &fragments,
            Some(repository.path()),
            false,
            &diffctx_snapshot::resource::RunContext::unbounded(),
        );
        assert!(
            !has_fallback_pair(&capped, "proj/a.rb", "proj/e.rb"),
            "a parsed file of a covered language: no edge is its builder's answer (#286)"
        );
        assert!(
            has_fallback_pair(&capped, "proj/a.rb", "proj/f.rb"),
            "a file its parser could not read keeps the fallback"
        );
        assert!(
            has_fallback_pair(&capped, "proj/a.rb", "proj/g.proto"),
            "a declarative file keeps the fallback in a covered language"
        );
        assert!(
            !has_fallback_pair(&capped, "proj/a.rb", "bin/other"),
            "an extensionless script is the language its shebang names, covered by `bin/run`"
        );
    }

    fn semantic_edges_touching(
        path: &str,
        files: &[(&str, &str)],
    ) -> std::collections::BTreeSet<String> {
        let fragments: Vec<Fragment> = files
            .iter()
            .flat_map(|(p, content)| diffctx_facts::parsers::fragment_file(Arc::from(*p), content))
            .collect();
        let repository = repository_of(files);
        let capped = collect_capped_edges(
            &fragments,
            Some(repository.path()),
            false,
            &diffctx_snapshot::resource::RunContext::unbounded(),
        );
        let node = |idx: u32| &capped.idx_to_node[idx as usize];
        let name = |idx: u32| {
            let id = node(idx);
            format!("{}:{}-{}", id.path, id.start_line, id.end_line)
        };
        capped
            .edges
            .iter()
            .filter(|e| matches!(e.category, EdgeCategory::Semantic | EdgeCategory::KeyMatch))
            .filter(|e| node(e.src).path.as_ref() == path || node(e.dst).path.as_ref() == path)
            .map(|e| format!("{} -> {}", name(e.src), name(e.dst)))
            .collect()
    }

    /// #412: every extensionless file used to be of kind "", so the shell edge
    /// `bin/deploy` gets from sourcing `lib/common.sh` marked the Makefile's
    /// kind as covered and took the fallback edges from it.
    #[test]
    fn an_unrelated_shell_script_leaves_a_makefile_its_fallback_edges() {
        let project = [
            (
                "Makefile",
                "release:\n\tpython3 tools/publish.py publish_release_artifact\n\nclean:\n\trm -rf dist\n",
            ),
            (
                "tools/cli.py",
                "from tools.publish import publish_release_artifact\n\n\ndef main():\n    return publish_release_artifact()\n",
            ),
            (
                "tools/publish.py",
                "import sys\n\n\ndef publish_release_artifact():\n    return \"dist/app.whl\"\n\n\nif __name__ == \"__main__\":\n    print(publish_release_artifact())\n",
            ),
        ];
        let script = [
            ("bin/deploy", "#!/bin/sh\n. ./lib/common.sh\nsay_hello\n"),
            ("lib/common.sh", "say_hello() {\n  echo hello\n}\n"),
        ];
        let alone = semantic_edges_touching("Makefile", &project);
        assert!(
            alone
                .iter()
                .any(|e| e.starts_with("Makefile:") && e.contains(" -> tools/publish.py:")),
            "the shared name is what links the Makefile to the function it runs: {alone:#?}"
        );
        let beside_a_script =
            semantic_edges_touching("Makefile", &[&project[..], &script[..]].concat());
        assert_eq!(
            beside_a_script, alone,
            "a shell script sourcing a library elsewhere changed the Makefile's edges"
        );
    }
}

#[cfg(test)]
mod knife_tests {
    use super::*;

    #[test]
    fn every_builder_has_a_distinct_knife_name() {
        let names: Vec<String> = get_all_builders().iter().map(|b| b.knife_name()).collect();
        let distinct: FxHashSet<&String> = names.iter().collect();
        assert_eq!(
            distinct.len(),
            names.len(),
            "duplicate knife names: {names:?}"
        );
        for expected in ["python", "shell", "tags", "perl", "terraform"] {
            assert!(
                names.iter().any(|n| n == expected),
                "{expected} missing from {names:?}"
            );
        }
    }
}

#[cfg(test)]
mod naming_merge_tests {
    use super::*;
    use rustc_hash::FxHashSet as Set;
    use std::sync::Arc;

    struct FixedPair {
        label: &'static str,
        weight: f64,
    }

    impl EdgeBuilder for FixedPair {
        fn build(&self, fragments: &[Fragment], _repo_root: Option<&Path>) -> EdgeDict {
            let mut edges = EdgeDict::default();
            edges.insert(
                (fragments[0].id.clone(), fragments[1].id.clone()),
                self.weight,
            );
            edges
        }
        fn category_label(&self) -> Option<&str> {
            Some(self.label)
        }
    }

    fn frag(path: &str) -> Fragment {
        Fragment {
            id: diffctx_base::types::FragmentId::new(Arc::from(path), 1, 10),
            kind: diffctx_base::types::FragmentKind::Function,
            content: Arc::from("x"),
            identifiers: Set::default(),
            token_count: 10,
            symbol_name: None,
        }
    }

    fn naming_of(builders: Vec<(&'static str, Box<dyn EdgeBuilder>)>) -> bool {
        let fragments = vec![frag("proj/a.py"), frag("proj/b.py")];
        let capped = collect_capped_edges_from(
            builders,
            &fragments,
            None,
            &diffctx_snapshot::resource::RunContext::unbounded(),
        );
        assert_eq!(capped.edges.len(), 1, "one merged pair expected");
        capped.edges[0].naming
    }

    /// A weak semantic marker and a strong similarity emission on one pair.
    /// The pair's canonical category is Semantic (first builder), and the
    /// merge takes the max weight — 0.8 — so reading the floor against the
    /// canonical category made this a naming edge. Neither emission is one on
    /// its own terms, so the merge must not be either.
    #[test]
    fn a_strong_similarity_emission_does_not_inherit_naming_from_a_weak_semantic_one() {
        let naming = naming_of(vec![
            (
                "semantic",
                Box::new(FixedPair {
                    label: "semantic",
                    weight: 0.05,
                }),
            ),
            (
                "similarity",
                Box::new(FixedPair {
                    label: "similarity",
                    weight: 0.8,
                }),
            ),
        ]);
        assert!(
            !naming,
            "similarity weight cleared the floor under the semantic label"
        );
    }

    #[test]
    fn a_semantic_emission_above_the_floor_is_a_naming_edge() {
        let naming = naming_of(vec![(
            "semantic",
            Box::new(FixedPair {
                label: "semantic",
                weight: 0.5,
            }),
        )]);
        assert!(naming);
    }
}
