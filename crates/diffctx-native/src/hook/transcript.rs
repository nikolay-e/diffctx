//! Which files a session's transcripts show it wrote.

use std::path::Path;

use super::{Bracketed, EDIT_TOOLS, Writes};

/// Bytes read from the end of each transcript to tell this session's edits
/// apart: the recent window holds the recent edits, which attribution is
/// about, however long the session ran (gh#967).
const TRANSCRIPT_BUDGET: u64 = 256 * 1024 * 1024;

/// Every line of the last `TRANSCRIPT_BUDGET` bytes of a transcript.
#[expect(
    clippy::disallowed_methods,
    reason = "the session's transcript, no file of a repository"
)]
fn each_line(source: &Path, mut each: impl FnMut(&str)) -> std::io::Result<()> {
    use std::io::{BufRead as _, Seek as _};
    let file = std::fs::File::open(source)?;
    let size = file.metadata()?.len();
    let mut reader = std::io::BufReader::new(file);
    if let Some(start) = size.checked_sub(TRANSCRIPT_BUDGET).filter(|s| *s > 0) {
        reader.seek(std::io::SeekFrom::Start(start))?;
        reader.skip_until(b'\n')?;
    }
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        if let Ok(text) = std::str::from_utf8(&line) {
            each(text);
        }
        line.clear();
    }
    Ok(())
}

/// The session a transcript says it was continued in. One that cannot be read
/// names none: its commits are then another session's, said and not hidden.
pub(super) fn successor(transcript: &Path) -> Option<String> {
    let mut next = None;
    let read = each_line(transcript, |text| {
        if !text.contains("\"continued-in\"") {
            return;
        }
        if let Ok(entry) = serde_json::from_str::<serde_json::Value>(text) {
            if entry["type"] == "continued-in" {
                next = entry["continuedInSessionId"].as_str().map(str::to_string);
            }
        }
    });
    next.filter(|_| read.is_ok())
}

/// What this session and its subagents (`<transcript>/subagents/`) wrote,
/// streamed line by line, the last `TRANSCRIPT_BUDGET` bytes of each. `None`
/// when a transcript cannot be opened.
#[expect(
    clippy::disallowed_methods,
    reason = "None is a transcript that cannot be opened or read: the answer says it cannot tell this session's edits (`Inspect { own: None }`)"
)]
pub(super) fn session_writes(transcript: &Path, ledger: Bracketed) -> Option<Writes> {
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
    for source in &sources {
        each_line(source, |text| {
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
        })
        .ok()?;
    }
    // A call with no result yet is the one being answered, or one still
    // running: bracketed or not, like the rest.
    writes.unbracketed += running
        .iter()
        .filter(|id| !writes.ledger.calls.contains(id.as_str()))
        .count();
    Some(writes)
}
