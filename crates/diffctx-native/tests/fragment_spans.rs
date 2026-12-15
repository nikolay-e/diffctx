//! Where the fragmenter cuts a file, read through the pipeline's own entry
//! (`fragment_file`): a heading owns its preamble, not its children, and a
//! long run no definition covers is cut into bounded chunks (#91, #105, #107).

use diffctx_config::config::parsers::PARSERS;

mod support;
use support::memory::{FragmentRow, fragment_rows};

fn flat_python(lines: u32, blank_at: Option<u32>) -> String {
    (1..=lines)
        .map(|n| {
            if Some(n) == blank_at {
                String::new()
            } else {
                format!("print({n})")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn chunks(rows: Vec<FragmentRow>) -> Vec<(u32, u32)> {
    rows.into_iter()
        .filter(|r| r.kind == "chunk")
        .map(|r| (r.start_line, r.end_line))
        .collect()
}

/// A lone H1 title followed only by `##` children must not produce one
/// fragment spanning the whole document: the H1's own fragment is its direct
/// preamble, up to the first child.
#[test]
fn h1_fragment_stops_at_first_child_heading_not_eof() {
    let content =
        "# Title\n\nPreamble line.\n\n## Section One\nBody one.\n\n## Section Two\nBody two.\n";
    let rows = fragment_rows("doc.md", content);
    let title = rows
        .iter()
        .find(|r| r.start_line == 1)
        .expect("Title fragment present");
    assert_eq!(
        title.end_line, 4,
        "H1 fragment should stop before '## Section One', not run to EOF"
    );
}

#[test]
fn sibling_headings_still_each_get_their_own_fragment() {
    let content =
        "## Section One\nBody one.\n\n## Section Two\nBody two.\n### Nested\nNested body.\n";
    let rows = fragment_rows("doc.md", content);
    assert_eq!(rows.len(), 3);
    let nested = rows
        .iter()
        .find(|r| r.start_line == 6)
        .expect("Nested fragment present");
    assert_eq!(nested.end_line, 8);
}

/// A gap no longer than the threshold is one chunk: splitting it would only
/// fragment a block that already reads as a unit.
#[test]
fn a_short_gap_is_left_whole() {
    let n = PARSERS.sub_fragment_threshold_lines;
    assert_eq!(
        chunks(fragment_rows("flat.py", &flat_python(n, None))),
        vec![(1, n)]
    );
}

/// A file the grammar extracts nothing from had no sub-file granularity: one
/// uncovered run became one fragment however long, so a one-line diff rendered
/// all of it. Every line stays in exactly one bounded chunk.
#[test]
fn a_long_gap_is_split_into_bounded_chunks_covering_every_line() {
    let got = chunks(fragment_rows("flat.py", &flat_python(300, None)));
    assert!(got.len() > 1, "a 300-line gap was left as one fragment");
    for &(start, end) in &got {
        assert!(
            end - start + 1 <= PARSERS.sub_fragment_threshold_lines * 2,
            "chunk {start}-{end} is far past the target size"
        );
    }
    assert_eq!(got.first().unwrap().0, 1);
    assert_eq!(got.last().unwrap().1, 300);
    for pair in got.windows(2) {
        assert_eq!(pair[1].0, pair[0].1 + 1, "gap or overlap at {pair:?}");
    }
}

/// A blank line is the cheapest block boundary: a cut within reach of the
/// target lands on it, so the first chunk ends just above it and the next one
/// starts just below it.
#[test]
fn a_cut_prefers_a_blank_line_near_the_target() {
    let blank_at = PARSERS.sub_fragment_target_lines - 2;
    let got = chunks(fragment_rows("flat.py", &flat_python(200, Some(blank_at))));
    assert_eq!(
        got[0].1,
        blank_at - 1,
        "the first cut ignored a blank line within reach: {got:?}"
    );
    assert_eq!(got[1].0, blank_at + 1, "{got:?}");
}
