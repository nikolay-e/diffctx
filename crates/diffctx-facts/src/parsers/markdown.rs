use std::sync::Arc;

use regex::Regex;
use std::sync::LazyLock;

use diffctx_base::types::{Fragment, FragmentKind};

use super::{FragmentationStrategy, fragment_of};

const MARKDOWN_EXTENSIONS: &[&str] = &[".md", ".markdown", ".mdx"];

static HEADING_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#{1,6}(?:\s.+)?$").unwrap());

pub(super) struct MarkdownStrategy;

impl FragmentationStrategy for MarkdownStrategy {
    fn can_handle(&self, path: &str, _content: &str) -> bool {
        let ext = super::file_extension_lower(path);
        MARKDOWN_EXTENSIONS.iter().any(|&e| e == ext)
    }

    /// A heading's fragment ends at the very next heading, whatever its level: one
    /// that held its subsections made a change in the title's preamble the whole
    /// document (#91).
    fn fragment(&self, path: Arc<str>, content: &str) -> Vec<Fragment> {
        let lines: Vec<&str> = content.split('\n').collect();
        let numbered = (1..).zip(&lines);
        let headings: Vec<u32> = numbered
            .filter(|(_, line)| HEADING_RE.is_match(line))
            .map(|(number, _)| number)
            .collect();
        let next = headings.iter().skip(1).map(|next| next - 1);
        let ends = next.chain([lines.len() as u32]);
        (headings.iter().copied().zip(ends))
            .filter_map(|span| fragment_of(&path, &lines, span, FragmentKind::Section))
            .collect()
    }
}
