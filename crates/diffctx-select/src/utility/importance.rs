//! File-importance prior I(f) for impact-need scoring.
//!
//! See `diffctx_config::config::importance` for the rationale behind the chosen
//! constants. This module computes I(f) ∈ (0, 1] from the fragment path
//! using the path/stem patterns defined in config.

use std::path::Path;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use diffctx_base::types::Fragment;
use diffctx_config::config::importance::{
    DEFAULT_IMPORTANCE, GENERATED_CAP, GENERATED_DIRS, PERIPHERAL_CAP, PERIPHERAL_DIRS,
    PERIPHERAL_STEMS, PERIPHERAL_SUFFIXES,
};

fn path_components_lower(path: &Path) -> FxHashSet<String> {
    path.components()
        .filter_map(|c| c.as_os_str().to_str())
        .map(|s| s.to_lowercase())
        .collect()
}

fn is_peripheral(path: &Path) -> bool {
    let parts = path_components_lower(path);
    if PERIPHERAL_DIRS.iter().any(|d| parts.contains(*d)) {
        return true;
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    if PERIPHERAL_STEMS.iter().any(|p| stem.starts_with(p)) {
        return true;
    }
    if PERIPHERAL_SUFFIXES.iter().any(|s| stem.ends_with(s)) {
        return true;
    }
    false
}

fn is_generated(path: &Path) -> bool {
    let parts = path_components_lower(path);
    GENERATED_DIRS.iter().any(|d| parts.contains(*d))
}

/// Compute I(f) for every fragment path in the universe.
///
/// Returns a map from path string to importance ∈ {`GENERATED_CAP`,
/// `PERIPHERAL_CAP`, `DEFAULT_IMPORTANCE`}. Generated takes precedence over
/// peripheral when both apply (a more conservative downweight).
pub fn compute_file_importance(root: &Path, fragments: &[Fragment]) -> FxHashMap<Arc<str>, f64> {
    let mut seen: FxHashSet<Arc<str>> = FxHashSet::default();
    let mut out: FxHashMap<Arc<str>, f64> = FxHashMap::default();
    for f in fragments {
        let path_str = f.path();
        let key: Arc<str> = Arc::from(path_str);
        if !seen.insert(key.clone()) {
            continue;
        }
        let path = Path::new(path_str);
        let path = path.strip_prefix(root).unwrap_or(path);
        let imp = if is_generated(path) {
            GENERATED_CAP
        } else if is_peripheral(path) {
            PERIPHERAL_CAP
        } else {
            DEFAULT_IMPORTANCE
        };
        out.insert(key, imp);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use diffctx_base::types::{FragmentId, FragmentKind};

    fn classify(path: &str) -> f64 {
        let fragment = Fragment {
            id: FragmentId::new(Arc::from(path), 1, 2),
            kind: FragmentKind::Function,
            content: Arc::from(""),
            identifiers: FxHashSet::default(),
            token_count: 1,
            symbol_name: None,
        };
        compute_file_importance(Path::new(""), &[fragment])[path]
    }

    #[test]
    fn a_path_is_weighted_by_its_directories_and_stem_and_generated_wins() {
        let cases = [
            ("src/handler.ts", DEFAULT_IMPORTANCE),
            ("lib/auth/login.rs", DEFAULT_IMPORTANCE),
            ("examples/parsing.ts", PERIPHERAL_CAP),
            ("demo/usage.py", PERIPHERAL_CAP),
            ("vendor/lib/foo.go", PERIPHERAL_CAP),
            ("fixtures/sample.json", PERIPHERAL_CAP),
            ("docs/guide.md", PERIPHERAL_CAP),
            ("tests/example_usage.py", PERIPHERAL_CAP),
            ("src/module_demo.rs", PERIPHERAL_CAP),
            ("scripts/sample_run.sh", PERIPHERAL_CAP),
            ("generated/protobuf.rs", GENERATED_CAP),
            ("src/__generated__/api.ts", GENERATED_CAP),
            ("examples/__generated__/foo.py", GENERATED_CAP),
            ("Examples/foo.py", PERIPHERAL_CAP),
            ("VENDOR/lib.go", PERIPHERAL_CAP),
            ("Generated/api.ts", GENERATED_CAP),
        ];
        for (path, want) in cases {
            assert_eq!(classify(path), want, "{path}");
        }
    }
}
