//! The state a resolver solved, kept by what it was solved from. The key is a pure
//! function of content and build: the blobs of the files the family reads (a
//! working-tree file by the hash of its bytes), the admission policy, the build of
//! the facts layer and of this one, and the stored layout. A changed file changes
//! the key, so nothing is invalidated and an old entry ages out. An entry is a
//! cache: one that is corrupt, unreadable or unwritable costs a re-solve, is counted
//! in [`ResolverCacheStats`], and never fails the answer.
//!
//! A [`Solved`] cut short by the deadline is never kept, and neither is one that read
//! a file the key does not name: the key would not tell the next run that file changed.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use diffctx_facts::facts::{FactsCache, Store, StoreRead, blob_oid, default_dir};
use diffctx_snapshot::snapshot::{
    AnalysisContext, Decision, Entry, Loss, RepoPath, Result, SideTag,
};

use super::Solved;
use super::solved::reader_of;

/// The stored layout, named in the key.
const SCHEMA: u32 = 1;
const BUILD: u64 = include!(concat!(env!("OUT_DIR"), "/resolve_fingerprint.in"));
const CAP_BYTES: u64 = 512 * 1024 * 1024;
const ENTRY_SUFFIX: &str = ".json";

/// What an entry was solved from, as the first line of the entry: compared whole on
/// every read, so a file name that collides serves nothing.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
struct Header {
    family: String,
    side: SideTag,
    /// The digest of the sorted `(path, blob)` of every member.
    members: String,
    admission: u64,
    facts: u64,
    resolve: u64,
    schema: u32,
}

/// What one family's state on one side is a function of.
pub struct StateKey {
    header: Header,
    members: HashSet<RepoPath>,
}

impl StateKey {
    /// The key of `family` on `side`: the admitted entries `relevant` accepts, which
    /// must be every file the family reads, the manifests its workspace is read from
    /// included. A file it reads that this leaves out keeps the state from being kept.
    pub fn of(
        ctx: &AnalysisContext,
        side: SideTag,
        cache: &FactsCache,
        family: &str,
        relevant: impl Fn(&Entry) -> bool,
    ) -> Result<Self> {
        let reader = reader_of(ctx, side);
        let listing = cache.listing(reader)?;
        let (mut lines, mut members) = (Vec::new(), HashSet::new());
        for entry in &listing.entries {
            if entry.admitted != Decision::Admit || !relevant(entry) {
                continue;
            }
            if let Some(oid) = cache.oid_of(reader, &entry.path)? {
                lines.push(format!("{}\0{oid}\n", entry.path.as_str()));
                members.insert(entry.path.clone());
            }
        }
        lines.sort();
        let digest = blob_oid(lines.concat().as_bytes())?;
        Ok(Self {
            header: Header {
                family: family.to_owned(),
                side,
                members: format!("{}-{digest}", lines.len()),
                admission: reader.admission().hash(),
                facts: cache.fingerprint(),
                resolve: BUILD,
                schema: SCHEMA,
            },
            members,
        })
    }

    fn file_name(&self) -> String {
        let h = &self.header;
        format!(
            "{}-{}-{}-{:016x}-{:016x}-{:016x}-{}{ENTRY_SUFFIX}",
            h.family, h.side, h.members, h.admission, h.facts, h.resolve, h.schema
        )
    }
}

/// What the cache did since it was built.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ResolverCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub writes: u64,
    pub write_failures: u64,
    /// Entries found corrupt, unreadable, of another key, or reading a file the key
    /// does not name.
    pub discarded: u64,
    pub evicted: u64,
}

#[derive(Default)]
struct Counters {
    hits: AtomicU64,
    misses: AtomicU64,
    writes: AtomicU64,
    write_failures: AtomicU64,
    discarded: AtomicU64,
    evicted: AtomicU64,
}

fn bump(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

/// Solved resolver state by [`StateKey`], on disk beside the facts cache and shared
/// by every session and worktree that solves the same content.
pub struct ResolverCache {
    store: Option<Store>,
    counters: Counters,
}

impl ResolverCache {
    /// A cache that persists under `dir`, created on the first write.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            store: Some(Store::new(dir, CAP_BYTES, ENTRY_SUFFIX)),
            counters: Counters::default(),
        }
    }

    /// `resolved-v1` beside the facts cache's directory ([`default_dir`]); nothing
    /// is kept when the environment names none.
    pub fn user() -> Self {
        default_dir(|name| std::env::var_os(name)).map_or_else(Self::disabled, |dir| {
            Self::new(dir.with_file_name("resolved-v1"))
        })
    }

    /// Keeps nothing: every family is solved every time.
    pub fn disabled() -> Self {
        Self {
            store: None,
            counters: Counters::default(),
        }
    }

    pub fn stats(&self) -> ResolverCacheStats {
        let c = &self.counters;
        let read = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        ResolverCacheStats {
            hits: read(&c.hits),
            misses: read(&c.misses),
            writes: read(&c.writes),
            write_failures: read(&c.write_failures),
            discarded: read(&c.discarded),
            evicted: read(&c.evicted),
        }
    }

    /// The state solved from `key`'s content, when a run kept it.
    pub fn get(&self, key: &StateKey) -> Option<Solved> {
        let solved = self.store.as_ref().and_then(|store| self.read(store, key));
        bump(if solved.is_some() {
            &self.counters.hits
        } else {
            &self.counters.misses
        });
        solved
    }

    fn read(&self, store: &Store, key: &StateKey) -> Option<Solved> {
        let body = match store.read(&key.file_name()) {
            StoreRead::Absent => return None,
            StoreRead::Discarded => {
                bump(&self.counters.discarded);
                return None;
            }
            StoreRead::Body(body) => body,
        };
        let solved = body
            .iter()
            .position(|byte| *byte == b'\n')
            .and_then(|line| {
                let header = serde_json::from_slice::<Header>(&body[..line]);
                let solved = Solved::from_bytes(&body[line + 1..]);
                match (header, solved) {
                    (Ok(header), Ok(solved)) if header == key.header => Some(solved),
                    _ => None,
                }
            });
        let solved = solved.filter(|s| s.read_paths().iter().all(|p| key.members.contains(p)));
        if solved.is_none() {
            bump(&self.counters.discarded);
        }
        solved
    }

    /// Keeps `solved` under `key`, unless it was cut short by the deadline or read a
    /// file the key does not name: such state is the run's, not the content's.
    pub fn put(&self, key: &StateKey, solved: &Solved) {
        let Some(store) = &self.store else {
            return;
        };
        let cut = solved
            .losses()
            .iter()
            .any(|loss| matches!(loss, Loss::Deadline { .. }));
        if cut || !solved.read_paths().iter().all(|p| key.members.contains(p)) {
            return;
        }
        let (header, body) = (serde_json::to_vec(&key.header), solved.to_bytes());
        let (Ok(mut bytes), Ok(body)) = (header, body) else {
            bump(&self.counters.write_failures);
            return;
        };
        bytes.push(b'\n');
        bytes.extend_from_slice(&body);
        if store.write(&key.file_name(), &bytes, &self.counters.evicted) {
            bump(&self.counters.writes);
        } else {
            bump(&self.counters.write_failures);
        }
    }
}
