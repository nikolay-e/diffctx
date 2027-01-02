//! The background lines of a session: what each recorded waits here until an event finds
//! that it landed.

use std::time::{Duration, Instant};

use super::{
    Event, Output, Prepared, Record, Trace, answer, landed_in, log_outcome, mark_seen_with,
    now_secs, one_budget, seen_headline, session_key, unmark,
};

/// How long a background line's record waits to land: a pre-commit that
/// runs the whole suite takes minutes, and a record older than this would
/// claim whatever lands next in that repository.
pub(super) const PENDING_TTL: Duration = Duration::from_secs(2 * 60 * 60);

fn pending_key(session: Option<&str>) -> String {
    session_key("pending", session)
}

#[expect(
    clippy::disallowed_methods,
    reason = "a pending record this hook wrote and cannot parse is dropped: one background line goes unreviewed, no answer is wrong"
)]
pub(super) fn pending(session: Option<&str>) -> Vec<Record> {
    seen_headline(&pending_key(session), PENDING_TTL)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub(super) fn store_pending(session: Option<&str>, records: &[Record]) {
    match serde_json::to_string(records) {
        Ok(json) if !records.is_empty() => mark_seen_with(&pending_key(session), &json),
        _ => unmark(&pending_key(session)),
    }
}

/// A repository this session's own line just reviewed: an earlier
/// background record there would claim that commit as its own.
pub(super) fn forget_pending(session: Option<&str>, reviewed: &[Prepared]) {
    let mut records = pending(session);
    let before = records.len();
    records.retain(|r| {
        !r.repos
            .iter()
            .any(|b| reviewed.iter().any(|p| p.root == b.root))
    });
    if records.len() != before {
        store_pending(session, &records);
    }
}

/// What a background line of this session recorded since an earlier event
/// left its record waiting, answered at whatever event comes next, once.
pub(super) fn pending_review(event: Event, run: &Trace, started: Instant) -> Option<String> {
    let session = run.session.as_deref();
    let records = pending(session);
    if records.is_empty() {
        return None;
    }
    let mut trace = Trace {
        session: run.session.clone(),
        transcript: run.transcript.clone(),
        ..Trace::default()
    };
    let mut waiting = Vec::new();
    let mut answers = Vec::new();
    let mut reviewed = false;
    for record in records {
        match landed_in(&record, true, &Output::late(&record), &mut trace) {
            Ok(found) if !found.is_empty() => {
                reviewed = true;
                for p in found {
                    let root = p.root.clone();
                    if let Ok(a) = answer(event, p, false, started, &mut trace) {
                        answers.push((trace.noted.take(), root, a));
                    }
                }
            }
            _ if now_secs().saturating_sub(record.at) < PENDING_TTL.as_secs() => {
                waiting.push(record);
            }
            _ => {}
        }
    }
    store_pending(session, &waiting);
    if reviewed {
        trace.review = true;
        log_outcome(event, &trace, "late", started.elapsed());
    }
    one_budget(answers, &mut trace)
}
