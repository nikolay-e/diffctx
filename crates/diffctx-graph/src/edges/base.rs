use std::path::{Path, PathBuf};

use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

use diffctx_base::languages::file_ext;
use diffctx_base::types::{Fragment, FragmentId};
use diffctx_config::config::edge_weights::SEMANTIC_DISCOVERY;
use diffctx_config::config::extensions::CODE_EXTENSIONS;
use diffctx_config::config::weights::EDGE_WEIGHTS;

use super::EdgeDict;

pub(crate) use diffctx_base::paths::{index_key_of, normalize_lexical};
pub(crate) use diffctx_snapshot::resource::read_file_cached;

pub(crate) trait EdgeBuilder: Send + Sync {
    fn build(&self, fragments: &[Fragment], repo_root: Option<&Path>) -> EdgeDict;

    fn discover_related_files(
        &self,
        _changed: &[PathBuf],
        _candidates: &[PathBuf],
        _repo_root: Option<&Path>,
        _file_cache: Option<&FxHashMap<PathBuf, String>>,
    ) -> Vec<PathBuf> {
        vec![]
    }

    fn category_label(&self) -> Option<&str> {
        None
    }

    /// `PythonEdgeBuilder` -> `python`: the name `DIFFCTX_DISABLE_BUILDERS`
    /// matches against.
    fn knife_name(&self) -> String {
        let type_name = std::any::type_name::<Self>();
        let short = type_name.rsplit("::").next().unwrap_or(type_name);
        short.trim_end_matches("EdgeBuilder").to_ascii_lowercase()
    }

    /// A coverage-of-last-resort builder: its edges only count where the
    /// dedicated builders produced nothing. The dual-coverage attempt this
    /// gate encodes was measured as a 100% noise regression (#131) — tags
    /// edges duplicating real semantic edges add no reach, only mass.
    fn is_fallback(&self) -> bool {
        false
    }

    /// `build`, and the pairs of files this builder has taken a position on
    /// without linking them: the typed key table names two files that hold
    /// the same key and refuses to join them (two definitions in two units),
    /// and an untyped name match between those files adds nothing to that.
    /// The same goes for a changed record's file and a file that spells the
    /// name of a variable the table tied typed, without a record of its own.
    fn build_deciding(
        &self,
        fragments: &[Fragment],
        repo_root: Option<&Path>,
    ) -> (EdgeDict, Vec<(String, String)>) {
        (self.build(fragments, repo_root), Vec::new())
    }

    /// The typed key table: its links at naming strength count as a file's
    /// dedicated coverage, so the tags fallback does not stand beside them.
    fn is_key_table(&self) -> bool {
        false
    }
}

static INDEX_FILE_STEMS: LazyLock<FxHashSet<&str>> =
    LazyLock::new(|| ["__init__", "index", "mod"].iter().copied().collect());

/// JVM source roots: `src/<source set>/<language>/` precedes the package
/// path in Gradle and Maven layouts, so `src/test/kotlin/com/acme/FooTest`
/// is the module `com.acme.FooTest`, the name its imports spell.
const JVM_SOURCE_LANGUAGES: &[&str] = &["java", "kotlin", "scala", "groovy"];

fn strip_source_prefix(parts: &[&str]) -> Vec<String> {
    for (i, part) in parts.iter().enumerate() {
        if *part == "src" || *part == "lib" || *part == "packages" {
            let mut rest = &parts[i + 1..];
            if *part == "src" && rest.len() > 2 && JVM_SOURCE_LANGUAGES.contains(&rest[1]) {
                rest = &rest[2..];
            }
            return rest.iter().map(|s| s.to_string()).collect();
        }
    }
    parts.iter().map(|s| s.to_string()).collect()
}

fn strip_file_extension(stem: &str) -> &str {
    for ext in CODE_EXTENSIONS.iter() {
        if let Some(stripped) = stem.strip_suffix(ext) {
            return stripped;
        }
    }
    stem
}

pub(crate) fn path_to_module(path: &Path, repo_root: Option<&Path>) -> String {
    let effective = if let Some(root) = repo_root {
        if path.is_absolute() {
            path.strip_prefix(root).unwrap_or(path)
        } else {
            path
        }
    } else {
        path
    };

    let parts_raw: Vec<&str> = effective.iter().filter_map(|c| c.to_str()).collect();
    let mut parts = strip_source_prefix(&parts_raw);

    if let Some(last) = parts.last_mut() {
        let stripped = strip_file_extension(last).to_string();
        *last = stripped;
    }

    if let Some(last) = parts.last() {
        if INDEX_FILE_STEMS.contains(last.as_str()) {
            parts.pop();
        }
    }

    parts.join(".")
}

pub(crate) struct FragmentIndex {
    pub by_name: FxHashMap<String, Vec<FragmentId>>,
    /// Lowercased path table plus a component→paths posting list, so a path
    /// reference resolves by looking up its last component instead of scanning
    /// every indexed path. Every accepted alignment (equal, suffix, prefix,
    /// interior) requires each reference component to appear as a whole path
    /// component, so the last component is a complete candidate filter. Each
    /// entry carries the file's representative fragment: a path reference is a
    /// file-level relation and endorses the file, not each sibling (see
    /// `file_representatives` on the accepted reachability trade, #208).
    lower_paths: Vec<(String, FragmentId)>,
    component_to_paths: FxHashMap<String, Vec<u32>>,
    root: Option<PathBuf>,
}

impl FragmentIndex {
    pub(crate) fn new(fragments: &[Fragment], repo_root: Option<&Path>) -> Self {
        let mut by_name: FxHashMap<String, Vec<FragmentId>> = FxHashMap::default();

        for f in fragments {
            let path = Path::new(f.path());
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                by_name
                    .entry(name.to_lowercase())
                    .or_default()
                    .push(f.id.clone());
            }
        }

        // One entry per FILE, keyed on the repo-relative posix path (the form
        // path references are written in). Indexing every path variant put
        // the same file under 2-3 keys, so `MAX_FILES_PER_PATH_REF` counted
        // duplicate keys and silently halved (#207) — and the absolute keys'
        // host directory components (`/home/runner/work/...`) matched
        // references they had nothing to do with.
        let reps = file_representatives(fragments);
        let mut lower_paths: Vec<(String, FragmentId)> = Vec::with_capacity(reps.len());
        let mut component_to_paths: FxHashMap<String, Vec<u32>> = FxHashMap::default();
        let mut indexed_files: FxHashSet<&str> = FxHashSet::default();
        for f in fragments {
            if !indexed_files.insert(f.path()) {
                continue;
            }
            let Some(rep) = reps.get(f.path()) else {
                continue;
            };
            let matchable = repo_root
                .and_then(|root| Path::new(f.path()).strip_prefix(root).ok())
                .map_or_else(
                    || diffctx_base::paths::to_posix_display(f.path().into()),
                    |rel| diffctx_base::paths::to_posix_display(rel.to_string_lossy()),
                );
            let idx = lower_paths.len() as u32;
            let lower = matchable.to_lowercase();
            for comp in lower.split('/').filter(|c| !c.is_empty()) {
                let posting = component_to_paths.entry(comp.to_string()).or_default();
                if posting.last() != Some(&idx) {
                    posting.push(idx);
                }
            }
            lower_paths.push((lower, rep.clone()));
        }

        Self {
            by_name,
            lower_paths,
            component_to_paths,
            root: repo_root.map(Path::to_path_buf),
        }
    }
}

/// One representative fragment per file — the largest by token count, ties
/// resolved by position (the earliest, then the shortest), so every caller
/// names the same fragment whatever order it holds the fragments in: the
/// edge builders see a language's subset, the scorer sees them all, and a
/// seed lifted to "its file" must land where the import edges landed.
/// This is the semantics `SiblingEdgeBuilder`
/// always used for its file-level edges; file-level *relations* (an include,
/// a header/impl pair, a path reference) link representatives rather than
/// every-fragment-to-every-fragment, because the relation names the file. A
/// change endorsing a file diffusely must not outweigh a call edge naming one
/// symbol — the fragment-pair encoding gave both the same weight, which is
/// simultaneously the quadratic edge blow-up (envoy: 22M c-family edges) and
/// the file-level noise mechanism of #65. The file's other fragments are
/// reachable only through nesting and naming edges: an intra-file star that
/// spread the relation to every sibling was measured net-negative on the
/// corpus (#208) and removed — an accepted trade: a file-level relation
/// endorses the file, not each of its siblings.
pub(crate) fn file_representatives<'a>(
    fragments: impl IntoIterator<Item = &'a Fragment>,
) -> FxHashMap<String, FragmentId> {
    let mut file_to_rep: FxHashMap<String, (u32, FragmentId)> = FxHashMap::default();

    for f in fragments {
        let better = |cur: &(u32, FragmentId)| {
            f.token_count > cur.0
                || (f.token_count == cur.0
                    && (f.id.start_line, f.id.end_line) < (cur.1.start_line, cur.1.end_line))
        };
        match file_to_rep.get(f.path()) {
            Some(cur) if !better(cur) => {}
            _ => {
                file_to_rep.insert(f.path().to_string(), (f.token_count, f.id.clone()));
            }
        }
    }

    file_to_rep
        .into_iter()
        .map(|(path, (_, id))| (path, id))
        .collect()
}

/// The fragments a builder recognises, or `None` when there are none —
/// the prelude 37 builders open the same way with.
pub(crate) fn frags_where<'a>(
    fragments: &'a [Fragment],
    keep: impl Fn(&&'a Fragment) -> bool,
) -> Option<Vec<&'a Fragment>> {
    let mine: Vec<&Fragment> = fragments.iter().filter(keep).collect();
    (!mine.is_empty()).then_some(mine)
}

/// A builder's definitions by name, as `key` spells it (in lower case unless case tells two
/// names apart), and the reverse factor every edge to them carries.
pub(crate) struct DefIndex {
    key: fn(&str) -> String,
    pub by_name: FxHashMap<String, Vec<FragmentId>>,
    pub reverse_factor: f64,
}

impl DefIndex {
    pub(crate) fn new<I: IntoIterator<Item = String>>(
        frags: &[&Fragment],
        reverse_factor: f64,
        defs: impl Fn(&str) -> I,
    ) -> Self {
        Self::keyed(str::to_lowercase, frags, reverse_factor, defs)
    }

    pub(crate) fn keyed<I: IntoIterator<Item = String>>(
        key: fn(&str) -> String,
        frags: &[&Fragment],
        reverse_factor: f64,
        defs: impl Fn(&str) -> I,
    ) -> Self {
        let mut by_name: FxHashMap<String, Vec<FragmentId>> = FxHashMap::default();
        for f in frags {
            for name in defs(&f.content) {
                by_name.entry(key(&name)).or_default().push(f.id.clone());
            }
        }
        Self {
            key,
            by_name,
            reverse_factor,
        }
    }

    pub(crate) fn link_one(&self, edges: &mut EdgeDict, src: &FragmentId, name: &str, weight: f64) {
        if let Some(targets) = self.by_name.get(&(self.key)(name)) {
            add_edges_from_ids(edges, src, targets, weight, self.reverse_factor);
        }
    }

    pub(crate) fn link<S: AsRef<str>>(
        &self,
        edges: &mut EdgeDict,
        src: &FragmentId,
        names: impl IntoIterator<Item = S>,
        weight: f64,
    ) {
        for name in names {
            self.link_one(edges, src, name.as_ref(), weight);
        }
    }

    /// `link` without the names `src` defines itself.
    pub(crate) fn link_except<S: AsRef<str>>(
        &self,
        edges: &mut EdgeDict,
        src: &FragmentId,
        names: impl IntoIterator<Item = S>,
        self_defs: &FxHashSet<String>,
        weight: f64,
    ) {
        let foreign = names.into_iter().filter(|n| {
            let name: &str = n.as_ref();
            !self_defs.contains(name)
        });
        self.link(edges, src, foreign, weight);
    }
}

/// A language whose files name each other by import and by definition: what its builder
/// links with.
pub(crate) struct Names {
    pub idx: FragmentIndex,
    pub edges: EdgeDict,
    pub defs: DefIndex,
}

/// The edges of the files `mine` recognises: `link` draws those of one fragment, told the
/// names it defines itself. Each carries the reverse factor of the weight row `import`.
pub(crate) fn named_edges(
    fragments: &[Fragment],
    repo_root: Option<&Path>,
    mine: fn(&Path) -> bool,
    extract_defs: fn(&str) -> FxHashSet<String>,
    import: &str,
    link: impl Fn(&mut Names, &Fragment, &FxHashSet<String>),
) -> EdgeDict {
    let Some(frags) = frags_where(fragments, |f| mine(Path::new(f.path()))) else {
        return FxHashMap::default();
    };
    let mut names = Names {
        idx: FragmentIndex::new(fragments, repo_root),
        edges: FxHashMap::default(),
        defs: DefIndex::new(&frags, EDGE_WEIGHTS[import].reverse_factor, extract_defs),
    };
    for f in frags {
        link(&mut names, f, &extract_defs(&f.content));
    }
    names.edges
}

impl Names {
    pub(crate) fn import(&mut self, f: &Fragment, name: &str, row: &str) {
        let (weight, reverse) = (EDGE_WEIGHTS[row].forward, self.defs.reverse_factor);
        link_by_name(&f.id, name, &self.idx, &mut self.edges, weight, reverse);
    }

    /// The names `f` uses, without those it defines itself.
    pub(crate) fn uses<S: AsRef<str>>(
        &mut self,
        f: &Fragment,
        names: impl IntoIterator<Item = S>,
        own: &FxHashSet<String>,
        row: &str,
    ) {
        let weight = EDGE_WEIGHTS[row].forward;
        self.defs
            .link_except(&mut self.edges, &f.id, names, own, weight);
    }
}

pub(crate) fn add_edge(
    edges: &mut EdgeDict,
    src: &FragmentId,
    dst: &FragmentId,
    weight: f64,
    reverse_factor: f64,
) {
    let key_fwd = (src.clone(), dst.clone());
    let existing_fwd = edges.get(&key_fwd).copied().unwrap_or(0.0);
    if weight > existing_fwd {
        edges.insert(key_fwd, weight);
    }
    let rev_w = weight * reverse_factor;
    let key_rev = (dst.clone(), src.clone());
    let existing_rev = edges.get(&key_rev).copied().unwrap_or(0.0);
    if rev_w > existing_rev {
        edges.insert(key_rev, rev_w);
    }
}

pub(crate) fn add_edge_unidirectional(
    edges: &mut EdgeDict,
    src: &FragmentId,
    dst: &FragmentId,
    weight: f64,
) {
    let key = (src.clone(), dst.clone());
    let existing = edges.get(&key).copied().unwrap_or(0.0);
    if weight > existing {
        edges.insert(key, weight);
    }
}

pub(crate) fn add_edges_from_ids(
    edges: &mut EdgeDict,
    src: &FragmentId,
    targets: &[FragmentId],
    weight: f64,
    reverse_factor: f64,
) {
    for target in targets {
        if target != src {
            add_edge(edges, src, target, weight, reverse_factor);
        }
    }
}

/// Links a fragment to every definition of the members it uses, in the other files `related`
/// says it already names; a member defined in over `max_files` files links nothing.
pub(crate) fn link_member_uses(
    edges: &mut EdgeDict,
    user: &Fragment,
    uses: impl IntoIterator<Item = String>,
    defs: &FxHashMap<String, Vec<FragmentId>>,
    max_files: usize,
    related: impl Fn(&str, &str) -> bool,
    (weight, reverse_factor): (f64, f64),
) {
    let own = user.symbol_name.as_deref().map(str::to_lowercase);
    for member in uses {
        let Some(defs) = defs.get(&member).filter(|_| own.as_ref() != Some(&member)) else {
            continue;
        };
        let mut files: FxHashSet<&str> = FxHashSet::default();
        let spread = defs
            .iter()
            .any(|d| files.insert(&d.path) && files.len() > max_files);
        if spread {
            continue;
        }
        for d in defs {
            if *d.path != *user.path() && related(user.path(), &d.path) {
                add_edge(edges, &user.id, d, weight, reverse_factor);
            }
        }
    }
}

pub(crate) fn sorted(paths: FxHashSet<PathBuf>) -> Vec<PathBuf> {
    let mut sorted: Vec<PathBuf> = paths.into_iter().collect();
    sorted.sort();
    sorted
}

pub(crate) fn link_by_name(
    src_id: &FragmentId,
    name: &str,
    idx: &FragmentIndex,
    edges: &mut EdgeDict,
    weight: f64,
    reverse_factor: f64,
) {
    // A path-shaped reference (`crate_a/Cargo.toml`) is a path reference and
    // resolves component-aligned; a bare basename resolves to every file
    // carrying it — its representative, one edge per file — and abstains
    // above the ambiguity bar. The first fragment of the first same-named
    // file was an arbitrary pick: `config.yaml`, `main.go`, `index.js` all
    // have dozens.
    if name.contains('/') {
        link_by_path_match(src_id, name, idx, edges, weight, reverse_factor);
        return;
    }
    let target = name.to_lowercase();
    let matched: Vec<&FragmentId> = idx
        .component_to_paths
        .get(&target)
        .map(|posting| {
            posting
                .iter()
                .filter_map(|&pi| {
                    let (path_lower, rep) = &idx.lower_paths[pi as usize];
                    (path_lower == &target || path_lower.ends_with(&format!("/{target}")))
                        .then_some(rep)
                })
                .collect()
        })
        .unwrap_or_default();
    if matched.is_empty() {
        // No file carries the name: it may name a module directory
        // (`import Database` -> Sources/Database/), which is a path reference.
        link_by_path_match(src_id, name, idx, edges, weight, reverse_factor);
        return;
    }
    if matched.len() > MAX_FILES_PER_PATH_REF {
        return;
    }
    for rep in matched {
        if rep != src_id {
            add_edge(edges, src_id, rep, weight, reverse_factor);
        }
    }
}

/// Links `src_id` to fragments of files the reference plausibly names.
///
/// A match must be component-aligned: the reference equals the path, a full
/// suffix of it, or a full prefix (a bazel package label names a directory).
/// The previous `contains` accepted a match *anywhere* in the path, so a short
/// generic reference — bazel deps and ansible roles are full of `config`,
/// `test`, `common` — matched thousands of paths and linked every fragment of
/// each, which is one of the two mechanisms behind envoy-class instances
/// hanging the graph build (50% of dcbench).
pub(crate) fn link_by_path_match(
    src_id: &FragmentId,
    ref_str: &str,
    idx: &FragmentIndex,
    edges: &mut EdgeDict,
    weight: f64,
    reverse_factor: f64,
) {
    let ref_norm = ref_str.trim_matches('/');
    if ref_norm.is_empty() {
        return;
    }
    // Case folding subsumes the exact comparison, so matching is done entirely
    // in lowercase. The last reference component narrows the scan: it must be
    // a whole component of any aligned path, so only its posting list is
    // visited instead of every indexed path — the full scan was where an
    // envoy-scale bazel/ansible pass burned its 240s (~1e5 refs x ~1e4 paths,
    // an allocation per probe).
    let ref_lower = ref_norm.to_lowercase();
    let Some(last) = ref_lower.split('/').next_back() else {
        return;
    };
    let Some(posting) = idx.component_to_paths.get(last) else {
        return;
    };
    let needle = format!("/{ref_lower}/");
    let matched: Vec<&FragmentId> = posting
        .iter()
        .filter_map(|&pi| {
            let (path_lower, rep) = &idx.lower_paths[pi as usize];
            component_aligned(path_lower, &ref_lower, &needle).then_some(rep)
        })
        .collect();
    // A reference resolving to more files than this names a *region*, not a
    // dependency: a bazel label for a directory of hundreds of files says
    // nothing about which of them relates to the change, and emitting an edge
    // to every fragment of every one is the remaining half of the envoy hang
    // (system time: the EdgeDict alone reached page-fault territory).
    if matched.len() > MAX_FILES_PER_PATH_REF {
        return;
    }
    // Not `add_edges_from_ids`: `matched` holds borrowed ids, not owned ones.
    for rep in matched {
        if rep != src_id {
            add_edge(edges, src_id, rep, weight, reverse_factor);
        }
    }
}

/// Same ambiguity bar as `CFamilySemanticWeights::max_files_per_name`, applied
/// to path references.
pub(crate) const MAX_FILES_PER_PATH_REF: usize = 8;

fn component_aligned(path: &str, reference: &str, interior_needle: &str) -> bool {
    if path == reference {
        return true;
    }
    if let Some(rest) = path.strip_suffix(reference) {
        if rest.ends_with('/') {
            return true;
        }
    }
    if let Some(rest) = path.strip_prefix(reference) {
        if rest.starts_with('/') {
            return true;
        }
    }
    // A directory reference matching an interior span of the path
    // (`roles/<name>/tasks/main.yml`) still counts, but only whole components:
    // `config` must not match `preconfigured/`.
    path.contains(interior_needle)
}

fn candidate_rel_path(candidate: &Path, repo_root: Option<&Path>) -> String {
    if let Some(root) = repo_root {
        if let Ok(rel) = candidate.strip_prefix(root) {
            return diffctx_base::paths::to_posix_display(rel.to_string_lossy()).to_lowercase();
        }
    }
    lower_file_name(candidate)
}

fn matches_any_ref(candidate_name: &str, candidate_rel: &str, refs: &FxHashSet<String>) -> bool {
    for r in refs {
        let ref_name = r.split('/').next_back().unwrap_or(r).to_lowercase();
        if candidate_name == ref_name {
            return true;
        }
        let ref_lower = r.to_lowercase();
        if ref_lower.len() >= SEMANTIC_DISCOVERY.min_ref_length_for_path_match {
            if let Some(idx) = candidate_rel.find(&ref_lower) {
                let end_idx = idx + ref_lower.len();
                let start_ok = idx == 0
                    || candidate_rel.as_bytes().get(idx - 1) == Some(&b'/')
                    || candidate_rel.as_bytes().get(idx - 1) == Some(&b'\\');
                let end_ok = end_idx == candidate_rel.len()
                    || matches!(
                        candidate_rel.as_bytes().get(end_idx),
                        Some(b'/') | Some(b'\\') | Some(b'.')
                    );
                if start_ok && end_ok {
                    return true;
                }
            }
        }
    }
    false
}

impl FragmentIndex {
    fn rel(&self, path: &str) -> String {
        self.root
            .as_deref()
            .and_then(|root| Path::new(path).strip_prefix(root).ok())
            .map_or_else(
                || diffctx_base::paths::to_posix_display(path.into()),
                |rel| diffctx_base::paths::to_posix_display(rel.to_string_lossy()),
            )
    }

    /// The representative of the file at the repo-relative `rel`, compared
    /// without case like every other path lookup here.
    fn representative_of(&self, rel: &str) -> Option<&FragmentId> {
        let lower = rel.to_lowercase();
        let last = lower.rsplit('/').next()?;
        self.component_to_paths.get(last)?.iter().find_map(|&pi| {
            let (path_lower, rep) = &self.lower_paths[pi as usize];
            (path_lower == &lower).then_some(rep)
        })
    }
}

impl FragmentIndex {
    /// The representatives of the files at the repo-relative `rel`: the file
    /// itself, or, when `rel` is a directory, every file under it. Empty when
    /// nothing is there.
    pub(crate) fn representatives_at(&self, rel: &str) -> Vec<&FragmentId> {
        if let Some(file) = self.representative_of(rel) {
            return vec![file];
        }
        let under = format!("{}/", rel.trim_end_matches('/').to_lowercase());
        self.lower_paths
            .iter()
            .filter(|(path, _)| path.starts_with(&under))
            .map(|(_, rep)| rep)
            .collect()
    }
}

/// Where an import that spells a path may land (Nix `import ../x.nix`, Nim
/// `import vendor/palette`): next to the importing file first, then from the
/// repository root, with each suffix tried (`""` when the spec carries its
/// own extension). A `..` was never folded, so such imports reached nothing
/// (#285).
fn module_path_candidates(importer_rel: &str, spec: &str, suffixes: &[&str]) -> Vec<String> {
    let dir = importer_rel.rsplit_once('/').map_or("", |(d, _)| d);
    let spec = spec.trim();
    let mut out = Vec::new();
    for base in [dir, ""] {
        let joined = if base.is_empty() || spec.starts_with('/') {
            spec.trim_start_matches('/').to_string()
        } else {
            format!("{base}/{spec}")
        };
        let Some(norm) = normalize_lexical(&joined) else {
            continue;
        };
        for suffix in suffixes {
            let candidate = format!("{norm}{suffix}");
            if !norm.is_empty() && !out.contains(&candidate) {
                out.push(candidate);
            }
        }
    }
    out
}

/// One edge from `src_id` to the file a path-spelled import resolves to;
/// `false` when no indexed file is there.
pub(crate) fn link_module_path(
    src_id: &FragmentId,
    spec: &str,
    suffixes: &[&str],
    idx: &FragmentIndex,
    edges: &mut EdgeDict,
    weight: f64,
    reverse_factor: f64,
) -> bool {
    let importer = idx.rel(&src_id.path);
    for candidate in module_path_candidates(&importer, spec, suffixes) {
        if let Some(rep) = idx.representative_of(&candidate) {
            if rep.path != src_id.path {
                add_edge(edges, src_id, rep, weight, reverse_factor);
            }
            return true;
        }
    }
    false
}

/// A module named by its file stem (OCaml `open Palette` is `palette.ml`):
/// one edge to each file carrying it, abstaining above the ambiguity bar.
pub(crate) fn link_by_stem(
    src_id: &FragmentId,
    stem: &str,
    exts: &[&str],
    idx: &FragmentIndex,
    edges: &mut EdgeDict,
    weight: f64,
    reverse_factor: f64,
) {
    let stem = stem.to_lowercase();
    let mut matched: Vec<&FragmentId> = Vec::new();
    for ext in exts {
        let name = format!("{stem}{ext}");
        if let Some(posting) = idx.component_to_paths.get(&name) {
            matched.extend(posting.iter().filter_map(|&pi| {
                let (path_lower, rep) = &idx.lower_paths[pi as usize];
                (path_lower.rsplit('/').next() == Some(name.as_str())).then_some(rep)
            }));
        }
    }
    if matched.len() > MAX_FILES_PER_PATH_REF {
        return;
    }
    for rep in matched {
        if rep.path != src_id.path {
            add_edge(edges, src_id, rep, weight, reverse_factor);
        }
    }
}

/// Discovery for path-spelled imports: the candidates the changed files'
/// imports resolve to, with the same rule `link_module_path` links by.
pub(crate) fn discover_by_module_paths<P, E, I>(
    changed: &[PathBuf],
    candidates: &[PathBuf],
    repo_root: Option<&Path>,
    file_cache: Option<&FxHashMap<PathBuf, String>>,
    recognises: P,
    extract_specs: E,
    suffixes: &[&str],
) -> Vec<PathBuf>
where
    P: Fn(&Path) -> bool,
    E: Fn(&str) -> I,
    I: IntoIterator<Item = String>,
{
    let by_rel: FxHashMap<String, &PathBuf> = candidates
        .iter()
        .map(|c| (candidate_rel_path(c, repo_root).to_lowercase(), c))
        .collect();
    let mut found: Vec<PathBuf> = Vec::new();
    for f in changed.iter().filter(|f| recognises(f)) {
        let Some(content) = read_file_cached(f, file_cache) else {
            continue;
        };
        let importer = candidate_rel_path(f, repo_root);
        for spec in extract_specs(&content) {
            let hit = module_path_candidates(&importer, &spec, suffixes)
                .into_iter()
                .find_map(|c| by_rel.get(&c.to_lowercase()).copied());
            if let Some(path) = hit {
                if !changed.contains(path) && !found.contains(path) {
                    found.push(path.clone());
                }
            }
        }
    }
    found
}

pub(crate) fn discover_files_by_refs(
    refs: &FxHashSet<String>,
    changed_files: &[PathBuf],
    all_candidates: &[PathBuf],
    repo_root: Option<&Path>,
) -> Vec<PathBuf> {
    if refs.is_empty() {
        return vec![];
    }
    let changed_set: FxHashSet<&PathBuf> = changed_files.iter().collect();
    let mut discovered = Vec::new();
    for candidate in all_candidates {
        if changed_set.contains(candidate) {
            continue;
        }
        let candidate_name = lower_file_name(candidate);
        let candidate_rel = candidate_rel_path(candidate, repo_root);
        if matches_any_ref(&candidate_name, &candidate_rel, refs) {
            discovered.push(candidate.clone());
        }
    }
    discovered
}

// The discovery shape 16 language builders share: take the changed files this
// builder recognises, union the references their contents name, and hand those
// to `discover_files_by_refs`. Written out per language, it was 13 lines each
// that differed only in the two function names.
pub(crate) fn discover_by_extracted_refs<P, E, I>(
    changed: &[PathBuf],
    candidates: &[PathBuf],
    repo_root: Option<&Path>,
    file_cache: Option<&FxHashMap<PathBuf, String>>,
    recognises: P,
    extract: E,
) -> Vec<PathBuf>
where
    P: Fn(&Path) -> bool,
    E: Fn(&str) -> I,
    I: IntoIterator<Item = String>,
{
    discover_by_extracted_path_refs(
        changed,
        candidates,
        repo_root,
        file_cache,
        recognises,
        |_, c| extract(c),
    )
}

/// The `discover_related_files` of a builder whose discovery is
/// `discover_by_extracted_refs` over one recogniser and one extractor, or the
/// named `discover_by_extracted_path_refs` for an extractor that reads the path too,
/// or `discover_by_module_paths` with the suffixes a module path is tried under.
macro_rules! discover_by_refs {
    ($recognises:expr, $extract:expr) => {
        $crate::edges::base::discover_by_refs!(discover_by_extracted_refs, $recognises, $extract);
    };
    ($how:ident, $recognises:expr, $extract:expr $(, $more:expr)*) => {
        fn discover_related_files(
            &self,
            changed: &[::std::path::PathBuf],
            candidates: &[::std::path::PathBuf],
            repo_root: Option<&::std::path::Path>,
            file_cache: Option<&::rustc_hash::FxHashMap<::std::path::PathBuf, String>>,
        ) -> Vec<::std::path::PathBuf> {
            $crate::edges::base::$how(
                changed,
                candidates,
                repo_root,
                file_cache,
                $recognises,
                $extract,
                $($more,)*
            )
        }
    };
}
pub(crate) use discover_by_refs;

/// The same shape when the extractor needs the file's path as well as its
/// text (a CI file's flavour, a Dockerfile against a compose file, a C#
/// file's own namespace).
pub(crate) fn discover_by_extracted_path_refs<P, E, I>(
    changed: &[PathBuf],
    candidates: &[PathBuf],
    repo_root: Option<&Path>,
    file_cache: Option<&FxHashMap<PathBuf, String>>,
    recognises: P,
    extract: E,
) -> Vec<PathBuf>
where
    P: Fn(&Path) -> bool,
    E: Fn(&Path, &str) -> I,
    I: IntoIterator<Item = String>,
{
    let mine: Vec<&PathBuf> = changed.iter().filter(|f| recognises(f)).collect();
    if mine.is_empty() {
        return vec![];
    }
    let mut refs = FxHashSet::default();
    for f in &mine {
        if let Some(content) = read_file_cached(f, file_cache) {
            refs.extend(extract(f, &content));
        }
    }
    discover_files_by_refs(&refs, changed, candidates, repo_root)
}

// The first capture group of every match, owned. Written out 97 times across
// `edges/`, and rustfmt spreads the chain over three lines each time.
pub(crate) fn captures1<'a>(re: &'a Regex, content: &'a str) -> impl Iterator<Item = String> + 'a {
    re.captures_iter(content).map(|c| c[1].to_string())
}

// Keyword tables are written as one whitespace-separated string, not an array
// literal: rustfmt packs a short array and gives up on a long one, so 840
// keywords across 28 tables occupied 880 lines. Every one of those tables is
// only ever probed with `contains`, never iterated, so nothing observes the
// literal layout.
pub(crate) fn kw(list: &str) -> FxHashSet<&str> {
    list.split_ascii_whitespace().collect()
}

pub(crate) fn file_stem_string(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub(crate) fn file_stem_lower(path: &Path) -> String {
    file_stem_string(path).to_lowercase()
}

pub(crate) fn lower_file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub(crate) fn has_ext(path: &Path, exts: &[&str]) -> bool {
    let ext = file_ext(path);
    exts.iter().any(|e| *e == ext)
}

#[cfg(test)]
mod tests {
    use super::*;
    use diffctx_base::types::FragmentKind;

    fn frag(path: &str) -> Fragment {
        Fragment {
            id: FragmentId::new(std::sync::Arc::from(path), 1, 10),
            kind: FragmentKind::Function,
            content: std::sync::Arc::from("fn x() {}"),
            identifiers: FxHashSet::default(),
            token_count: 10,
            symbol_name: None,
        }
    }

    fn linked_paths(reference: &str, paths: &[&str]) -> Vec<String> {
        let frags: Vec<Fragment> = paths.iter().map(|p| frag(p)).collect();
        let idx = FragmentIndex::new(&frags, None);
        let src = frag("src/origin.yml");
        let mut edges: EdgeDict = FxHashMap::default();
        link_by_path_match(&src.id, reference, &idx, &mut edges, 0.5, 0.5);
        // add_edge also writes the reverse edge, whose dst is the source
        // itself — the question here is only which files got linked.
        let mut out: Vec<String> = edges
            .keys()
            .map(|(_, dst)| dst.path.to_string())
            .filter(|p| p != "src/origin.yml")
            .collect();
        out.sort();
        out.dedup();
        out
    }

    #[test]
    fn a_reference_matches_only_whole_path_components() {
        let paths = [
            "roles/config/tasks/main.yml",
            "src/preconfigured/app.rs",
            "src/config.rs",
            "deep/nested/config",
        ];
        let hit = linked_paths("config", &paths);
        assert!(
            hit.contains(&"roles/config/tasks/main.yml".to_string()),
            "interior whole component must match"
        );
        assert!(
            hit.contains(&"deep/nested/config".to_string()),
            "suffix component must match"
        );
        assert!(
            !hit.contains(&"src/preconfigured/app.rs".to_string()),
            "substring inside a component must NOT match — that fan-out is the envoy hang"
        );
        assert!(
            !hit.contains(&"src/config.rs".to_string()),
            "`config` does not name `config.rs`; a file reference carries its extension"
        );
    }

    #[test]
    fn a_multi_component_reference_still_matches_its_file() {
        let paths = ["source/common/buffer/buffer_impl.h", "other/buffer_impl.h"];
        let hit = linked_paths("common/buffer/buffer_impl.h", &paths);
        assert_eq!(hit, vec!["source/common/buffer/buffer_impl.h".to_string()]);
    }

    #[test]
    fn a_package_prefix_reference_matches_files_under_it() {
        let paths = ["pkg/api/server.go", "pkg/api2/other.go"];
        let hit = linked_paths("pkg/api", &paths);
        assert_eq!(hit, vec!["pkg/api/server.go".to_string()]);
    }

    fn linked_paths_rooted(reference: &str, root: &str, paths: &[&str]) -> Vec<String> {
        let frags: Vec<Fragment> = paths.iter().map(|p| frag(p)).collect();
        let idx = FragmentIndex::new(&frags, Some(Path::new(root)));
        let src = frag("/ci/work/repo/src/origin.yml");
        let mut edges: EdgeDict = FxHashMap::default();
        link_by_path_match(&src.id, reference, &idx, &mut edges, 0.5, 0.5);
        let mut out: Vec<String> = edges
            .keys()
            .map(|(_, dst)| dst.path.to_string())
            .filter(|p| p != src.id.path.as_ref())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    #[test]
    fn the_ambiguity_cap_counts_distinct_files_not_index_keys() {
        // 5 distinct files under a rooted index: the pre-#207 code indexed
        // each under its absolute AND relative key, so matched.len() was 10
        // and the cap (8) dropped a reference naming only 5 files.
        let paths: Vec<String> = (0..5)
            .map(|i| format!("/ci/work/repo/lib/util/mod_{i}.py"))
            .collect();
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        let hit = linked_paths_rooted("lib/util", "/ci/work/repo", &refs);
        assert_eq!(hit.len(), 5, "cap must count files, not duplicate keys");
    }

    #[test]
    fn host_directory_components_are_not_matchable() {
        let paths = ["/ci/work/repo/src/app.rs", "/ci/work/repo/src/db.rs"];
        let hit = linked_paths_rooted("work", "/ci/work/repo", &paths);
        assert!(
            hit.is_empty(),
            "components outside the repo root must not resolve a reference"
        );
    }
}
