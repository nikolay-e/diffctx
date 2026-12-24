// The two class-level properties of class_completeness.rs, over every case of
// the impact and symbol corpus. Each case's repository is the seed; its own
// expectations are not read except to find the subject (the changed
// definition and the files that call it).
//
// A  The subject's name is written into one more file. As a use the engine may
//    not read (`foo(x)` in an unchanged or a changed file with an unknown
//    extension, a string literal in a call of a parsed file) the answer names
//    the file or stays partial. As no use (a markdown file, a comment in the
//    definition's own file after the definition) the answer discloses what
//    the run without the insertion discloses. Class `H` is the second kind
//    of finding, a hedge over a spelling that is no use.
//
//   The regions a parsed file hides are written the same way, as a use: the
//   body of a macro, the text after a parse error, a word in command position
//   (a script, a Makefile, a CI step) and the text of a template. The answer
//   names the file, stays partial, or is the false absence.
//
// B  The files that call the subject are stripped of their imports, of their
//    type annotations and of their package clause, one transformation at a
//    time and then all three. The answer may weaken to a candidate or a gap,
//    never to a complete answer that names no caller.
//
// There is no resolver-off switch in the binary to drive instead: the
// transformations are spelling changes by file extension (support/classes.rs).
//
// Knobs:
//   DIFFCTX_CLASS_FILTER  only the cases whose name contains the text
//   DIFFCTX_CLASS_EVERY   every n-th case of a language, to sample
//   DIFFCTX_CLASS_SHARD   K/N: part K of N, the cases whose name hashes there;
//                         the parts together are the corpus, and each still
//                         fails on a listed variant of its own cases that passes
//   DIFFCTX_CLASS_REPORT  append every failing row to this file
//   DIFFCTX_CLASS_SITE    A only: run only the regions a parsed file hides
//                         (macro body, after a parse error, command position,
//                         template text) whose label contains the text
//   DIFFCTX_CLASS_ACCOUNT append, per region and language, how many runs the
//                         insertion made, named, hedged and called absent, and
//                         how many hedges were there without the name: one
//                         more run per hedge, made only for this account
//
// Rows read `class family case variant query complete_empty excerpt`, with
// the family being the case's language directory. Class `E` is a run that
// failed before it could be judged. No run is decided by a clock.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Output;

use rayon::prelude::*;
use serde_json::Value;
use tempfile::TempDir;
use walkdir::WalkDir;

#[path = "support/accounting.rs"]
mod accounting;
#[path = "support/fact_keys.rs"]
mod fact_keys;
#[path = "common/oracle/mod.rs"]
mod oracle;
mod support;

use oracle::case::{Case, Mode, Repo, parse};
use oracle::model::{Kind, Node};
use support::classes::{
    Finding, Shape, Stripped, SubjectKind, TRANSFORMS, comment_of, complete_empty,
    complete_empty_for, conclude, excerpt, extension, hands_on_only, in_shard, lists, literal_call,
    mention, proof_missing, regions, route_gone, strip_everything, strip_imports, subject_kind,
    unmoved_by_no_use,
};
use support::{diffctx_unclocked, git, init_repo};

fn cases_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root")
        .join("tests")
        .join("cases")
}

struct Loaded {
    name: String,
    case: Case,
}

fn knob(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

// The cases of one language directory, in path order, as the corpus names
// them. A file that does not read or parse stops the sweep: a case dropped here
// would be a case no property ever judged.
fn load(language: &str) -> Vec<Loaded> {
    let filter = knob("DIFFCTX_CLASS_FILTER");
    let every: usize = knob("DIFFCTX_CLASS_EVERY")
        .map_or(1, |v| v.parse().expect("DIFFCTX_CLASS_EVERY is a number"));
    let mut loaded = Vec::new();
    for mode in [Mode::Impact, Mode::Symbol] {
        let dir = cases_root().join(mode.name()).join(language);
        if !dir.exists() {
            continue;
        }
        let mut paths: Vec<PathBuf> = WalkDir::new(&dir)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .map(walkdir::DirEntry::into_path)
            .filter(|p| p.extension().is_some_and(|x| x == "yaml" || x == "yml"))
            .collect();
        paths.sort();
        for path in paths {
            let rel = path.strip_prefix(&dir).unwrap_or(&path).with_extension("");
            let name = format!("{}/{language}/{}", mode.name(), rel.display());
            if filter.as_ref().is_some_and(|f| !name.contains(f.as_str())) || !in_shard(&name) {
                continue;
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let raw = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{name}: cannot read the case: {e}"));
            let case = parse(&raw, stem, mode)
                .unwrap_or_else(|e| panic!("{name}: the case does not parse: {e}"));
            loaded.push(Loaded { name, case });
        }
    }
    loaded
        .into_iter()
        .enumerate()
        .filter(|(at, _)| at % every == 0)
        .map(|(_, case)| case)
        .collect()
}

// ---- the subject of a case ----

struct Subject {
    // The bare name of the changed definition.
    name: String,
    // What owns it, where the case names it as `Owner.name`.
    owner: Option<String>,
    // The file that defines it, where the case says so.
    definition: Option<String>,
    // Every file the case expects a definition of the name in.
    declaring: Vec<String>,
    // The files that call it.
    callers: Vec<String>,
    kind: SubjectKind,
}

fn has_file(repo: &Repo, path: &str) -> bool {
    repo.initial_files.contains_key(path)
        || repo.changed_files.contains_key(path)
        || repo.untracked_files.contains_key(path)
}

fn bare(symbol: &str) -> Option<String> {
    let name = symbol.rsplit(['.', ':']).next()?;
    let identifier = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        && !name.starts_with(|c: char| c.is_ascii_digit());
    identifier.then(|| name.to_string())
}

fn subject(case: &Case) -> Option<Subject> {
    let repo = &case.repo;
    let expect = &case.expect;
    let mut targets: Vec<Node> = Vec::new();
    targets.extend(
        expect
            .changed
            .iter()
            .flatten()
            .map(|text| Node::parse(text)),
    );
    targets.extend(expect.relations.iter().map(|r| Node::parse(&r.to)));
    targets.extend(expect.callers.keys().map(|t| Node::target(t)));
    if let Some(query) = &case.query.symbol {
        targets.push(match query.split_once(':') {
            Some((path, symbol)) => Node::new(path, Some(symbol)),
            None => Node::new("", Some(query)),
        });
    }
    let target = targets.into_iter().find(|n| n.symbol.is_some())?;
    let name = bare(target.symbol.as_deref()?)?;
    let owner = target
        .symbol
        .as_deref()
        .and_then(|symbol| {
            symbol
                .rsplit(['.', ':'])
                .filter(|part| !part.is_empty())
                .nth(1)
        })
        .and_then(bare);
    let definition = if has_file(repo, &target.path) {
        Some(target.path)
    } else {
        // The file of the change that spells the name.
        repo.changed_files
            .iter()
            .find(|(_, text)| text.contains(&name))
            .map(|(path, _)| path.clone())
    };
    let mut callers: Vec<String> = expect
        .relations
        .iter()
        .filter(|r| r.kind != Kind::TestsReach)
        .map(|r| Node::parse(&r.from).path)
        .chain(
            expect
                .callers
                .values()
                .flatten()
                .map(|from| Node::parse(from).path),
        )
        .filter(|path| has_file(repo, path))
        .collect();
    callers.sort();
    callers.dedup();
    // A deleted module is the home of what it declared.
    let home = definition.clone().or_else(|| {
        repo.deleted_files
            .iter()
            .find(|path| {
                repo.initial_files
                    .get(*path)
                    .is_some_and(|text| text.contains(&name))
            })
            .cloned()
    });
    // The kind is read from the text that declares the subject: a removed one is
    // declared only before the change.
    let removed = expect
        .removed
        .iter()
        .flatten()
        .any(|text| Node::target(text).symbol.as_deref().and_then(bare) == Some(name.clone()));
    let kind = home
        .as_deref()
        .and_then(|path| {
            let (after, before) = (repo.changed_files.get(path), repo.initial_files.get(path));
            let text = if removed {
                before.or(after)
            } else {
                after.or(before)
            }?;
            Some(subject_kind(path, text, &name))
        })
        .unwrap_or(SubjectKind::Reachable);
    let declaring = definition
        .iter()
        .cloned()
        .chain(
            expect
                .definitions
                .iter()
                .flatten()
                .map(|text| Node::parse(text).path),
        )
        .collect();
    Some(Subject {
        name,
        owner,
        definition,
        declaring,
        callers,
        kind,
    })
}

// ---- running a variant ----

struct Planted {
    tmp: TempDir,
    mode: Mode,
    base: String,
    worktree: bool,
}

fn write_files(root: &Path, files: &BTreeMap<String, String>) {
    for (rel, content) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(path, content).expect("write");
    }
}

fn head(root: &Path) -> String {
    let out = support::scrubbed_sh(root, "git rev-parse HEAD")
        .output()
        .expect("git");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn materialise(mode: Mode, spec: &Repo) -> Planted {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).expect("mkdir");
    init_repo(&root);
    git(&root, &["config", "commit.gpgsign", "false"]);
    write_files(&root, &spec.initial_files);
    git(&root, &["add", "-A"]);
    git(
        &root,
        &["commit", "--quiet", "-m", "Initial commit", "--allow-empty"],
    );
    let base = head(&root);
    let changes = !spec.changed_files.is_empty()
        || !spec.deleted_files.is_empty()
        || !spec.renamed_files.is_empty();
    if changes || mode == Mode::Impact {
        for (from, to) in &spec.renamed_files {
            let dst = root.join(to);
            std::fs::create_dir_all(dst.parent().expect("a parent")).expect("mkdir");
            std::fs::rename(root.join(from), &dst).expect("rename");
        }
        write_files(&root, &spec.changed_files);
        for rel in &spec.deleted_files {
            std::fs::remove_file(root.join(rel)).expect("delete");
        }
        if !spec.worktree {
            git(&root, &["add", "-A"]);
            git(
                &root,
                &[
                    "commit",
                    "--quiet",
                    "-m",
                    &spec.commit_message,
                    "--allow-empty",
                ],
            );
        }
    }
    write_files(&root, &spec.untracked_files);
    Planted {
        tmp,
        mode,
        base,
        worktree: spec.worktree,
    }
}

// The binary's JSON answer; None where a `--symbol` lookup names a symbol
// nothing defines.
fn ask(planted: &Planted, case: &Case) -> Result<Option<Value>, String> {
    let mut args: Vec<String> = Vec::new();
    match planted.mode {
        Mode::Impact => {
            let range = if planted.worktree {
                "HEAD".to_string()
            } else {
                format!("{}..HEAD", planted.base)
            };
            args.extend(["--diff".into(), range, "--mode".into(), "impact".into()]);
        }
        Mode::Symbol => {
            args.extend([
                "--symbol".into(),
                case.query.symbol.clone().unwrap_or_default(),
            ]);
        }
    }
    args.extend(["-f".into(), "json".into(), "-q".into(), "--unfold".into()]);
    // A cap that sheds rows would hide a listing the property reads.
    let mut own = case.query.args.iter();
    while let Some(arg) = own.next() {
        if arg == "--budget" {
            own.next();
        } else {
            args.push(arg.clone());
        }
    }
    args.extend(["--budget".into(), "1000000".into()]);
    let output: Output = diffctx_unclocked()
        .current_dir(planted.tmp.path().join("repo"))
        .args(&args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("DIFFCTX_NO_MARKER", "1")
        .env("DIFFCTX_CACHE_DIR", planted.tmp.path().join("cache"))
        .envs(&case.query.env)
        .output()
        .map_err(|e| format!("spawn: {e}"))?;
    if output.status.success() {
        return serde_json::from_slice(&output.stdout)
            .map(Some)
            .map_err(|e| format!("not JSON: {e}"));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if planted.mode == Mode::Symbol && stderr.contains("no definition of") {
        return Ok(None);
    }
    Err(format!(
        "exit {:?}: {}",
        output.status.code(),
        stderr.trim()
    ))
}

fn language_of(name: &str) -> String {
    name.split('/').nth(1).unwrap_or("").to_string()
}

fn finding(class: char, loaded: &Loaded, variant: &str, doc: &Value) -> Finding {
    Finding {
        class,
        family: language_of(&loaded.name),
        case: loaded.name.clone(),
        variant: variant.to_string(),
        query: loaded.case.mode.name().to_string(),
        complete_empty: complete_empty(doc),
        excerpt: excerpt(doc),
    }
}

fn error(class: char, loaded: &Loaded, variant: &str, why: &str) -> Finding {
    Finding {
        class: if class == 'B' { 'F' } else { 'E' },
        family: language_of(&loaded.name),
        case: loaded.name.clone(),
        variant: variant.to_string(),
        query: loaded.case.mode.name().to_string(),
        complete_empty: false,
        excerpt: why.chars().take(300).collect(),
    }
}

// ---- A ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Spelling {
    // The name may be a use: the answer may not call it complete and empty.
    Use,
    // The name as a string literal, which may read the subject by name.
    Name,
    // The name is a comment or prose: the answer does not move.
    NoUse,
}

// A word nobody defines or calls, spelled in place of the subject's name in the
// run that a no-use variant is compared with: the file is as new there as in
// the variant, so what differs is the name alone.
const NEUTRAL: &str = "zzneutral";

// The variants of one case that spell `name`: the label, whether it is a use,
// the repository, the file that holds the spelling and, for a region a parsed
// file hides, its site.
type Variant = (&'static str, Spelling, Repo, String, Option<&'static str>);

fn spellings(loaded: &Loaded, subject: &Subject, name: &str) -> Vec<Variant> {
    let line = |path: &str| mention(path, name);
    let mut variants: Vec<Variant> = Vec::new();
    let mut elsewhere = |label, spelling, extra: &str, text: String, changed: bool| {
        let mut repo = loaded.case.repo.clone();
        let files = if changed {
            &mut repo.changed_files
        } else {
            &mut repo.initial_files
        };
        files.insert(extra.to_string(), text);
        variants.push((label, spelling, repo, extra.to_string(), None));
    };
    elsewhere(
        "unchanged .xyz",
        Spelling::Use,
        "zz_class/notes.xyz",
        line("zz_class/notes.xyz"),
        false,
    );
    elsewhere(
        "changed .xyz",
        Spelling::Use,
        "zz_class/changed.xyz",
        line("zz_class/changed.xyz"),
        true,
    );
    elsewhere(
        "unchanged .md",
        Spelling::NoUse,
        "zz_class/notes.md",
        line("zz_class/notes.md"),
        false,
    );
    if let Some(own) = &subject.definition {
        let literal = format!("zz_class/literal.{}", extension(own));
        if let Some(text) = literal_call(&literal, name) {
            elsewhere(
                "unchanged, string literal in a call",
                Spelling::Name,
                &literal,
                text,
                false,
            );
        }
        let untouched = !loaded.case.repo.deleted_files.contains(own)
            && !loaded.case.repo.renamed_files.contains_key(own);
        if comment_of(own).is_some() && untouched && extension(own) != "php" {
            let mut repo = loaded.case.repo.clone();
            let mut wrote = false;
            for files in [&mut repo.initial_files, &mut repo.changed_files] {
                if let Some(text) = files.get_mut(own) {
                    text.push_str(&line(own));
                    wrote = true;
                }
            }
            if wrote {
                variants.push((
                    "definition's file, after",
                    Spelling::NoUse,
                    repo,
                    own.clone(),
                    None,
                ));
            }
        }
    }
    for region in regions(subject.definition.as_deref(), name, subject.kind) {
        let mut repo = loaded.case.repo.clone();
        repo.initial_files.insert(region.path.clone(), region.text);
        variants.push((
            region.label,
            Spelling::Use,
            repo,
            region.path,
            Some(region.site),
        ));
    }
    variants
}

// What the insertions of one region made of the answers, in one language.
#[derive(Default)]
struct Tally {
    inserted: usize,
    // The answer lists the inserted file.
    named: usize,
    // The answer names no such file and is no complete "nobody uses it": it
    // stays partial. `unmoved` of them were as partial without the name.
    hedged: usize,
    unmoved: usize,
    // A complete answer that nobody uses the subject: the finding.
    absent: usize,
    // The same answer for a spelling the subject's kind makes no use.
    excused: usize,
    errored: usize,
    unanswered: usize,
}

type Tallies = BTreeMap<(&'static str, &'static str), Tally>;

// What the variants of one case, or of a language's cases in order, came to.
#[derive(Default)]
struct Part {
    findings: Vec<Finding>,
    tallies: Tallies,
    // The variants the subject's kind or a route that is gone excuses.
    excused: Vec<String>,
    checked: usize,
}

impl Part {
    fn join(mut self, next: Self) -> Self {
        self.findings.extend(next.findings);
        self.excused.extend(next.excused);
        self.checked += next.checked;
        for (region, more) in next.tallies {
            let Tally {
                inserted,
                named,
                hedged,
                unmoved,
                absent,
                excused,
                errored,
                unanswered,
            } = more;
            let sum = self.tallies.entry(region).or_default();
            sum.inserted += inserted;
            sum.named += named;
            sum.hedged += hedged;
            sum.unmoved += unmoved;
            sum.absent += absent;
            sum.excused += excused;
            sum.errored += errored;
            sum.unanswered += unanswered;
        }
        self
    }
}

// Every case of a language at once: each has a repository and a process of its own.
fn over(language: &str, each: impl Fn(&Loaded, &mut Part) + Sync) -> Part {
    let parts: Vec<Part> = load(language)
        .par_iter()
        .map(|loaded| {
            let mut part = Part::default();
            each(loaded, &mut part);
            part
        })
        .collect();
    parts.into_iter().fold(Part::default(), Part::join)
}

fn append_account(lines: &[String]) {
    let Some(path) = knob("DIFFCTX_CLASS_ACCOUNT") else {
        return;
    };
    support::append_lines(path, lines);
}

fn account(test: &str, tallies: &Tallies) {
    let rows: Vec<String> = tallies
        .iter()
        .map(|((site, label), t)| {
            format!(
                "{test}\t{site}\t{label}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                t.inserted,
                t.named,
                t.hedged,
                t.unmoved,
                t.absent,
                t.errored,
                t.unanswered,
                t.excused
            )
        })
        .collect();
    append_account(&rows);
}

fn enumeration(language: &str) {
    let only_sites = knob("DIFFCTX_CLASS_SITE");
    let accounting = knob("DIFFCTX_CLASS_ACCOUNT").is_some();
    let part = over(language, |loaded, part| {
        let Some(subject) = subject(&loaded.case) else {
            return;
        };
        let variants = spellings(loaded, &subject, &subject.name);
        let neutral = spellings(loaded, &subject, NEUTRAL);
        for ((label, spelling, repo, path, site), (_, _, neutral_repo, _, _)) in
            variants.into_iter().zip(neutral)
        {
            if let Some(only) = &only_sites
                && !(site.is_some() && label.contains(only.as_str()))
            {
                continue;
            }
            let planted = materialise(loaded.case.mode, &repo);
            part.checked += 1;
            let tally = site.map(|site| part.tallies.entry((site, label)).or_default());
            let doc = match ask(&planted, &loaded.case) {
                Err(why) => {
                    if let Some(tally) = tally {
                        tally.inserted += 1;
                        tally.errored += 1;
                    }
                    part.findings.push(error('A', loaded, label, &why));
                    continue;
                }
                Ok(None) => {
                    if let Some(tally) = tally {
                        tally.unanswered += 1;
                    }
                    continue;
                }
                Ok(Some(doc)) => doc,
            };
            if spelling != Spelling::NoUse {
                let named = lists(&doc, &path);
                let absent =
                    !named && complete_empty_for(&doc, &subject.name, subject.owner.as_deref());
                let shape = match (site, spelling) {
                    (Some(_), _) => Shape::Region,
                    (None, Spelling::Name) => Shape::Name,
                    (None, _) => Shape::Call,
                };
                let excused = absent && subject.kind.excuses(shape);
                let tally = match (tally, excused) {
                    (Some(tally), _) => Some(tally),
                    (None, true) => Some(
                        part.tallies
                            .entry(("not a use, by kind", label))
                            .or_default(),
                    ),
                    (None, false) => None,
                };
                if let Some(tally) = tally {
                    tally.inserted += 1;
                    if named {
                        tally.named += 1;
                    } else if excused {
                        tally.excused += 1;
                    } else if absent {
                        tally.absent += 1;
                    } else {
                        tally.hedged += 1;
                        // `unmoved` is read by the account alone: without it the
                        // second run would decide nothing.
                        if accounting {
                            let neutral = materialise(loaded.case.mode, &neutral_repo);
                            if matches!(
                                ask(&neutral, &loaded.case),
                                Ok(Some(baseline)) if unmoved_by_no_use(&doc, &baseline)
                            ) {
                                tally.unmoved += 1;
                            }
                        }
                    }
                }
                if excused {
                    part.excused.push(format!(
                        "by kind\tcorpus A/{language}\t{}\t{label}\t{:?}\t{}",
                        loaded.name, subject.kind, subject.name
                    ));
                } else if absent {
                    part.findings.push(finding('A', loaded, label, &doc));
                }
                continue;
            }
            let neutral = materialise(loaded.case.mode, &neutral_repo);
            match ask(&neutral, &loaded.case) {
                Ok(Some(baseline)) if !unmoved_by_no_use(&doc, &baseline) => {
                    part.findings.push(finding('H', loaded, label, &doc));
                }
                Err(why) => part.findings.push(error('A', loaded, label, &why)),
                _ => {}
            }
        }
    });
    account(&format!("corpus A/{language}"), &part.tallies);
    append_account(&part.excused);
    conclude(
        &format!("corpus A/{language}"),
        part.checked,
        &part.findings,
    );
}

// ---- B ----

// The name the change took away was reached by an import and by nothing else, and the
// stripped caller has none: it was no caller at the base either.
fn only_imported(repo: &Repo, held: &Stripped) -> Option<&'static str> {
    let definition = held.definition?;
    let import = strip_imports(held.path, held.original)?;
    let spelled = |text: &str| text.matches(held.name).count();
    if !held.imports_removed || spelled(&import) == spelled(held.original) {
        return None;
    }
    if repo.deleted_files.iter().any(|file| file == definition) {
        return Some("the definition's module is deleted and the caller imports it no more");
    }
    let base = repo.initial_files.get(definition)?;
    hands_on_only(base, held.name)
        .then_some("the file only handed the name on and the caller imports it no more")
}

fn proof(language: &str) {
    let mut part = over(language, |loaded, part| {
        let Some(subject) = subject(&loaded.case) else {
            return;
        };
        if subject.callers.is_empty() {
            return;
        }
        let mut variants: Vec<(&str, fn(&str, &str) -> Option<String>)> = TRANSFORMS.to_vec();
        variants.push(("strip_everything", strip_everything));
        for (label, transform) in variants {
            let mut repo = loaded.case.repo.clone();
            let mut touched = false;
            let mut gone: BTreeMap<&str, &str> = BTreeMap::new();
            let imports_removed = label == "strip_imports" || label == "strip_everything";
            let read = |path: &str| {
                let files = &loaded.case.repo;
                files
                    .changed_files
                    .get(path)
                    .or_else(|| files.initial_files.get(path))
                    .or_else(|| files.untracked_files.get(path))
                    .cloned()
            };
            for caller in &subject.callers {
                for files in [
                    &mut repo.initial_files,
                    &mut repo.changed_files,
                    &mut repo.untracked_files,
                ] {
                    let Some(text) = files.get(caller) else {
                        continue;
                    };
                    let Some(stripped) = transform(caller, text) else {
                        continue;
                    };
                    // A caller that no longer spells the subject proves
                    // nothing.
                    if !stripped.contains(&subject.name) {
                        continue;
                    }
                    let held = Stripped {
                        path: caller,
                        original: text,
                        stripped: &stripped,
                        name: &subject.name,
                        definition: subject.definition.as_deref(),
                        declares: subject.declaring.contains(caller),
                        imports_removed,
                    };
                    let why = route_gone(&held, &read);
                    if let Some(why) = why.or_else(|| only_imported(&loaded.case.repo, &held)) {
                        gone.insert(caller, why);
                    }
                    files.insert(caller.clone(), stripped);
                    touched = true;
                }
            }
            if !touched {
                continue;
            }
            let planted = materialise(loaded.case.mode, &repo);
            part.checked += 1;
            match ask(&planted, &loaded.case) {
                Err(why) => part.findings.push(error('B', loaded, label, &why)),
                Ok(None) => {}
                Ok(Some(doc)) => {
                    let names_none = subject
                        .callers
                        .iter()
                        .all(|caller| proof_missing(&doc, caller));
                    if names_none
                        && subject
                            .callers
                            .iter()
                            .all(|c| gone.contains_key(c.as_str()))
                    {
                        part.excused.push(format!(
                            "by kind\tcorpus B/{language}\t{}\t{label}\t{}",
                            loaded.name,
                            gone.values()
                                .copied()
                                .collect::<BTreeSet<_>>()
                                .into_iter()
                                .collect::<Vec<_>>()
                                .join("; ")
                        ));
                    } else if names_none {
                        part.findings.push(finding('B', loaded, label, &doc));
                    }
                }
            }
        }
    });
    part.excused.sort();
    part.excused.dedup();
    append_account(&part.excused);
    conclude(
        &format!("corpus B/{language}"),
        part.checked,
        &part.findings,
    );
}

macro_rules! per_language {
    ($($name:ident),* $(,)?) => {
        const SWEPT: &[&str] = &[$(stringify!($name)),*];
        mod a_enumeration {
            use super::*;
            $(#[test] fn $name() { enumeration(stringify!($name)); })*
        }
        mod b_proof {
            use super::*;
            $(#[test] fn $name() { proof(stringify!($name)); })*
        }
    };
}

per_language! {
    python, typescript, rust, kotlin, java, php, c, cpp, swift, go, shell, config, terraform,
    dockerfile, web, sql, other,
}

// The language directories the macro names are the directories the corpus has.
#[test]
fn every_corpus_directory_is_swept() {
    let mut on_disk: Vec<String> = Vec::new();
    for mode in [Mode::Impact, Mode::Symbol] {
        let Ok(entries) = std::fs::read_dir(cases_root().join(mode.name())) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            if entry.path().is_dir() {
                on_disk.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    on_disk.sort();
    on_disk.dedup();
    for dir in on_disk {
        assert!(SWEPT.contains(&dir.as_str()), "{dir} is not swept");
    }
    for language in oracle::LANGUAGES {
        assert!(SWEPT.contains(language), "{language} is not swept");
    }
    for swept in SWEPT {
        assert!(
            oracle::LANGUAGES.contains(swept),
            "{swept} is swept but is not a corpus language"
        );
    }
}
