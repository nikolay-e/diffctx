use std::sync::Arc;

use diffctx_base::types::{Fragment, FragmentKind};
use diffctx_config::config::parsers::PARSERS;

use super::{FragmentationStrategy, fragment_of};

pub(super) struct GenericStrategy;

impl FragmentationStrategy for GenericStrategy {
    fn can_handle(&self, _path: &str, _content: &str) -> bool {
        true
    }

    fn fragment(&self, path: Arc<str>, content: &str) -> Vec<Fragment> {
        let lines: Vec<&str> = content.split('\n').collect();
        let (total, step) = (lines.len() as u32, PARSERS.generic_max_lines);
        (1..=total)
            .step_by(step)
            .map(|start| (start, (start + step as u32 - 1).min(total)))
            .filter_map(|span| fragment_of(&path, &lines, span, FragmentKind::Chunk))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_yields_no_fragments() {
        assert!(
            GenericStrategy
                .fragment(Arc::from("empty.bin"), "")
                .is_empty()
        );
    }

    #[test]
    fn blank_lines_only_yields_no_fragments() {
        assert!(
            GenericStrategy
                .fragment(Arc::from("blank.bin"), "\n\n\n")
                .is_empty()
        );
    }

    #[test]
    fn whitespace_only_yields_no_fragments() {
        assert!(
            GenericStrategy
                .fragment(Arc::from("whitespace.bin"), "   ")
                .is_empty()
        );
    }

    #[test]
    fn thousand_line_file_splits_into_contiguous_non_overlapping_chunks() {
        let content: String = (1..=1000)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let fragments = GenericStrategy.fragment(Arc::from("big.txt"), &content);

        let expected_count = 1000usize.div_ceil(PARSERS.generic_max_lines);
        assert_eq!(fragments.len(), expected_count);

        let mut next_expected_start = 1u32;
        for fragment in &fragments {
            assert_eq!(fragment.id.start_line, next_expected_start);
            assert!(fragment.id.start_line <= fragment.id.end_line);
            next_expected_start = fragment.id.end_line + 1;
        }
        assert_eq!(fragments.last().unwrap().id.end_line, 1000);
    }
}
