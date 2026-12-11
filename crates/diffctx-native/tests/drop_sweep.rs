// The sweep of what the engine drops, caps or skips, as data (arch migration, blocker 1).
//
// `loss_sweep.rs` forces the variants of `Loss`. The drops that reached an answer as a
// false «complete» or «empty» were not `Loss`es: a candidate no account counted, a cap
// that zeroed a count, an unread test file read as «no test link», a document dropped
// before «no line spells it», a symbol core dropped, a call through an alias settled.
// Each sat as a row in a known list (`known_below_threshold.txt`,
// `identity_without_account.txt`) as if it were a shortfall of recall. So this file
// reads the places where answers are parked and the places where the engine cuts, and
// holds both to one rule: a false claim is never a known quantity.
//
// no_case_leaves_a_false_claim   the witnesses of drop_sites.txt pass the oracle with no
//                                failure, and a case a known list parks fails no check
//                                that says something false (a shortfall of recall is
//                                what the lists are for)
// a_cap_is_never_silent          each case of the corpus, asked under three budgets, is
//                                never `empty` where the unbudgeted answer is not, and
//                                loses no caller row without a count, limit or gap
// every_cap_is_a_row             every cap constant of the crates that cut input is a row
//                                of drop_sites.txt; a new one fails until it has a row
// a_forced_fault_never_leaves_a_false_claim
//                                each `fault` row names a run that injects a failed read, a
//                                failed search or an undecodable file; the answer is an error,
//                                a disclosed loss or the clean answer, never a smaller one that
//                                looks complete (unix: the run drives a `git` shim)
//
// What stays red is listed in drop_sweep_known_red.txt with its reason, held in both
// directions. Knobs:
//   DIFFCTX_DROP_EVERY       the cap sweep runs every n-th case of the corpus (default 12)
//                            and always the witnesses and the parked cases
//   DIFFCTX_DROP_REPORT      append one `<case> | <finding>` line per red case
//   DIFFCTX_DROP_IGNORE_RED  report and pass, to fill the known-red file
//   DIFFCTX_CLASS_SHARD      K/N, as for the class suites

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

#[path = "support/accounting.rs"]
mod accounting;
#[path = "support/fact_keys.rs"]
mod fact_keys;
#[path = "common/oracle/mod.rs"]
mod oracle;
mod support;

use oracle::case::{Case, Mode, parse};
use oracle::engine::Answer;

const TABLE: &str = "drop_sites.txt";
const KNOWN_RED: &str = "drop_sweep_known_red.txt";

fn tests_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root")
        .to_path_buf()
}

fn cases_root() -> PathBuf {
    repo_root().join("tests").join("cases")
}

fn knob(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

// The lines of a data file, comments and blank lines left out.
fn lines_of(file: &str) -> Vec<String> {
    let path = tests_dir().join(file);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

// The cells of a `|`-separated data file.
fn rows(file: &str) -> Vec<Vec<String>> {
    lines_of(file)
        .iter()
        .map(|line| {
            line.split('|')
                .map(|cell| cell.trim().to_string())
                .collect()
        })
        .collect()
}

// ---- cases ----

struct Named {
    name: String,
    mode: Mode,
    language: String,
    path: PathBuf,
}

// `<mode>/<language>/<case>`, as the known lists name an oracle case.
fn named(name: &str) -> Result<Named, String> {
    let mut parts = name.splitn(3, '/');
    let (Some(dir), Some(language), Some(rest)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!("{name}: not <mode>/<language>/<case>"));
    };
    let mode = match dir {
        "impact" => Mode::Impact,
        "symbol" => Mode::Symbol,
        other => return Err(format!("{name}: `{other}` is no oracle mode")),
    };
    Ok(Named {
        name: name.to_string(),
        mode,
        language: language.to_string(),
        path: cases_root()
            .join(dir)
            .join(language)
            .join(format!("{rest}.yaml")),
    })
}

struct Judged {
    named: Named,
    // A witness of the table: any failure is a finding.
    witness: bool,
}

// The witnesses of the table, the oracle cases `known_below_threshold.txt` parks and the
// cases `identity_without_account.txt` calls a blocker.
fn judged_cases() -> Vec<Judged> {
    let mut seen: BTreeMap<String, bool> = BTreeMap::new();
    for row in rows(TABLE).iter().filter(|row| row[0] == "witness") {
        seen.insert(row[2].clone(), true);
    }
    for line in lines_of("known_below_threshold.txt") {
        if let Some(name) = line.split_whitespace().next() {
            seen.entry(name.to_string()).or_insert(false);
        }
    }
    for line in lines_of("identity_without_account.txt") {
        let mut words = line.split_whitespace();
        if let (Some(name), Some("blocker")) = (words.next(), words.next()) {
            seen.entry(name.to_string()).or_insert(false);
        }
    }
    seen.into_iter()
        .filter(|(name, _)| name.starts_with("impact/") || name.starts_with("symbol/"))
        .map(|(name, witness)| Judged {
            named: named(&name).unwrap_or_else(|why| panic!("{why}")),
            witness,
        })
        .collect()
}

// A false claim is what blocker 1 names: a «complete» where the case declares partial, an
// «empty» where it expects a relation or a gap, a relation listed firmly that the case calls
// a decoy, a file listed as naming a changed path that does not. A failure that says the
// answer did not find something, or that it added a hedge (an extra unknown, a `candidate`
// or `unresolved` row), is noise: the oracle and the acceptance measure it, this sweep
// does not.
const MISSES: [&str; 8] = [
    " is not listed as ",
    " is not reported as ",
    " is not stated as ",
    " does not name its tests as the whole search",
    "the key search does not list it",
    "expected the unknown",
    "the answer reports no such definition",
    "unexpected []",
];

const HEDGES: [&str; 2] = [
    "expected no unknown; the answer names ",
    "but the case declares no partial for it",
];

// The same words as `common/oracle/judge.rs` spells them.
const JUDGE_WORDS: [&str; 14] = [
    "is not listed as ",
    "is not reported as ",
    "is not stated as ",
    "does not name its tests as the whole search",
    "the key search does not list it",
    "expected the unknown",
    "the answer reports no such definition",
    "unexpected [",
    "relations to `",
    "+ extra",
    "expected no unknown; the answer names ",
    "but the case declares no partial for it",
    "decoy `",
    "` is related to `",
];

fn hedged(row: &str) -> bool {
    row.contains("[candidate") || row.contains("[unresolved")
}

fn is_noise(failure: &str) -> bool {
    if MISSES.iter().any(|marker| failure.contains(marker))
        || HEDGES.iter().any(|m| failure.contains(m))
    {
        return true;
    }
    if failure.starts_with("relations to `") {
        return failure
            .lines()
            .filter(|line| line.trim_start().starts_with("+ extra"))
            .all(hedged);
    }
    failure.starts_with("decoy `") && failure.contains("` is related to `") && hedged(failure)
}

fn judge_case(case: &Judged) -> Option<String> {
    let named = &case.named;
    let outcome = match oracle::evaluate(&named.name, &named.path, named.mode, &named.language) {
        Ok(outcome) => outcome,
        Err(why) => return Some(format!("the case did not run: {why}")),
    };
    if outcome.disputed {
        return None;
    }
    let bad: Vec<&str> = outcome
        .failures
        .iter()
        .map(String::as_str)
        .filter(|failure| case.witness || !is_noise(failure))
        .collect();
    (!bad.is_empty()).then(|| bad.join("\n"))
}

// ---- running ----

fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let width = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
    let work = &work;
    let mut out = Vec::with_capacity(items.len());
    for batch in items.chunks(width) {
        let done: Vec<R> = std::thread::scope(|scope| {
            let runs: Vec<_> = batch
                .iter()
                .map(|item| scope.spawn(move || work(item)))
                .collect();
            runs.into_iter()
                .map(|run| run.join().expect("a sweep run"))
                .collect()
        });
        out.extend(done);
    }
    out
}

fn report(found: &BTreeMap<String, String>) {
    let Some(path) = knob("DIFFCTX_DROP_REPORT") else {
        return;
    };
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .unwrap_or_else(|e| panic!("open {path}: {e}"));
    for (name, finding) in found {
        let first = finding.lines().next().unwrap_or("");
        writeln!(file, "{name} | {first}").expect("write the report");
    }
}

// The known-red rows and their reasons.
fn known_red() -> BTreeMap<String, String> {
    rows(KNOWN_RED)
        .into_iter()
        .map(|row| (row[0].clone(), row.get(1).cloned().unwrap_or_default()))
        .collect()
}

// A finding is a regression unless the known-red file lists it; a listed row that is not
// found is stale.
fn settle(what: &str, found: &BTreeMap<String, String>, known: &BTreeMap<String, String>) {
    report(found);
    if knob("DIFFCTX_DROP_IGNORE_RED").is_some() {
        return;
    }
    let new: Vec<String> = found
        .iter()
        .filter(|(name, _)| !known.contains_key(*name))
        .map(|(name, finding)| format!("{name}\n{finding}"))
        .collect();
    assert!(
        new.is_empty(),
        "{what}: {} case(s) leave a false claim and are not in {KNOWN_RED}\n\n{}",
        new.len(),
        new.join("\n\n")
    );
    let stale: Vec<&String> = known
        .keys()
        .filter(|name| !found.contains_key(*name))
        .collect();
    assert!(
        stale.is_empty(),
        "{what}: {KNOWN_RED} lists a case that no longer fails, remove the row: {stale:?}"
    );
}

#[test]
fn no_case_leaves_a_false_claim() {
    let cases = judged_cases();
    assert!(!cases.is_empty(), "no case to judge");
    let found: BTreeMap<String, String> =
        in_parallel(&cases, |case| (case.named.name.clone(), judge_case(case)))
            .into_iter()
            .filter_map(|(name, finding)| finding.map(|finding| (name, finding)))
            .collect();
    let known: BTreeMap<String, String> = known_red()
        .into_iter()
        .filter(|(name, _)| !name.starts_with("cap:") && !name.starts_with("fault:"))
        .collect();
    settle("no_case_leaves_a_false_claim", &found, &known);
}

// ---- the cap axis ----

// Under 40 tokens a path consumer no longer fits, under 1 nothing but the least does.
const BUDGETS: [&str; 3] = ["1", "40", "200"];
// A budget no corpus answer reaches: the answer the cap shed nothing from.
const UNLIMITED: &str = "1000000";

struct Loaded {
    named: Named,
    case: Case,
}

// Every oracle case of the corpus, by path.
fn corpus() -> Vec<Loaded> {
    let mut loaded = Vec::new();
    for mode in [Mode::Impact, Mode::Symbol] {
        for language in oracle::LANGUAGES {
            let dir = cases_root().join(mode.name()).join(language);
            if !dir.exists() {
                continue;
            }
            let mut paths: Vec<PathBuf> = WalkDir::new(&dir)
                .follow_links(false)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_file())
                .map(walkdir::DirEntry::into_path)
                .filter(|path| path.extension().is_some_and(|x| x == "yaml" || x == "yml"))
                .collect();
            paths.sort();
            for path in paths {
                let rel = path
                    .strip_prefix(&dir)
                    .unwrap_or(&path)
                    .with_extension("")
                    .to_string_lossy()
                    .replace('\\', "/");
                let name = format!("{}/{language}/{rel}", mode.name());
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let Ok(raw) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if let Ok(case) = parse(&raw, stem, mode) {
                    loaded.push(Loaded {
                        named: Named {
                            name,
                            mode,
                            language: (*language).to_string(),
                            path,
                        },
                        case,
                    });
                }
            }
        }
    }
    loaded
}

// The case with its own `--budget` replaced.
fn with_budget(case: &Case, budget: &str) -> Case {
    let mut forced = case.clone();
    let mut args = Vec::new();
    let mut own = case.query.args.iter();
    while let Some(arg) = own.next() {
        if arg == "--budget" {
            own.next();
        } else {
            args.push(arg.clone());
        }
    }
    args.extend(["--budget".to_string(), budget.to_string()]);
    forced.query.args = args;
    forced
}

fn definitions(answer: &Answer) -> BTreeSet<String> {
    answer.touched.iter().map(ToString::to_string).collect()
}

// What the capped answer lost that it does not say it lost.
fn shed_unannounced(reference: &Answer, forced: &Answer) -> Option<String> {
    if forced.empty && !reference.empty {
        return Some("the answer is empty under the cap and is not without it".to_string());
    }
    // A definition the cap shed whole is the answer's own `omitted`, not a row.
    if !definitions(reference).is_subset(&definitions(forced)) {
        return None;
    }
    let kept: BTreeSet<&str> = forced
        .caller_rows
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    let lost = reference
        .caller_rows
        .iter()
        .filter(|(path, _)| !kept.contains(path.as_str()))
        .count();
    let said = forced.truncated > 0
        || forced.counted_not_listed > 0
        || forced.run_disclosure
        || !forced.gapped.is_empty()
        || !forced.coverage.is_empty()
        || !forced.unknowns.is_empty();
    (lost > 0 && !said)
        .then(|| format!("{lost} caller row(s) are gone and no count, limit or gap says so"))
}

fn cap_finding(loaded: &Loaded) -> Option<String> {
    let name = &loaded.named.name;
    // A case that does not run unbudgeted is the oracle suite's business.
    let Ok(reference) = oracle::engine::run(&with_budget(&loaded.case, UNLIMITED), name) else {
        return None;
    };
    let mut found = Vec::new();
    for budget in BUDGETS {
        match oracle::engine::run(&with_budget(&loaded.case, budget), name) {
            Ok(forced) => {
                if let Some(why) = shed_unannounced(&reference, &forced) {
                    found.push(format!("--budget {budget}: {why}"));
                }
            }
            Err(why) => found.push(format!(
                "--budget {budget}: the run failed where the unbudgeted one did not: {why}"
            )),
        }
    }
    (!found.is_empty()).then(|| found.join("\n"))
}

#[test]
fn a_cap_is_never_silent() {
    let every: usize = knob("DIFFCTX_DROP_EVERY")
        .map_or(12, |v| v.parse().expect("DIFFCTX_DROP_EVERY is a number"));
    let must: BTreeSet<String> = judged_cases()
        .into_iter()
        .map(|case| case.named.name)
        .collect();
    let chosen: Vec<Loaded> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(at, loaded)| must.contains(&loaded.named.name) || at % every == 0)
        .map(|(_, loaded)| loaded)
        .filter(|loaded| support::classes::in_shard(&loaded.named.name))
        .collect();
    assert!(!chosen.is_empty(), "no case to cap");
    let found: BTreeMap<String, String> = in_parallel(&chosen, |loaded| {
        (loaded.named.name.clone(), cap_finding(loaded))
    })
    .into_iter()
    .filter_map(|(name, finding)| finding.map(|finding| (format!("cap:{name}"), finding)))
    .collect();
    // The rows of cases outside this run's shard or sample are not stale.
    let ran: BTreeSet<String> = chosen
        .iter()
        .map(|loaded| format!("cap:{}", loaded.named.name))
        .collect();
    let known: BTreeMap<String, String> = known_red()
        .into_iter()
        .filter(|(name, _)| name.starts_with("cap:") && ran.contains(name))
        .collect();
    settle("a_cap_is_never_silent", &found, &known);
}

// ---- the census of caps ----

const CENSUS_CRATES: [&str; 4] = [
    "diffctx-answer",
    "diffctx-occurrence",
    "diffctx-snapshot",
    "diffctx-resolve",
];
const CAP_WORDS: [&str; 6] = ["MAX", "CAP", "LIMIT", "BUDGET", "CUTOFF", "SIZE"];

// The name of a cap constant a line declares.
fn cap_name(line: &str) -> Option<String> {
    let mut rest = line.trim();
    for prefix in ["pub(crate) ", "pub(super) ", "pub "] {
        if let Some(after) = rest.strip_prefix(prefix) {
            rest = after;
            break;
        }
    }
    let rest = rest.strip_prefix("const ")?;
    let name: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    let after = rest[name.len()..].trim_start();
    if name.is_empty() || !after.starts_with(':') || name.chars().any(char::is_lowercase) {
        return None;
    }
    name.split('_')
        .any(|part| CAP_WORDS.contains(&part))
        .then_some(name)
}

// `<crate>/src/<file>.rs:<NAME>` for every cap constant of the crates that cut input.
fn cap_constants() -> BTreeSet<String> {
    let crates = repo_root().join("crates");
    let mut found = BTreeSet::new();
    for name in CENSUS_CRATES {
        for entry in WalkDir::new(crates.join(name).join("src"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == "rs"))
        {
            let text = std::fs::read_to_string(entry.path())
                .unwrap_or_else(|e| panic!("read {}: {e}", entry.path().display()));
            let rel = entry
                .path()
                .strip_prefix(&crates)
                .expect("a file under crates")
                .to_string_lossy()
                .replace('\\', "/");
            for line in text.lines() {
                if let Some(cap) = cap_name(line) {
                    found.insert(format!("{rel}:{cap}"));
                }
            }
        }
    }
    found
}

#[test]
fn every_cap_is_a_row() {
    let table: BTreeMap<String, String> = rows(TABLE)
        .into_iter()
        .filter(|row| row[0] == "cap")
        .map(|row| (row[1].clone(), row[2].clone()))
        .collect();
    let found = cap_constants();
    let missing: Vec<&String> = found.iter().filter(|c| !table.contains_key(*c)).collect();
    assert!(
        missing.is_empty(),
        "a cap with no row in {TABLE}: add `cap | <file>:<NAME> | -` and say what forces it\n{missing:#?}"
    );
    let gone: Vec<&String> = table.keys().filter(|c| !found.contains(*c)).collect();
    assert!(
        gone.is_empty(),
        "{TABLE} lists a cap no source declares any more\n{gone:#?}"
    );
    let mut unknown = Vec::new();
    for (cap, forced) in &table {
        let real = forced == "-"
            || forced == "axis budget"
            || named(forced).is_ok_and(|case| case.path.exists());
        if !real {
            unknown.push(format!("{cap}: forced by `{forced}`, which is no case"));
        }
    }
    assert!(unknown.is_empty(), "{unknown:#?}");
    let unforced = table.values().filter(|forced| *forced == "-").count();
    eprintln!(
        "drop sites: {} caps, {unforced} that no run forces",
        table.len()
    );
}

// ---- the fault axis ----

// What a `fault` row of the table is forced by: a run that injects one fault into the
// engine's reads and holds the answer to one rule, never a smaller answer that looks
// complete. `-` is a site no run forces yet. The runs live in `faults` (unix: the git shim).
const FAULT_SCENARIOS: [&str; 8] = [
    // every blob read struck in turn, on a repository whose files all spell the name
    "reads:lib",
    // every blob read struck in turn, on a change that removes a definition and a script
    "reads:removed",
    // the loss account: a failed `git grep` and a struck head read, alone and together
    "loss-account",
    // `--symbol` while `git grep` fails
    "grep:symbol",
    // a caller file that is not UTF-8, asked as impact and as symbol
    "decode",
    "decode:symbol",
    // `--symbol` on a bare name whose second `git grep`, the search for the locals other
    // definitions give it, is the one call that fails
    "siblings:symbol",
    // `--symbol` on a parameter name, every blob read struck in turn
    "parameter:symbol",
];

#[cfg(unix)]
mod faults {
    use std::collections::BTreeSet;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    use serde_json::Value;
    use tempfile::TempDir;

    use super::support::answer::{changed_rows, impact_disclosed, relations};
    use super::support::fake_git::FAKE_GIT;
    use super::support::{commit_all, diffctx_unclocked, init_repo};

    const LIB: &str = "def f(a):\n    return a\n";
    const LIB_CHANGED: &str = "def f(a):\n    return a + 1\n";
    const CALLER: &[u8] = b"from lib import f\n\n\ndef main():\n    return f(1)\n";
    const TEST_OF_LIB: &str = "from lib import f\n\n\ndef test_f():\n    assert f(1) == 1\n";
    // A reader that decodes the file as UTF-8 cannot read this line.
    const NOT_UTF8: &[u8] = b"# \xff\n";
    const MAX_STRIKES: usize = 500;
    const GREP_FAILS: [(&str, &str); 2] = [("FAKE_GIT_TARGET", "grep"), ("FAKE_GIT_MODE", "fail")];

    #[derive(Clone, Copy)]
    enum Query {
        Impact,
        Symbol,
        Locals,
        Parameter,
    }

    impl Query {
        fn args(self) -> &'static [&'static str] {
            match self {
                Self::Impact => &[
                    ".",
                    "--diff",
                    "HEAD~1..HEAD",
                    "--mode",
                    "impact",
                    "-f",
                    "json",
                    "-q",
                ],
                Self::Symbol => &[".", "--symbol", "f", "-f", "json", "-q"],
                Self::Locals => &[".", "--symbol", "helper", "-f", "json", "-q"],
                Self::Parameter => &[".", "--symbol", "amount", "-f", "json", "-q"],
            }
        }
    }

    // What a struck run must show beyond the rule every run is held to.
    #[derive(Clone, Copy)]
    enum Check {
        Plain,
        // A recorded loss leaves no definition complete and gapless.
        NoCompleteOnLoss,
        // A recorded loss leaves the definition `f` stopped by a read.
        StoppedOnLoss,
    }

    struct Rig {
        tmp: TempDir,
    }

    fn real_git() -> String {
        let out = Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .expect("locate git");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    // A repository `build` fills, beside a `git` that fails the call it is told to.
    fn rig(build: impl FnOnce(&Path)) -> Rig {
        let tmp = TempDir::new().expect("tempdir");
        let repo = tmp.path().join("repo");
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let fake = bin.join("git");
        std::fs::write(&fake, FAKE_GIT).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A file where the cache directory belongs: no blob is served from disk, so every
        // read of the run is counted.
        std::fs::write(tmp.path().join("no-cache"), "").unwrap();
        init_repo(&repo);
        build(&repo);
        Rig { tmp }
    }

    impl Rig {
        fn run(&self, query: Query, env: &[(&str, &str)]) -> Output {
            let dir = self.tmp.path();
            let path = format!(
                "{}:{}",
                dir.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let mut command = diffctx_unclocked();
            command
                .current_dir(dir.join("repo"))
                .args(query.args())
                .env("PATH", path)
                .env("REAL_GIT", real_git())
                .env("FAKE_GIT_TARGET", "no-such-verb")
                .env("FAKE_GIT_MODE", "none")
                .env("FAKE_GIT_PIDS", dir.join("pids"))
                .env("FAKE_GIT_CALLS", dir.join("calls"))
                .env("DIFFCTX_CACHE_DIR", dir.join("no-cache"))
                .env("DIFFCTX_NO_MARKER", "1");
            for (key, value) in env {
                command.env(key, value);
            }
            command.output().expect("run diffctx")
        }
    }

    fn put(repo: &Path, rel: &str, bytes: &[u8]) {
        let path: PathBuf = repo.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    // `lib.py` changes; `app.py` and the test both spell `f`.
    fn lib_repo(caller: &[u8]) -> Rig {
        rig(|repo| {
            put(repo, "lib.py", LIB.as_bytes());
            put(repo, "app.py", caller);
            put(repo, "tests/test_lib.py", TEST_OF_LIB.as_bytes());
            commit_all(repo, "base");
            put(repo, "lib.py", LIB_CHANGED.as_bytes());
            commit_all(repo, "change");
        })
    }

    // The last commit removes `legacy` (which `old.py` calls) and a script `ops.md` names.
    fn removed_repo() -> Rig {
        rig(|repo| {
            put(
                repo,
                "pricing.py",
                b"def total(items):\n    return sum(items)\n\n\ndef legacy(items):\n    return items\n",
            );
            put(
                repo,
                "checkout.py",
                b"from pricing import total\n\n\ndef charge(cart):\n    return total(cart)\n",
            );
            put(
                repo,
                "old.py",
                b"from pricing import legacy\n\n\ndef use_legacy(cart):\n    return legacy(cart)\n",
            );
            put(repo, "scripts/rotate.sh", b"echo rotate\n");
            put(repo, "ops.md", b"Run scripts/rotate.sh weekly.\n");
            commit_all(repo, "base");
            put(
                repo,
                "pricing.py",
                b"def total(items):\n    return sum(items) * 3\n",
            );
            std::fs::remove_file(repo.join("scripts/rotate.sh")).unwrap();
            commit_all(repo, "drop legacy and the script");
        })
    }

    // `lib.py` defines `helper`; `outer.py` gives the name to a local the answer owes.
    fn locals_repo() -> Rig {
        rig(|repo| {
            put(
                repo,
                "lib.py",
                b"def helper():\n    return 1\n\n\ndef run():\n    return helper()\n",
            );
            put(
                repo,
                "outer.py",
                b"def outer():\n    def helper():\n        return 2\n    return helper()\n",
            );
            commit_all(repo, "base");
        })
    }

    // `charge` takes `amount`; the one call that names the parameter is in `app.py`.
    fn parameter_repo() -> Rig {
        rig(|repo| {
            put(repo, "lib.py", b"def charge(amount):\n    return amount\n");
            put(
                repo,
                "app.py",
                b"from lib import charge\n\n\ndef main():\n    return charge(amount=5)\n",
            );
            commit_all(repo, "base");
        })
    }

    fn claims_of(doc: &Value) -> BTreeSet<String> {
        let mut all = relations(doc);
        all.extend(changed_rows(doc));
        all
    }

    fn json(out: &Output) -> Result<Value, String> {
        serde_json::from_slice(&out.stdout)
            .map_err(|e| format!("exit 0 with stdout that is not JSON ({e})"))
    }

    // What the clean run claims; a clean run that claims nothing measures nothing.
    fn truth(rig: &Rig, query: Query) -> Result<BTreeSet<String>, String> {
        let out = rig.run(query, &[]);
        if !out.status.success() {
            return Err(format!(
                "the clean run failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        let claims = claims_of(&json(&out)?);
        if claims.is_empty() {
            return Err("the clean run claimed nothing, so the run measures nothing".to_string());
        }
        Ok(claims)
    }

    fn definition_f(doc: &Value) -> Option<&Value> {
        doc["definitions"]
            .as_array()?
            .iter()
            .find(|d| d["symbol"] == "f")
    }

    fn stopped_by_a_read(definition: &Value) -> bool {
        definition["gaps"].as_array().is_some_and(|gaps| {
            gaps.iter().any(|g| {
                g["kind"] == "stopped" && g["reasons"] == serde_json::json!(["read_failed"])
            })
        })
    }

    fn lost_a_read(doc: &Value) -> bool {
        doc["coverage"]["limits"]
            .as_array()
            .is_some_and(|limits| limits.iter().any(|reason| reason == "read_failed"))
    }

    // A failed fault ends the run with an error that names it, or leaves an answer that
    // owns up to a loss, or leaves the answer the clean run gave.
    fn judge(truth: &BTreeSet<String>, out: &Output, check: Check) -> Result<(), String> {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            return match out.status.code() {
                Some(1..=4) if !stderr.trim().is_empty() => Ok(()),
                code => Err(format!(
                    "exit {code:?} with stderr {stderr:?}: an error names what failed and exits with its code"
                )),
            };
        }
        let doc = json(out)?;
        if lost_a_read(&doc) {
            match check {
                Check::Plain => {}
                Check::NoCompleteOnLoss => {
                    let whole: Vec<String> = doc["definitions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|d| {
                            d["coverage"]["calls"]["complete"] == true
                                && d["gaps"].as_array().is_none_or(Vec::is_empty)
                        })
                        .map(|d| d["symbol"].to_string())
                        .collect();
                    if !whole.is_empty() {
                        return Err(format!("a lost read left {whole:?} complete and gapless"));
                    }
                }
                Check::StoppedOnLoss => {
                    if definition_f(&doc).is_some_and(|d| !stopped_by_a_read(d)) {
                        return Err(
                            "a lost read hid the stop a failed search made on `f`".to_string()
                        );
                    }
                }
            }
        }
        if impact_disclosed(&doc) || &claims_of(&doc) == truth {
            return Ok(());
        }
        Err(format!(
            "a smaller answer that looks complete\nmissing: {:?}\nextra: {:?}",
            truth.difference(&claims_of(&doc)).collect::<Vec<_>>(),
            claims_of(&doc).difference(truth).collect::<Vec<_>>()
        ))
    }

    // Every blob read of the run struck in turn (`spec` is the knob's value for the n-th),
    // judged; the findings, and how many reads were struck.
    fn strikes(
        rig: &Rig,
        query: Query,
        truth: &BTreeSet<String>,
        extra: &[(&str, &str)],
        spec: fn(usize) -> String,
        check: Check,
    ) -> (Vec<String>, usize) {
        let mut findings = Vec::new();
        for n in 0..MAX_STRIKES {
            let at = spec(n);
            let mut env = vec![("DIFFCTX_TEST_READ_FAULT", at.as_str())];
            env.extend_from_slice(extra);
            let out = rig.run(query, &env);
            if !String::from_utf8_lossy(&out.stderr).contains("injected read fault") {
                return (findings, n);
            }
            if let Err(why) = judge(truth, &out, check) {
                findings.push(format!("blob read {n}: {why}"));
            }
        }
        panic!("the strikes never ended");
    }

    fn settled(findings: Vec<String>, struck: usize) -> Option<String> {
        if struck == 0 {
            return Some("no read was struck, so the run measures nothing".to_string());
        }
        (!findings.is_empty()).then(|| findings.join("\n"))
    }

    fn reads(rig: &Rig, query: Query, check: Check) -> Option<String> {
        let truth = match truth(rig, query) {
            Ok(truth) => truth,
            Err(why) => return Some(why),
        };
        let (findings, struck) = strikes(rig, query, &truth, &[], |n| n.to_string(), check);
        settled(findings, struck)
    }

    // fj#397: the excuse of a lost file is its path alone, so a read no search names, or a
    // failed search no path records, leaves the definition complete.
    fn loss_account() -> Option<String> {
        let rig = lib_repo(CALLER);
        let truth = match truth(&rig, Query::Impact) {
            Ok(truth) => truth,
            Err(why) => return Some(why),
        };
        let mut found = Vec::new();
        let alone = rig.run(Query::Impact, &GREP_FAILS);
        match json(&alone) {
            Ok(doc) if definition_f(&doc).is_some_and(|d| !stopped_by_a_read(d)) => {
                found.push("a failed search alone does not stop `f`".to_string());
            }
            Ok(_) => {}
            Err(why) => found.push(why),
        }
        let head: fn(usize) -> String = |n| format!("head:{n}");
        let (beside, _) = strikes(
            &rig,
            Query::Impact,
            &truth,
            &GREP_FAILS,
            head,
            Check::StoppedOnLoss,
        );
        found.extend(
            beside
                .into_iter()
                .map(|why| format!("beside a failed search, {why}")),
        );
        let (struck, count) = strikes(
            &rig,
            Query::Impact,
            &truth,
            &[],
            head,
            Check::NoCompleteOnLoss,
        );
        found.extend(struck);
        settled(found, count)
    }

    fn grep_symbol() -> Option<String> {
        let rig = lib_repo(CALLER);
        let truth = match truth(&rig, Query::Symbol) {
            Ok(truth) => truth,
            Err(why) => return Some(why),
        };
        judge(&truth, &rig.run(Query::Symbol, &GREP_FAILS), Check::Plain).err()
    }

    // A run with its git calls numbered, the call numbered `fail` failed (`none`: none),
    // and the calls it made in order.
    fn numbered(rig: &Rig, name: &str, fail: &str) -> (Output, Vec<String>) {
        let slots = rig.tmp.path().join(name);
        std::fs::create_dir_all(&slots).unwrap();
        std::fs::write(slots.join("next"), "0\n").unwrap();
        let slots_env = slots.to_str().expect("utf-8 path");
        let out = rig.run(
            Query::Locals,
            &[("FAKE_GIT_SLOTS", slots_env), ("FAKE_GIT_FAIL_INDEX", fail)],
        );
        let log = std::fs::read_to_string(slots.join("calls")).unwrap_or_default();
        (out, log.lines().map(str::to_string).collect())
    }

    // The search for the whole-word files of `helper` runs twice, once to find its
    // definitions and once for the locals others give the name: the second is failed alone.
    fn sibling_search() -> Option<String> {
        let rig = locals_repo();
        let truth = match truth(&rig, Query::Locals) {
            Ok(truth) => truth,
            Err(why) => return Some(why),
        };
        let (_, calls) = numbered(&rig, "clean", "none");
        let word_search =
            |call: &String| call.contains(" grep ") && call.ends_with(" -w -F -e helper");
        let searches: Vec<usize> = (0..calls.len())
            .filter(|&i| word_search(&calls[i]))
            .collect();
        let Some(&second) = searches.get(1) else {
            return Some(
                "the run made one search for `helper`, so no second is forced".to_string(),
            );
        };
        let (out, struck) = numbered(&rig, "struck", &second.to_string());
        if !struck.get(second).is_some_and(word_search) {
            return Some(format!(
                "call {second} was no search for `helper`: {struck:?}"
            ));
        }
        if !out.status.success() {
            return Some(format!(
                "the failed search ended the run, so it was not the second: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        judge(&truth, &out, Check::Plain).err()
    }

    fn decode(query: Query) -> Option<String> {
        let truth = match truth(&lib_repo(CALLER), query) {
            Ok(truth) => truth,
            Err(why) => return Some(why),
        };
        let mut broken = CALLER.to_vec();
        broken.extend_from_slice(NOT_UTF8);
        judge(&truth, &lib_repo(&broken).run(query, &[]), Check::Plain).err()
    }

    // The finding of the run a row is forced by, `None` when the answer held its rule.
    pub(super) fn run(forced: &str) -> Option<String> {
        match forced {
            "-" => Some("no run forces this site".to_string()),
            "reads:lib" => reads(&lib_repo(CALLER), Query::Impact, Check::NoCompleteOnLoss),
            "reads:removed" => reads(&removed_repo(), Query::Impact, Check::Plain),
            "loss-account" => loss_account(),
            "grep:symbol" => grep_symbol(),
            "decode" => decode(Query::Impact),
            "decode:symbol" => decode(Query::Symbol),
            "siblings:symbol" => sibling_search(),
            "parameter:symbol" => reads(&parameter_repo(), Query::Parameter, Check::Plain),
            other => panic!("`{other}` is no fault run"),
        }
    }
}

#[cfg(unix)]
#[test]
fn a_forced_fault_never_leaves_a_false_claim() {
    let forced: BTreeMap<String, String> = rows(TABLE)
        .into_iter()
        .filter(|row| row[0] == "fault")
        .map(|row| (row[1].clone(), row[2].clone()))
        .collect();
    assert!(!forced.is_empty(), "no fault row in {TABLE}");
    let runs: Vec<String> = forced
        .values()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let finding: BTreeMap<String, Option<String>> =
        in_parallel(&runs, |forced| (forced.clone(), faults::run(forced)))
            .into_iter()
            .collect();
    let found: BTreeMap<String, String> = forced
        .iter()
        .filter_map(|(site, by)| {
            finding[by]
                .clone()
                .map(|finding| (format!("fault:{site}"), finding))
        })
        .collect();
    let known: BTreeMap<String, String> = known_red()
        .into_iter()
        .filter(|(name, _)| name.starts_with("fault:"))
        .collect();
    settle("a_forced_fault_never_leaves_a_false_claim", &found, &known);
}

// ---- the table itself ----

#[test]
fn the_table_is_well_formed_and_its_witnesses_exist() {
    for row in rows(TABLE) {
        match row[0].as_str() {
            "witness" => {
                assert_eq!(
                    row.len(),
                    4,
                    "a witness row is `witness | fix | case | what`: {row:?}"
                );
                let case = named(&row[2]).unwrap_or_else(|why| panic!("{why}"));
                assert!(case.path.exists(), "witness {} has no case file", row[2]);
            }
            "cap" => assert_eq!(
                row.len(),
                3,
                "a cap row is `cap | file:NAME | forced by`: {row:?}"
            ),
            "fault" => {
                assert_eq!(
                    row.len(),
                    3,
                    "a fault row is `fault | file:fn | forced by`: {row:?}"
                );
                let (file, name) = row[1]
                    .rsplit_once(':')
                    .unwrap_or_else(|| panic!("a fault site is `<file>:<fn>`: {row:?}"));
                let path = repo_root().join("crates").join(file);
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                    panic!("fault site {}: read {}: {e}", row[1], path.display())
                });
                assert!(
                    text.contains(&format!("fn {name}")),
                    "{file} declares no `fn {name}`: {row:?}"
                );
                assert!(
                    row[2] == "-" || FAULT_SCENARIOS.contains(&row[2].as_str()),
                    "fault {} is forced by `{}`, which is no run of FAULT_SCENARIOS",
                    row[1],
                    row[2]
                );
            }
            other => panic!("{TABLE}: a row of kind `{other}`: {row:?}"),
        }
    }
    let fixes: BTreeSet<String> = rows(TABLE)
        .into_iter()
        .filter(|row| row[0] == "witness")
        .map(|row| row[1].clone())
        .collect();
    for fix in [
        "TYPEALIAS",
        "NOTMODELLED",
        "CAPNOTE",
        "BIGTEST",
        "IDENTMOD",
        "READERS",
        "EXT-B",
    ] {
        assert!(fixes.contains(fix), "no witness for {fix}");
    }
}

// A reworded judge failure would turn a false claim into a miss without a word.
#[test]
fn the_miss_words_are_the_judges() {
    let judge = include_str!("common/oracle/judge.rs");
    for word in JUDGE_WORDS {
        assert!(
            judge.contains(word),
            "common/oracle/judge.rs no longer says `{word}`: update MISSES and JUDGE_WORDS"
        );
    }
}
