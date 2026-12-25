//! The answers a range gets without the engine: one with no code in it, and
//! one too wide for the hook's time.

use diffctx_snapshot::snapshot as snap;

use super::{Reply, Silence};

/// A wider range spends the hook's time before its first definition is read.
pub(super) const MAX_REVIEWED_FILES: usize = 1000;

pub(super) fn reply(
    range: &str,
    no_code: bool,
    paths: Option<&snap::NamedChanges>,
) -> Option<Result<Reply, Silence>> {
    if no_code {
        return Some(no_code_reply(range, paths.map_or(0, |p| p.withheld)));
    }
    let changed = paths.map_or(0, |p| p.named.len() + p.withheld);
    (changed > MAX_REVIEWED_FILES).then_some(Err("too-wide"))
}

/// What the engine says of a range with no code in it, said without running
/// it: nothing reached, or the files it was not allowed to read (as
/// `impact::deliver::unread_line` words them).
fn no_code_reply(range: &str, withheld: usize) -> Result<Reply, Silence> {
    if withheld == 0 {
        return Err("empty");
    }
    let line = format!(
        "diffctx: {range} reaches nothing outside the diff in the files it read; not analysed: {} (what they name is unknown).",
        diffctx_answer::answer::v2::Gap::Withheld { files: withheld }
    );
    Ok(Reply {
        context: line.clone(),
        headline: line,
        check: None,
        stop: None,
    })
}
