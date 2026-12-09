//! The state a resolver solved is kept by what it was solved from, and what comes
//! back is the state that went in: the definitions, the bindings, the losses and the
//! references of a warm family are those of the cold one, byte for byte. An entry that
//! is corrupt, or was cut short by the deadline, serves nothing and fails nothing.

mod snapshot_fixture;

use std::ops::Deref;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use diffctx_facts::facts::{BlobFacts, Extractor, FactsCache, Language};
use diffctx_resolve::resolve::{
    PythonResolver, ResolverCache, Solved, StateKey, TypeScriptResolver,
};
use diffctx_snapshot::snapshot::{AnalysisContext, RangeSpec, RunBudget, Side, SideTag};
use snapshot_fixture::Repo;

const PYTHON: &[(&str, &str)] = &[
    (
        "shop/pricing.py",
        "def total(items):\n    return sum(i.price for i in items)\n\n\nclass Tax:\n    def rate(self):\n        return 0.19\n",
    ),
    (
        "shop/checkout.py",
        "from shop.pricing import Tax, total\n\n\ndef charge(cart):\n    return cart.pay(total(cart.items) * Tax().rate())\n",
    ),
];

const TYPESCRIPT: &[(&str, &str)] = &[
    (
        "src/pricing.ts",
        "export function total(items: number[]): number {\n  return items.reduce((a, b) => a + b, 0);\n}\n",
    ),
    (
        "src/checkout.ts",
        "import { total } from './pricing';\n\nexport function charge(items: number[]): number {\n  return total(items) * 2;\n}\n",
    ),
];

fn context(repo: &Repo, budget: RunBudget) -> AnalysisContext {
    let head = repo.commit("snapshot");
    AnalysisContext::new(repo.root.clone(), RangeSpec::At(Side::Tree(head)), budget)
        .expect("an analysis context")
}

fn repo_of(files: &[(&str, &str)]) -> Repo {
    let repo = Repo::init();
    for (path, text) in files {
        repo.write(path, text);
    }
    repo
}

fn key_of(ctx: &AnalysisContext, cache: &FactsCache) -> StateKey {
    StateKey::of(ctx, SideTag::Head, cache, "test", |_| true).expect("a key")
}

/// Everything a consumer reads of a solved family, as one comparable text.
fn shown(solved: &Solved) -> String {
    let references: Vec<_> = solved
        .definitions()
        .iter()
        .map(|definition| solved.references_to(&definition.key))
        .collect();
    format!(
        "{:#?}\n{:#?}\n{:#?}\n{:#?}\n{:#?}",
        solved.definitions(),
        solved.bindings(),
        solved.losses(),
        solved.read_paths(),
        references
    )
}

fn entries(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .map(|listing| {
            listing
                .map(|entry| entry.expect("an entry").path())
                .collect()
        })
        .unwrap_or_default()
}

fn round_trips<R: Deref<Target = Solved>>(
    files: &[(&str, &str)],
    solve: impl Fn(&AnalysisContext, &FactsCache) -> R,
) {
    let repo = repo_of(files);
    let ctx = context(&repo, RunBudget::default());
    let facts = FactsCache::disabled();
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = ResolverCache::new(dir.path().to_path_buf());
    let key = key_of(&ctx, &facts);

    assert!(cache.get(&key).is_none(), "nothing is kept yet");
    let cold = solve(&ctx, &facts);
    assert!(!cold.definitions().is_empty() && !cold.bindings().is_empty());
    cache.put(&key, &cold);

    let warm = cache.get(&key).expect("a warm state");
    assert_eq!(shown(&warm), shown(&cold));
    assert_eq!(warm.definitions(), cold.definitions());
    assert_eq!(warm.bindings(), cold.bindings());
    let stats = cache.stats();
    assert_eq!((stats.hits, stats.misses, stats.writes), (1, 1, 1));
    assert_eq!(stats.discarded, 0);
}

#[test]
fn a_python_family_comes_back_as_it_went_in() {
    round_trips(PYTHON, |ctx, facts| {
        PythonResolver::open(ctx, SideTag::Head, facts).expect("the head resolves")
    });
}

#[test]
fn a_typescript_family_comes_back_as_it_went_in() {
    round_trips(TYPESCRIPT, |ctx, facts| {
        TypeScriptResolver::open(ctx, SideTag::Head, facts).expect("the head resolves")
    });
}

#[test]
fn a_changed_file_is_another_key() {
    let repo = repo_of(PYTHON);
    let ctx = context(&repo, RunBudget::default());
    let facts = FactsCache::disabled();
    let before = key_of(&ctx, &facts);

    repo.write(
        "shop/pricing.py",
        "def total(items):\n    return 0\n\n\nclass Tax:\n    pass\n",
    );
    let changed = context(&repo, RunBudget::default());
    let after = key_of(&changed, &facts);
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = ResolverCache::new(dir.path().to_path_buf());
    let resolver = PythonResolver::open(&ctx, SideTag::Head, &facts).expect("the head resolves");
    cache.put(&before, &resolver);
    assert!(cache.get(&before).is_some());
    assert!(
        cache.get(&after).is_none(),
        "the old state serves the new content"
    );
}

#[test]
fn a_damaged_entry_is_a_miss_and_is_counted() {
    for damage in [
        |bytes: &mut Vec<u8>| {
            let at = bytes.len() / 2;
            bytes[at] ^= 0x55;
        },
        |bytes: &mut Vec<u8>| bytes.truncate(bytes.len() / 2),
    ] {
        let repo = repo_of(PYTHON);
        let ctx = context(&repo, RunBudget::default());
        let facts = FactsCache::disabled();
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = ResolverCache::new(dir.path().to_path_buf());
        let key = key_of(&ctx, &facts);
        let resolver =
            PythonResolver::open(&ctx, SideTag::Head, &facts).expect("the head resolves");
        cache.put(&key, &resolver);
        let [entry] = entries(dir.path()).try_into().expect("one entry");
        let mut bytes = std::fs::read(&entry).expect("the entry");
        damage(&mut bytes);
        std::fs::write(&entry, bytes).expect("damage it");

        assert!(cache.get(&key).is_none(), "a damaged entry serves nothing");
        assert_eq!(cache.stats().discarded, 1);
    }
}

struct RaisesAfter {
    inner: Arc<dyn Extractor>,
    left: AtomicUsize,
    flag: Arc<AtomicBool>,
}

impl Extractor for RaisesAfter {
    fn language(&self) -> Language {
        self.inner.language()
    }

    fn grammar(&self) -> u64 {
        self.inner.grammar()
    }

    fn extract(&self, text: &[u8], budget: &RunBudget) -> BlobFacts {
        let blob = self.inner.extract(text, budget);
        if self.left.fetch_sub(1, Ordering::Relaxed) == 1 {
            self.flag.store(true, Ordering::Relaxed);
        }
        blob
    }
}

#[test]
fn a_state_cut_short_by_the_deadline_is_not_kept() {
    let repo = repo_of(PYTHON);
    let flag = Arc::new(AtomicBool::new(false));
    let budget = RunBudget {
        cancel: Some(Arc::clone(&flag)),
        ..RunBudget::default()
    };
    let ctx = context(&repo, budget);
    let facts = FactsCache::disabled();
    let mut registry = facts.registry().clone();
    let inner = Arc::clone(registry.get(Language::Python).expect("python is shipped"));
    registry.register(Arc::new(RaisesAfter {
        inner,
        left: AtomicUsize::new(PYTHON.len()),
        flag,
    }));
    let facts = facts.with_registry(registry);
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = ResolverCache::new(dir.path().to_path_buf());
    let key = key_of(&ctx, &facts);
    let resolver = PythonResolver::open(&ctx, SideTag::Head, &facts).expect("the head resolves");

    cache.put(&key, &resolver);
    assert!(entries(dir.path()).is_empty(), "a cut run left an entry");
    assert!(cache.get(&key).is_none());
    assert_eq!(cache.stats().writes, 0);
}

#[test]
fn a_disabled_cache_keeps_nothing() {
    let repo = repo_of(PYTHON);
    let ctx = context(&repo, RunBudget::default());
    let facts = FactsCache::disabled();
    let key = key_of(&ctx, &facts);
    let resolver = PythonResolver::open(&ctx, SideTag::Head, &facts).expect("the head resolves");
    let cache = ResolverCache::disabled();
    cache.put(&key, &resolver);
    assert!(cache.get(&key).is_none());
}
