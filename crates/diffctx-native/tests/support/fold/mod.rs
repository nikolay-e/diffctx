// The fold sweep: an edit inside a definition is an edit of code, whatever node
// it lands in. A definition judged to be no code change has its callers folded
// away with no hedge, and four fixes repaired the same class one probe at a time:
// the characters between a string's escapes, a TypeScript decorator's argument,
// a Rust attribute, and a moved signature whose re-export was folded.
//
// For each Tier-1 language, `hosts` holds a project whose definitions carry every
// construct the grammar can place inside one, `mutate` reads the node kinds off
// the grammar and edits one token inside a node of each kind, and this module
// asks the shipped binary what it says about the edit:
//
//   the definition is listed, never left outside every definition or in
//   `layout_only`; its delta names a signature, body or decorator change; no row
//   is folded as `no-code-change`, an edit above the body folds no re-export, and
//   every declared caller or reader stays a row.
//
// Exceptions come from the grammar: an extra (a comment) is counted and left
// alone, and whitespace is no node. A cell the product gets wrong and no fix
// has landed for is in `known_red.txt` with its reason; a node kind the host
// does not hold, or that no single-token edit can reach, is in
// `unhosted/<language>.txt` (`DIFFCTX_FOLD_REWRITE=1` rewrites it).

mod hosts;
mod mutate;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use crate::support::seeds::{Lang, RANGE};
use crate::support::{diffctx, repo};
use hosts::{Host, Target, host};
use mutate::{Edit, Region, Sweep, Zone, grammar, grammar_kinds};

const REWRITE: &str = "DIFFCTX_FOLD_REWRITE";
const ALL: &str = "DIFFCTX_FOLD_ALL";
// One cell in `SAMPLE_OF` is asked of the binary unless every cell is: `ALL` set, or a
// metamorphic seed or case count (the scheduled oracle job sets both) in the environment.
const SAMPLE_OF: u64 = 2;
// The seed keeps the cells the fixes above repaired in the sample.
const SAMPLE_SEED: u64 = 1421;
const PENDING: &str = "pending-rewrite";

pub(crate) struct Report {
    // Cell to what the answer said wrong.
    pub red: BTreeMap<String, String>,
    pub green: BTreeSet<String>,
    // What the accounting of unhosted kinds found, when it is not as listed.
    pub accounting: Option<String>,
    pub inventory: String,
    // The cells left unasked, with the seed that chose them; empty when every cell was.
    pub sampled: String,
}

// FNV-1a over the seed and the cell: the same cells every run, other cells for another seed.
fn kept(seed: u64, cell: &str) -> bool {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in seed.to_le_bytes().iter().chain(cell.as_bytes()) {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    }
    (hash >> 33) % SAMPLE_OF == 0
}

// `cell  # reason` rows of the known-red list.
pub(crate) fn known_red() -> Vec<(String, String)> {
    rows(include_str!("known_red.txt"))
}

fn rows(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && *line != PENDING)
        .map(|line| match line.split_once('#') {
            Some((cell, reason)) => (cell.trim().to_string(), reason.trim().to_string()),
            None => (line.to_string(), String::new()),
        })
        .collect()
}

fn regions(host: &Host, text: &str) -> Vec<Region> {
    let find = |from: usize, what: &str| -> usize {
        from + text[from..]
            .find(what)
            .unwrap_or_else(|| panic!("{}: `{what}` is not in the host text", host.path))
    };
    host.targets
        .iter()
        .map(|target| {
            let start = find(0, target.from);
            let end = if target.until.is_empty() {
                text.len()
            } else {
                find(start, target.until)
            };
            let name = find(start, target.name);
            Region {
                label: target.name.to_string(),
                span: start..end,
                body_from: target.body_from.map_or(end, |body| find(start, body)),
                name: name..name + target.name.len(),
            }
        })
        .collect()
}

fn ask(dir: &Path) -> Result<Value, String> {
    let out = diffctx()
        .current_dir(dir)
        .arg(".")
        .args(["--diff", RANGE, "--mode", "impact", "-f", "json", "-q"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("DIFFCTX_NO_MARKER", "1")
        .output()
        .map_err(|e| format!("spawn diffctx: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "exit {:?}: {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("not JSON: {e}"))
}

fn last_segment(symbol: &Value) -> &str {
    symbol
        .as_str()
        .and_then(|s| s.rsplit(['.', ':']).next())
        .unwrap_or("")
}

fn array(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

// What the answer says about one edit.
fn judge(host: &Host, target: &Target, zone: Zone, doc: &Value) -> Result<(), String> {
    let listed = array(&doc["definitions"])
        .find(|d| d["path"] == host.path && last_segment(&d["symbol"]) == target.name);
    let Some(definition) = listed else {
        let unlisted: Vec<&str> = doc["unlisted"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, group)| {
                array(&group["items"]).any(|i| last_segment(&i["symbol"]) == target.name)
            })
            .map(|(key, _)| key.as_str())
            .collect();
        let others: Vec<&str> = array(&doc["definitions"])
            .filter_map(|d| d["symbol"].as_str())
            .collect();
        return Err(if unlisted.is_empty() {
            format!("not a listed definition (listed: {others:?})")
        } else {
            format!("left out as {unlisted:?} (listed: {others:?})")
        });
    };
    if definition["change"]["kind"] == "removed" {
        return Err("read as removed".to_string());
    }
    let delta = &definition["change"]["delta"];
    if !["signature", "body", "decorators"]
        .iter()
        .any(|part| delta[*part] == true)
    {
        return Err(format!("the edit reads as no code change (delta {delta})"));
    }
    for fold in array(&definition["folded"]) {
        let rule = fold["rule"].as_str().unwrap_or("");
        if rule == "no-code-change" || (zone == Zone::Head && rule != "untyped-receiver") {
            return Err(format!(
                "{zone:?} edit folds {} as {rule} (delta {delta})",
                fold["kind"]
            ));
        }
    }
    for (path, symbol) in target.callers {
        let named =
            array(&definition["rows"]).any(|r| r["path"] == *path && r["symbol"] == *symbol);
        if !named {
            return Err(format!("caller {path}::{symbol} is no row of the answer"));
        }
    }
    Ok(())
}

fn evaluate(host: &Host, edit: &Edit) -> Result<(), String> {
    let tmp = repo(host.files, &[(host.path, edit.text.as_str())]);
    let doc = ask(tmp.path())?;
    judge(host, &host.targets[edit.region], edit.zone, &doc)
}

pub(crate) fn run(lang: Lang) -> Report {
    let host = host(lang);
    let language = grammar(lang);
    let text = host
        .files
        .iter()
        .find(|(path, _)| *path == host.path)
        .map(|(_, text)| *text)
        .expect("the host holds its own file");
    let regions = regions(host, text);
    let found = mutate::sweep(&language, text, &regions);
    let mut verdicts: BTreeMap<(usize, usize, String), Result<(), String>> = BTreeMap::new();
    let mut red = BTreeMap::new();
    let mut green = BTreeSet::new();
    let every = std::env::var_os(ALL).is_some() || !crate::settings().default;
    let mut left = 0;
    for edit in &found.edits {
        let cell = format!(
            "{}/{}/{}",
            lang.label(),
            regions[edit.region].label,
            edit.kind
        );
        if !every && !kept(SAMPLE_SEED, &cell) {
            left += 1;
            continue;
        }
        let (at, length, inserted) = edit.key();
        let verdict = verdicts
            .entry((at, length, inserted.to_string()))
            .or_insert_with(|| evaluate(host, edit));
        match verdict {
            Ok(()) => {
                green.insert(cell);
            }
            Err(why) => {
                red.insert(
                    cell,
                    format!(
                        "{why}; `{}` became `{}` at byte {at}",
                        edit.removed, edit.inserted
                    ),
                );
            }
        }
    }
    let accounting = unhosted(lang, &grammar_kinds(&language), &found, &regions);
    let inventory = format!(
        "{}: {} cells ({} edits asked), {} extras {:?}, {} unmutable, {} hosted kinds of {}",
        lang.label(),
        found.edits.len(),
        verdicts.len(),
        found.extras.len(),
        found
            .extras
            .iter()
            .map(|(_, k)| k.as_str())
            .collect::<BTreeSet<_>>(),
        found.unmutable.len(),
        found.hosted.len(),
        grammar_kinds(&language).len()
    );
    let sampled = if left == 0 {
        String::new()
    } else {
        format!(
            "{left} of {} cells were not asked (one in {SAMPLE_OF} is, chosen by seed {SAMPLE_SEED}); \
             {ALL}=1 asks every cell",
            found.edits.len()
        )
    };
    Report {
        red,
        green,
        accounting,
        inventory,
        sampled,
    }
}

fn listed_file(lang: Lang) -> (&'static str, &'static str) {
    match lang {
        Lang::Python => ("python.txt", include_str!("unhosted/python.txt")),
        Lang::TypeScript => ("typescript.txt", include_str!("unhosted/typescript.txt")),
        Lang::Rust => ("rust.txt", include_str!("unhosted/rust.txt")),
        Lang::Kotlin => ("kotlin.txt", include_str!("unhosted/kotlin.txt")),
    }
}

// The kinds the host does not hold and the ones no single-token edit reaches,
// against the language's list, both ways. `None`: as listed.
fn unhosted(
    lang: Lang,
    all: &BTreeSet<String>,
    found: &Sweep,
    regions: &[Region],
) -> Option<String> {
    let mut computed: BTreeSet<String> = all.difference(&found.hosted).cloned().collect();
    computed.extend(
        found
            .unmutable
            .iter()
            .map(|(region, kind)| format!("{}/{kind}", regions[*region].label)),
    );
    let (name, text) = listed_file(lang);
    let old = rows(text);
    let reasons: BTreeMap<&str, &str> = old
        .iter()
        .map(|(row, reason)| (row.as_str(), reason.as_str()))
        .collect();
    let mut listing = String::from(
        "# Node kinds the fold sweep does not edit: one row per kind, `<kind>` for a kind the host\n\
         # holds no node of and `<definition>/<kind>` for a kind no single-token edit can reach\n\
         # without changing the tree's shape. A row is read, then given its reason.\n",
    );
    for row in &computed {
        let reason = reasons
            .get(row.as_str())
            .copied()
            .filter(|r| !r.is_empty())
            .unwrap_or(if row.contains('/') {
                "unmutable: no single-token edit keeps the tree's shape"
            } else {
                "unhosted: the host holds no node of this kind"
            });
        listing.push_str(&format!("{row}  # {reason}\n"));
    }
    if std::env::var_os(REWRITE).is_some() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/fold/unhosted")
            .join(name);
        std::fs::write(&path, listing).expect("write the unhosted list");
        return None;
    }
    if text.lines().any(|line| line.trim() == PENDING) {
        return Some(format!(
            "unhosted/{name} is pending: {} kinds unhosted or unmutable. Its content, \
             for the file in place of `{PENDING}` (or {REWRITE}=1 writes it):\n{listing}",
            computed.len()
        ));
    }
    let listed: BTreeSet<String> = old.into_iter().map(|(row, _)| row).collect();
    let missing: Vec<&String> = computed.difference(&listed).collect();
    let stale: Vec<&String> = listed.difference(&computed).collect();
    (!missing.is_empty() || !stale.is_empty()).then(|| {
        format!(
            "unhosted/{name} and the grammar disagree ({REWRITE}=1 rewrites it).\n\
             not listed, yet unhosted or unmutable: {missing:?}\n\
             listed, yet hosted and edited: {stale:?}"
        )
    })
}
