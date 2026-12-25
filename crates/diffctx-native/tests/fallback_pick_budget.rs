//! The fallback that opens a changed file the selection left out takes the
//! smallest candidate that fits the budget left, to the last token, and none
//! that exceeds it: the budget is a hard contract, and a file that fits
//! exactly is not turned away (the `<` for `<=` slip leaves it unrepresented
//! while the budget goes unspent).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use diffctx_base::types::{Fragment, FragmentId, FragmentKind};
use diffctx_select::postpass::ensure_changed_files_represented;
use diffctx_snapshot::source::Source;

const CHANGED: &str = "changed.rs";

fn function(start: u32, end: u32, tokens: u32) -> Fragment {
    Fragment {
        id: FragmentId::new(Arc::from(CHANGED), start, end),
        kind: FragmentKind::Function,
        content: Arc::from(format!("fragment {CHANGED}:{start}-{end}")),
        identifiers: FxHashSet::default(),
        token_count: tokens,
        symbol_name: None,
    }
}

/// What the fallback adds for a changed file nothing else selected, with
/// `budget` tokens left.
fn picked_under(candidates: &[Fragment], budget: u32) -> Vec<Fragment> {
    let mut selected = Vec::new();
    ensure_changed_files_represented(
        &mut selected,
        candidates,
        &[PathBuf::from(CHANGED)],
        budget,
        Path::new("."),
        &Source::empty(),
        &FxHashSet::default(),
        &FxHashMap::default(),
        &FxHashSet::default(),
    );
    selected
}

#[test]
fn the_fallback_takes_the_smallest_candidate_that_fits_to_the_last_token() {
    let large = function(1, 40, 500);
    let small = function(50, 90, 400);
    let candidates = [large, small.clone()];

    for budget in 0..=600 {
        let picked = picked_under(&candidates, budget);
        if budget < small.token_count {
            assert!(
                picked.is_empty(),
                "budget {budget}: picked {:?} though no candidate fits",
                picked.iter().map(|f| f.token_count).collect::<Vec<_>>()
            );
        } else {
            assert_eq!(
                picked.iter().map(|f| f.id.clone()).collect::<Vec<_>>(),
                vec![small.id.clone()],
                "budget {budget}: the {}-token candidate fits and is the smallest",
                small.token_count
            );
        }
    }
}
