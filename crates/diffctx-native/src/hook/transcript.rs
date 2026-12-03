//! Which files a session's transcripts show it wrote.

use std::path::Path;

use super::{Bracketed, EDIT_TOOLS, Writes};

/// Bytes read from the end of each transcript to tell this session's edits
/// apart: the recent window holds the recent edits, which attribution is
/// about, however long the session ran (gh#967).
const TRANSCRIPT_BUDGET: u64 = 256 * 1024 * 1024;

/// What this session and its subagents (`<transcript>/subagents/`) wrote,
/// streamed line by line, the last `TRANSCRIPT_BUDGET` bytes of each. `None`
/// when a transcript cannot be opened.
#[allow(
    clippy::disallowed_methods,
    reason = "None is a transcript that cannot be opened or read: the answer says it cannot tell this session's edits (`Inspect { own: None }`)"
)]
pub(super) fn session_writes(transcript: &Path, ledger: Bracketed) -> Option<Writes> {
    use std::io::{BufRead as _, Seek as _};
    let mut sources = vec![transcript.to_path_buf()];
    match std::fs::read_dir(transcript.with_extension("").join("subagents")) {
        Ok(dir) => {
            for entry in dir {
                let path = entry.ok()?.path();
                if path.extension().is_some_and(|x| x == "jsonl") {
                    sources.push(path);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let mut writes = Writes {
        ledger,
        ..Writes::default()
    };
    // Bash calls by id, until their result says when they returned.
    let mut running: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    let mut line = Vec::new();
    for source in &sources {
        let file = std::fs::File::open(source).ok()?;
        let size = file.metadata().ok()?.len();
        let mut reader = std::io::BufReader::new(file);
        if let Some(start) = size.checked_sub(TRANSCRIPT_BUDGET).filter(|s| *s > 0) {
            reader.seek(std::io::SeekFrom::Start(start)).ok()?;
            reader.skip_until(b'\n').ok()?;
        }
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line).ok()? == 0 {
                break;
            }
            let Ok(text) = std::str::from_utf8(&line) else {
                continue;
            };
            let call = text.contains("\"tool_use\"")
                && std::iter::once(&"Bash")
                    .chain(&EDIT_TOOLS)
                    .any(|tool| text.contains(&format!("\"{tool}\"")));
            let result = text.contains("\"tool_result\"")
                && running.iter().any(|id| text.contains(id.as_str()));
            if call || result {
                if let Ok(entry) = serde_json::from_str(text) {
                    writes.note(&entry, &mut running);
                }
            }
        }
    }
    // A call with no result yet is the one being answered, or one still
    // running: bracketed or not, like the rest.
    writes.unbracketed += running
        .iter()
        .filter(|id| !writes.ledger.calls.contains(id.as_str()))
        .count();
    Some(writes)
}
