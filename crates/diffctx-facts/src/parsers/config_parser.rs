use std::sync::Arc;

use diffctx_base::types::{Fragment, FragmentKind};

use super::{FragmentationStrategy, fragment_of, trim_blank_lines};

/// TOML alone: YAML and JSON have grammars every build carries. A section is a fragment.
pub(super) struct ConfigStrategy;

impl FragmentationStrategy for ConfigStrategy {
    fn can_handle(&self, path: &str, _content: &str) -> bool {
        super::file_extension_lower(path) == ".toml"
    }

    fn fragment(&self, path: Arc<str>, content: &str) -> Vec<Fragment> {
        let lines: Vec<&str> = content.split('\n').collect();
        let total = lines.len() as u32;
        let numbered = (1..).zip(&lines);
        let headers: Vec<u32> = numbered
            .filter(|(_, line)| line.starts_with('['))
            .map(|(number, _)| number)
            .collect();
        let spans = if headers.len() < 2 {
            vec![(1, total)]
        } else {
            let ends = headers[1..].iter().map(|next| next - 1).chain([total]);
            let sections = headers.iter().copied().zip(ends);
            sections
                .map(|(start, end)| trim_blank_lines(&lines, start, end))
                .collect()
        };
        spans
            .into_iter()
            .filter_map(|span| fragment_of(&path, &lines, span, FragmentKind::Chunk))
            .collect()
    }
}
