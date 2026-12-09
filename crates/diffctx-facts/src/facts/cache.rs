//! Facts of a blob, kept by what produced them. The disk layer holds one file per
//! key: a checksum line and the facts as JSON. JSON because an entry that does
//! not parse is a miss, never a misread, and because a cache can be read with
//! `cat`. A cache is an optimisation: an entry that is corrupt, unreadable or
//! unwritable costs a re-extraction and is counted in [`CacheStats`], and never
//! fails the answer.

use std::ffi::OsString;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::facts::blob::blob_oid;
use crate::facts::extractor::Registry;
use crate::facts::hash::checksum;
use crate::facts::lang;
use crate::facts::language::Language;
use crate::facts::model::{BlobFacts, Fact, Lexical};
use diffctx_snapshot::snapshot::{ContentId, Listing, Oid, RepoPath, Result, SnapshotReader};

/// The stored layout, named in the key and in the file name. This file is under
/// `src/`, so a change to the layout moves [`FINGERPRINT`] whether or not this is
/// bumped.
pub const SCHEMA: u32 = 2;

/// The digest of this crate's sources, of the workspace crates it depends on and
/// of the lock file it was built with (`build.rs`): what an extractor emits is a function of them, so an
/// entry written by another build is a miss and nobody has to remember to say so.
pub const FINGERPRINT: u64 = include!(concat!(env!("OUT_DIR"), "/facts_fingerprint.in"));
pub const DEFAULT_CAP_BYTES: u64 = 256 * 1024 * 1024;
const ENTRY_SUFFIX: &str = ".json";
const TEMP_PREFIX: &str = ".tmp-";
const LISTINGS_KEPT: usize = 4;
const MEMORY_LIMIT: usize = 16_384;

type Memory = Mutex<FxHashMap<CacheKey, Arc<BlobFacts>>>;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// What an entry was produced by: the blob, the language, the build's fingerprint,
/// the digest of the grammar and the stored layout. Any of them changing is a miss.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct CacheKey {
    pub blob: Oid,
    pub language: Language,
    pub build: u64,
    pub grammar: u64,
    pub schema: u32,
}

impl CacheKey {
    fn file_name(&self) -> String {
        format!(
            "{}-{}-{:016x}-{:016x}-{}{ENTRY_SUFFIX}",
            self.blob, self.language, self.build, self.grammar, self.schema
        )
    }
}

#[derive(Serialize)]
struct EntryRef<'a> {
    language: Language,
    parse_errors: &'a [&'a [(u32, u32)]],
    facts: &'a [Fact],
    lexical: &'a [(Range<u32>, Lexical)],
}

#[derive(Deserialize)]
struct Entry {
    language: Language,
    parse_errors: Vec<Vec<(u32, u32)>>,
    facts: Vec<Fact>,
    lexical: Vec<(Range<u32>, Lexical)>,
}

/// What the cache did since it was built.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CacheStats {
    pub memory_hits: u64,
    pub disk_hits: u64,
    pub misses: u64,
    pub writes: u64,
    pub write_failures: u64,
    /// Entries found corrupt, unreadable or of another language.
    pub discarded: u64,
    pub evicted: u64,
}

#[derive(Default)]
struct Counters {
    memory_hits: AtomicU64,
    disk_hits: AtomicU64,
    misses: AtomicU64,
    writes: AtomicU64,
    write_failures: AtomicU64,
    discarded: AtomicU64,
    evicted: AtomicU64,
}

fn bump(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Stored {
    path: PathBuf,
    name: OsString,
    len: u64,
    modified: SystemTime,
}

/// A directory of checksummed entries under a byte cap, the least recently used
/// dropped first: what this crate's caches and the resolvers' state keep their
/// bytes in. Every failure is a miss or a skipped write, never an error.
pub struct Store {
    dir: PathBuf,
    cap: u64,
    suffix: &'static str,
    /// The bytes the directory holds, as far as this process knows; `None` until
    /// the first write measures it.
    used: Arc<Mutex<Option<u64>>>,
}

/// What an entry's name gave back.
pub enum StoreRead {
    Absent,
    /// Unreadable, or its checksum does not match: counted by the caller.
    Discarded,
    Body(Vec<u8>),
}

impl Store {
    pub fn new(dir: PathBuf, cap: u64, suffix: &'static str) -> Self {
        Self {
            dir,
            cap,
            suffix,
            used: Arc::new(Mutex::new(None)),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "the facts cache is the tool's own store under the user cache directory, not repository bytes; an entry whose metadata cannot be read is left out of the size count"
    )]
    fn scan(&self) -> Vec<Stored> {
        let Ok(dir) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        dir.flatten()
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.ends_with(self.suffix) || name.starts_with(TEMP_PREFIX)
            })
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                Some(Stored {
                    path: entry.path(),
                    name: entry.file_name(),
                    len: meta.len(),
                    modified: meta.modified().unwrap_or(UNIX_EPOCH),
                })
            })
            .collect()
    }

    /// The body of the entry `name`, its checksum verified; a hit marks it as
    /// recently used for the eviction that follows.
    #[allow(
        clippy::disallowed_methods,
        reason = "the facts cache is the tool's own store under the user cache directory, not repository bytes; an entry that does not read whole is a miss, counted as discarded"
    )]
    pub fn read(&self, name: &str) -> StoreRead {
        let path = self.dir.join(name);
        let mut bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return StoreRead::Absent,
            Err(_) => return StoreRead::Discarded,
        };
        let Some(body) = body_start(&bytes) else {
            return StoreRead::Discarded;
        };
        refresh(&path);
        bytes.drain(..body);
        StoreRead::Body(bytes)
    }

    /// Writes `body` under a checksum line beside the entry and renames it over, so a
    /// reader sees the old entry or the new one and never half of either. `false`
    /// when the directory or the file could not be written.
    pub fn write(&self, name: &str, body: &[u8], evicted: &AtomicU64) -> bool {
        let mut bytes = checksum(body).into_bytes();
        bytes.push(b'\n');
        bytes.extend_from_slice(body);
        let temp = self.dir.join(format!(
            "{TEMP_PREFIX}{}-{}",
            process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let written = fs::create_dir_all(&self.dir)
            .and_then(|()| fs::write(&temp, &bytes))
            .and_then(|()| fs::rename(&temp, self.dir.join(name)));
        if written.is_err() {
            let _ = fs::remove_file(&temp);
            return false;
        }
        self.account(bytes.len() as u64, evicted);
        true
    }

    /// Notes `added` bytes written and, past the cap, drops the least recently
    /// used entries down to nine tenths of it.
    fn account(&self, added: u64, evicted: &AtomicU64) {
        let mut used = lock(&self.used);
        let total = match *used {
            Some(total) => total + added,
            None => self.scan().iter().map(|file| file.len).sum(),
        };
        *used = Some(if total > self.cap {
            self.evict(evicted)
        } else {
            total
        });
    }

    fn evict(&self, evicted: &AtomicU64) -> u64 {
        let mut files = self.scan();
        files.sort_by(|a, b| (a.modified, &a.name).cmp(&(b.modified, &b.name)));
        let mut total: u64 = files.iter().map(|file| file.len).sum();
        let target = self.cap - self.cap / 10;
        for file in files {
            if total <= target {
                break;
            }
            if fs::remove_file(&file.path).is_ok() {
                total = total.saturating_sub(file.len);
                bump(evicted);
            }
        }
        total
    }
}

pub(crate) struct CachedListing {
    pub(crate) listing: Arc<Listing>,
    oids: Vec<OnceLock<Oid>>,
}

impl CachedListing {
    pub(crate) fn oid_or_try_init(
        &self,
        at: usize,
        compute: impl FnOnce() -> Result<Oid>,
    ) -> Result<Oid> {
        if let Some(slot) = self.oids.get(at) {
            if let Some(oid) = slot.get() {
                return Ok(oid.clone());
            }
            let oid = compute()?;
            let _ = slot.set(oid.clone());
            return Ok(oid);
        }
        compute()
    }
}

struct UserShared {
    dir: Option<PathBuf>,
    memory: Arc<Memory>,
    used: Arc<Mutex<Option<u64>>>,
}

static USER_SHARED: OnceLock<Mutex<Option<UserShared>>> = OnceLock::new();

fn shared_for(dir: Option<&Path>) -> (Arc<Memory>, Arc<Mutex<Option<u64>>>) {
    let mutex = USER_SHARED.get_or_init(|| Mutex::new(None));
    let mut guard = lock(mutex);
    if let Some(shared) = guard.as_ref().filter(|s| s.dir.as_deref() == dir) {
        return (Arc::clone(&shared.memory), Arc::clone(&shared.used));
    }
    let memory = Arc::default();
    let used = Arc::new(Mutex::new(None));
    *guard = Some(UserShared {
        dir: dir.map(Path::to_path_buf),
        memory: Arc::clone(&memory),
        used: Arc::clone(&used),
    });
    drop(guard);
    (memory, used)
}

fn remember_in(memory: &Memory, key: CacheKey, blob: Arc<BlobFacts>) {
    let mut map = lock(memory);
    if map.len() >= MEMORY_LIMIT {
        map.clear();
    }
    map.insert(key, blob);
}

/// Facts by [`CacheKey`], in memory and on disk. Hands out the same `Arc` to every
/// path and snapshot holding the blob.
pub struct FactsCache {
    registry: Registry,
    /// What its entries are keyed by: the build's, unless a test says otherwise.
    fingerprint: u64,
    store: Option<Store>,
    /// Off for a cache that must not remember anything (`disabled`).
    remember: bool,
    memory: Arc<Memory>,
    listings: Mutex<Vec<(ContentId, u64, Arc<CachedListing>)>>,
    counters: Counters,
}

impl FactsCache {
    /// A cache that persists under `dir`, created on the first write.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            store: Some(Store::new(dir, DEFAULT_CAP_BYTES, ENTRY_SUFFIX)),
            remember: true,
            ..Self::disabled()
        }
    }

    /// The user's cache directory ([`default_dir`]); in memory for the process
    /// when the environment names none.
    pub fn user() -> Self {
        let dir = default_dir(|name| std::env::var_os(name));
        let (memory, used) = shared_for(dir.as_deref());
        let store = dir.map(|dir| Store {
            used,
            ..Store::new(dir, DEFAULT_CAP_BYTES, ENTRY_SUFFIX)
        });
        Self {
            registry: lang::builtin_shared().clone(),
            fingerprint: FINGERPRINT,
            store,
            remember: true,
            memory,
            listings: Mutex::default(),
            counters: Counters::default(),
        }
    }

    /// Remembers within the process and writes nothing.
    pub fn in_memory() -> Self {
        Self {
            remember: true,
            ..Self::disabled()
        }
    }

    /// Remembers nothing and writes nothing: every file is extracted every time.
    pub fn disabled() -> Self {
        Self {
            registry: lang::builtin_shared().clone(),
            fingerprint: FINGERPRINT,
            store: None,
            remember: false,
            memory: Arc::default(),
            listings: Mutex::default(),
            counters: Counters::default(),
        }
    }

    /// The bytes the directory may hold before the least recently used entries go.
    #[must_use]
    pub fn with_cap(mut self, bytes: u64) -> Self {
        if let Some(store) = &mut self.store {
            store.cap = bytes;
        }
        self
    }

    /// Serves these extractors instead of the shipped ones.
    #[must_use]
    pub fn with_registry(mut self, registry: Registry) -> Self {
        self.registry = registry;
        self.memory = Arc::default();
        self
    }

    /// Keys its entries on this fingerprint instead of the build's: what a test
    /// uses to stand for another build.
    #[must_use]
    pub fn with_fingerprint(mut self, fingerprint: u64) -> Self {
        self.fingerprint = fingerprint;
        self
    }

    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn dir(&self) -> Option<&Path> {
        self.store.as_ref().map(|store| store.dir.as_path())
    }

    pub fn stats(&self) -> CacheStats {
        let c = &self.counters;
        let read = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        CacheStats {
            memory_hits: read(&c.memory_hits),
            disk_hits: read(&c.disk_hits),
            misses: read(&c.misses),
            writes: read(&c.writes),
            write_failures: read(&c.write_failures),
            discarded: read(&c.discarded),
            evicted: read(&c.evicted),
        }
    }

    pub(crate) fn get(&self, key: &CacheKey) -> Option<Arc<BlobFacts>> {
        let remembered = lock(&self.memory).get(key).cloned();
        if remembered.is_some() {
            bump(&self.counters.memory_hits);
            return remembered;
        }
        let loaded = self.store.as_ref().and_then(|store| {
            let name = key.file_name();
            self.read_entry(store, key, &name)
        });
        if let Some(blob) = loaded {
            bump(&self.counters.disk_hits);
            if self.remember {
                remember_in(&self.memory, key.clone(), Arc::clone(&blob));
            }
            Some(blob)
        } else {
            bump(&self.counters.misses);
            None
        }
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "an entry that does not decode is a miss, counted as discarded"
    )]
    fn read_entry(&self, store: &Store, key: &CacheKey, name: &str) -> Option<Arc<BlobFacts>> {
        let body = match store.read(name) {
            StoreRead::Absent => return None,
            StoreRead::Discarded => {
                bump(&self.counters.discarded);
                return None;
            }
            StoreRead::Body(body) => body,
        };
        let Some(entry) = serde_json::from_slice::<Entry>(&body)
            .ok()
            .filter(|entry| entry.language == key.language)
        else {
            bump(&self.counters.discarded);
            return None;
        };
        Some(Arc::new(BlobFacts::from_stored(
            entry.language,
            entry.facts,
            entry.lexical,
            entry.parse_errors,
        )))
    }

    /// Keeps `blob` under `key` when it is the file's whole answer, and returns it
    /// shared. A blob cut short by the budget or a panic is returned and not kept.
    pub(crate) fn put(&self, key: &CacheKey, blob: BlobFacts) -> Arc<BlobFacts> {
        let kept = blob.is_complete();
        let blob = Arc::new(blob);
        if !kept {
            return blob;
        }
        if self.remember {
            remember_in(&self.memory, key.clone(), Arc::clone(&blob));
        }
        if let Some(store) = &self.store {
            let name = key.file_name();
            self.write_entry(store, &name, &blob);
        }
        blob
    }

    fn write_entry(&self, store: &Store, name: &str, blob: &BlobFacts) {
        let Some(errors) = blob.parse_error_lines() else {
            return;
        };
        let entry = EntryRef {
            language: blob.language,
            parse_errors: &errors,
            facts: &blob.facts,
            lexical: &blob.lexical,
        };
        match serde_json::to_vec(&entry) {
            Ok(body) if store.write(name, &body, &self.counters.evicted) => {
                bump(&self.counters.writes);
            }
            _ => bump(&self.counters.write_failures),
        }
    }

    /// The blob of `path` in `reader`'s snapshot: the listing's, or the hash of its
    /// bytes in a working tree. `None` when the snapshot does not list it as source.
    pub fn oid_of(&self, reader: &SnapshotReader, path: &RepoPath) -> Result<Option<Oid>> {
        let cached = self.cached_listing(reader)?;
        let Ok(at) = (cached.listing.entries).binary_search_by(|entry| entry.path.cmp(path)) else {
            return Ok(None);
        };
        if let Some(oid) = &cached.listing.entries[at].oid {
            return Ok(Some(oid.clone()));
        }
        let Some(read) = reader.read(path)? else {
            return Ok(None);
        };
        cached.oid_or_try_init(at, || blob_oid(&read)).map(Some)
    }

    /// The listing of a snapshot, taken once per snapshot: it names each file's
    /// blob, which is what a lookup keys on.
    pub fn listing(&self, reader: &SnapshotReader) -> Result<Arc<Listing>> {
        self.cached_listing(reader)
            .map(|cached| Arc::clone(&cached.listing))
    }

    pub(crate) fn cached_listing(&self, reader: &SnapshotReader) -> Result<Arc<CachedListing>> {
        let admission = reader.admission().hash();
        let known = lock(&self.listings)
            .iter()
            .find(|(id, hash, _)| id == reader.id() && *hash == admission)
            .map(|(_, _, cached)| Arc::clone(cached));
        if let Some(cached) = known {
            return Ok(cached);
        }
        let raw = reader.list()?;
        let oids = if raw.entries.iter().any(|entry| entry.oid.is_none()) {
            (0..raw.entries.len()).map(|_| OnceLock::new()).collect()
        } else {
            Vec::new()
        };
        let cached = Arc::new(CachedListing {
            listing: Arc::new(raw),
            oids,
        });
        let mut listings = lock(&self.listings);
        listings.push((reader.id().clone(), admission, Arc::clone(&cached)));
        if listings.len() > LISTINGS_KEPT {
            listings.remove(0);
        }
        Ok(cached)
    }
}

/// Where the body starts, when the checksum line above it matches.
fn body_start(bytes: &[u8]) -> Option<usize> {
    let line_end = bytes.iter().position(|byte| *byte == b'\n')?;
    (bytes[..line_end] == *checksum(&bytes[line_end + 1..]).as_bytes()).then_some(line_end + 1)
}

/// `$DIFFCTX_CACHE_DIR`, else `$XDG_CACHE_HOME`, else `~/.cache` (`%LOCALAPPDATA%`
/// on Windows), then `diffctx/facts`. `env` is the lookup, so a test never
/// touches the process environment.
pub fn default_dir(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let get = |name: &str| env(name).filter(|value| !value.is_empty());
    let base = get("DIFFCTX_CACHE_DIR")
        .or_else(|| get("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .or_else(|| {
            if cfg!(windows) {
                get("LOCALAPPDATA").map(PathBuf::from)
            } else {
                get("HOME").map(|home| PathBuf::from(home).join(".cache"))
            }
        })?;
    Some(base.join("diffctx").join("facts"))
}

/// A hit marks the entry as recently used for the eviction that follows.
fn refresh(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}
