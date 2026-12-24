// The two class-level properties every impact and symbol answer holds, each
// a class of false absence or false hedge black-box testing found:
//
//   A  enumeration, two-sided. The subject's name written into a file of the
//      snapshot is either a spelling the engine cannot read as a use or a
//      comment and a document:
//      - A-use: `foo(x)` in an unread file (unknown extension, none) and the
//        name as a string literal in a call of a parsed file. The answer
//        names that file or stays partial; a complete answer that nobody
//        uses the subject is a false absence.
//      - A-no-use: the name in a comment of a parsed file (the family's own
//        suffix, the definition's own file) or in documentation. The
//        answer's disclosure equals that of the run with a word nobody uses
//        in the name's place: a hedge over a comment breaks "no confident
//        and right answer becomes a hedge".
//   B  proof before not-ours: a caller that really calls the subject, stripped
//      of its imports, its type annotations or its package clause, may weaken
//      to a candidate or a gap, never to a complete answer that names nobody.
//
// Two things are not findings because they are not a use. A subject no other
// file can name (a local of a function or block) or whose value cannot be called
// (a string, number, boolean or null) is not used by a call spelling, and a
// stripped caller that no longer holds any route to the subject (its only
// import, a binding that replaced it, an alias it declared, a project boundary
// it crossed) is not a caller. Both are judged by kind: the run still happens
// and DIFFCTX_CLASS_ACCOUNT lists each one.
//
// This file holds what the synthetic suite (class_completeness.rs) and the
// corpus suite (class_completeness_corpus.rs) share: the verdicts, the text
// of an insertion and the three transformations of a caller. A transformation
// is a spelling change by file extension, never a parse: where it breaks the
// file, the answer owns up to a parse loss and the property holds.

use std::collections::BTreeSet;
use std::path::Path;

use regex::Regex;
use serde_json::{Value, json};

use super::families::{discloses, says_empty};

// ---- verdicts ----

// Sections that list what changed or describe the run, which name a file
// without saying anything about a use of the subject in it.
const LISTINGS: [&str; 5] = ["inventory", "range", "name", "schema", "provenance"];

// What a row of `definitions` says about the definition itself.
const OWN: [&str; 5] = ["path", "symbol", "lines", "kind", "change"];

fn names(value: &Value, path: &str) -> bool {
    match value {
        Value::String(text) => text == path || text.starts_with(&format!("{path}::")),
        Value::Array(items) => items.iter().any(|item| names(item, path)),
        Value::Object(map) => map.iter().any(|(key, item)| match key.as_str() {
            listed if LISTINGS.contains(&listed) => false,
            "definitions" => item.as_array().into_iter().flatten().any(|row| {
                row.as_object().is_some_and(|fields| {
                    fields
                        .iter()
                        .any(|(field, held)| !OWN.contains(&field.as_str()) && names(held, path))
                })
            }),
            _ => names(item, path),
        }),
        _ => false,
    }
}

// The answer lists `path` as a use, a candidate or a mention, or names it as
// a loss or an unread file: anywhere but the lists of changed files.
pub(crate) fn lists(doc: &Value, path: &str) -> bool {
    names(doc, path)
}

// A-use: the inserted file is listed, or the answer is not a complete
// statement that nobody uses the subject.
pub(crate) fn use_is_enumerated(doc: &Value, path: &str) -> bool {
    lists(doc, path) || !complete_empty(doc)
}

// What an answer discloses about its own reach: the coverage, the gaps and
// the files it names as unread, per definition and overall. Nothing in it
// lists what changed, so a changed file that only adds a comment leaves it
// alone.
pub(crate) fn disclosure(doc: &Value) -> Value {
    let definitions: Vec<Value> = doc["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            json!({
                "symbol": d["symbol"],
                "coverage": d["coverage"],
                "gaps": d["gaps"],
                "missed_in": d["missed_in"],
            })
        })
        .collect();
    json!({
        "empty": doc["empty"],
        "coverage": doc["coverage"],
        "spelled": doc["spelled"],
        "unlisted": doc["unlisted"],
        "definitions": definitions,
    })
}

// A-no-use: the answer discloses what the run with the neutral word did.
pub(crate) fn unmoved_by_no_use(doc: &Value, baseline: &Value) -> bool {
    disclosure(doc) == disclosure(baseline)
}

fn filled(value: &Value) -> bool {
    value.as_array().is_some_and(|rows| !rows.is_empty())
}

// A definition whose search was whole and found nothing: no caller, no gap, no
// user the range changes too.
fn empty_row(d: &Value) -> bool {
    !filled(&d["rows"])
        && d["coverage"]["calls"]["complete"] == true
        && d["coverage"]["reads"]["complete"] == true
        && !filled(&d["missed_in"])
        && !filled(&d["gaps"])
        && !filled(&d["folded"])
        && !filled(&d["possibly_also_changed"])
        && !filled(&d["also_changed"])
}

// The answer is a complete statement that nobody uses the subject.
pub(crate) fn complete_empty(doc: &Value) -> bool {
    let definitions = doc["definitions"].as_array().cloned().unwrap_or_default();
    says_empty(doc)
        || (definitions.is_empty() && !discloses(doc))
        || definitions.iter().any(empty_row)
}

// `Greeter.hello` and `src/Greeter.php::hello` name `hello`.
fn last_segment(symbol: &str) -> &str {
    symbol.rsplit(['.', ':']).next().unwrap_or(symbol)
}

// The answer names a reacher of the subject: a role that enters it (a runner,
// JUnit, `__main__`, a framework) or users the range changes too. Such an
// answer asserts no absence, whatever its text search left unsaid.
fn names_reacher(doc: &Value, is_subject: &impl Fn(&Value) -> bool) -> bool {
    let items = |key: &str| {
        doc["unlisted"][key]["items"]
            .as_array()
            .into_iter()
            .flatten()
    };
    items("entered_by").any(|item| is_subject(&item["def"]["symbol"]))
        || items("called_in_diff").any(|item| is_subject(&item["symbol"]))
}

// A Use variant is judged on the subject's own definition: the answer's row
// named like the subject, or like its owner where the answer folds the subject
// into the owner's row. Another changed definition of the answer is outside the
// property. With no row of its own (a deleted module) the whole answer counts.
pub(crate) fn complete_empty_for(doc: &Value, name: &str, owner: Option<&str>) -> bool {
    let definitions = doc["definitions"].as_array().map_or(&[][..], Vec::as_slice);
    let rows_named = |wanted: &str| -> Vec<&Value> {
        definitions
            .iter()
            .filter(|d| {
                d["symbol"]
                    .as_str()
                    .is_some_and(|s| last_segment(s) == wanted)
            })
            .collect()
    };
    let mut own = rows_named(name);
    if own.is_empty()
        && let Some(owner) = owner
    {
        own = rows_named(owner);
    }
    if !own.is_empty() {
        return own.iter().any(|d| empty_row(d) && d["entry"].is_null());
    }
    let is_subject = |symbol: &Value| {
        symbol
            .as_str()
            .is_some_and(|s| last_segment(s) == name || Some(last_segment(s)) == owner)
    };
    !names_reacher(doc, &is_subject) && complete_empty(doc)
}

// B: the caller is neither listed nor covered by a gap, or the answer says
// the change reaches nothing.
pub(crate) fn proof_missing(doc: &Value, caller: &str) -> bool {
    says_empty(doc) || (!lists(doc, caller) && !discloses(doc))
}

// A short, readable cut of an answer for a failure table.
pub(crate) fn excerpt(doc: &Value) -> String {
    let paths = |rows: &Value| -> Vec<String> {
        rows.as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["path"].as_str().map(str::to_string))
            .collect()
    };
    let definitions: Vec<Value> = doc["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            json!({
                "symbol": d["symbol"],
                "callers": paths(&d["rows"]),
                "calls_complete": d["coverage"]["calls"]["complete"],
                "reads_complete": d["coverage"]["reads"]["complete"],
                "gaps": d["gaps"],
                "missed_in": d["missed_in"],
            })
        })
        .collect();
    let unlisted: serde_json::Map<String, Value> = doc["unlisted"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, held)| (key.clone(), held["total"].clone()))
        .collect();
    let text = json!({
        "empty": doc["empty"],
        "definitions": definitions,
        "unanalysed": doc["coverage"]["unanalysed"]["items"],
        "limits": doc["coverage"]["limits"],
        "spelled": doc["spelled"]["files"],
        "unlisted": unlisted,
    })
    .to_string();
    text.chars().take(480).collect()
}

// ---- findings ----

pub(crate) struct Finding {
    // `A` a use the answer calls complete and empty over, `H` an answer moved by a
    // spelling that is no use (a hedge), `B` a proof the answer lost, `E` a run
    // that failed before it could be judged (the corpus suite's `F` for B).
    pub class: char,
    pub family: String,
    pub case: String,
    pub variant: String,
    pub query: String,
    // The answer is a complete statement that nobody uses the subject.
    pub complete_empty: bool,
    pub excerpt: String,
}

impl Finding {
    // What the known-red list names: the test that found it and the variant.
    fn key(&self, test: &str) -> String {
        format!(
            "{test} | {} | {} | {} | {} | {}",
            self.class, self.family, self.case, self.variant, self.query
        )
    }

    fn row(&self, test: &str) -> String {
        format!(
            "{test}\t{}\t{}\t{}\t{}\t{}\tcomplete_empty={}\t{}",
            self.class,
            self.family,
            self.case,
            self.variant,
            self.query,
            self.complete_empty,
            self.excerpt
        )
    }
}

// The variants that are red today, one `key # note` a line (the report's
// first six columns, `|`-joined), held in both directions as
// known_below_threshold.txt is: a red variant that is not listed is a
// regression, and a listed variant that passes is a stale entry that would
// absorb a future regression. The release gate is an empty list.
// `DIFFCTX_CLASS_IGNORE_RED` reads the list as empty, to see every red variant.
fn known_red() -> BTreeSet<String> {
    if std::env::var_os("DIFFCTX_CLASS_IGNORE_RED").is_some() {
        return BTreeSet::new();
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("class_completeness_known_red.txt");
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| line.split_once('#').map_or(line, |(key, _)| key).trim())
        .filter(|key| !key.is_empty())
        .map(str::to_string)
        .collect()
}

// `DIFFCTX_CLASS_SHARD=K/N` runs part K of N of the corpus: the cases whose
// name hashes there, the same part on every platform. The parts together are
// the whole corpus, so unlike a sample each part still holds the listed
// variants of its own cases in both directions.
pub(crate) fn in_shard(case: &str) -> bool {
    let Some(shard) = std::env::var("DIFFCTX_CLASS_SHARD")
        .ok()
        .filter(|v| !v.is_empty())
    else {
        return true;
    };
    let (part, parts) = shard
        .split_once('/')
        .and_then(|(k, n)| Some((k.parse::<u64>().ok()?, n.parse::<u64>().ok()?)))
        .filter(|&(k, n)| (1..=n).contains(&k))
        .unwrap_or_else(|| panic!("DIFFCTX_CLASS_SHARD is K/N with 1 <= K <= N, not {shard}"));
    let fnv1a = case.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    fnv1a % parts == part - 1
}

// The synthetic proofs that have nothing to run, with the reason. A run that
// checked no variant passes whatever the engine does, so `conclude` fails one
// that is not listed here, and a listed one that checks a variant.
const NOT_MODELLED: [(&str, &str); 8] = [
    (
        "B/c/typed receiver",
        "C has no receiver type: a call binds by name",
    ),
    (
        "B/config/typed receiver",
        "a config key has no receiver type",
    ),
    (
        "B/terraform/typed receiver",
        "a Terraform reference has no receiver type",
    ),
    (
        "B/dockerfile/typed receiver",
        "a Dockerfile has no receiver type",
    ),
    ("B/dockerfile/free call", "a Dockerfile is its own consumer"),
    (
        "corpus B/dockerfile",
        "its callers are Dockerfiles, compose and CI yaml, a Makefile: none has an import, a type or a package clause to strip",
    ),
    (
        "B/shell/typed receiver",
        "a shell function has no receiver type",
    ),
    ("B/sql/typed receiver", "a SQL object has no receiver type"),
];

// Appends every finding to `DIFFCTX_CLASS_REPORT` when set, and fails the test
// when a finding is not on the known-red list or a listed variant passed, or
// when it checked nothing without being listed in NOT_MODELLED. A sampled
// corpus run (DIFFCTX_CLASS_FILTER, _EVERY, _SITE) cannot tell a stale entry
// from a case it did not run, and may run none; a part (DIFFCTX_CLASS_SHARD)
// holds the entries of the cases it ran, and a corpus part may hold none.
pub(crate) fn conclude(test: &str, checked: usize, findings: &[Finding]) {
    if let Some(path) = std::env::var_os("DIFFCTX_CLASS_REPORT") {
        super::append_lines(path, findings.iter().map(|finding| finding.row(test)));
    }
    let sampled = [
        "DIFFCTX_CLASS_FILTER",
        "DIFFCTX_CLASS_EVERY",
        "DIFFCTX_CLASS_SITE",
    ]
    .iter()
    .any(|knob| std::env::var_os(knob).is_some());
    let a_corpus_part =
        test.starts_with("corpus ") && std::env::var_os("DIFFCTX_CLASS_SHARD").is_some();
    let declared = NOT_MODELLED.iter().any(|(name, _)| *name == test);
    assert!(
        checked > 0 || declared || sampled || a_corpus_part,
        "{test}: checked no variant, which passes whatever the engine does; \
         list it in NOT_MODELLED with its reason or give it a seed"
    );
    assert!(
        checked == 0 || !declared,
        "{test}: listed in NOT_MODELLED but checked {checked} variants; delete its row"
    );
    let red = known_red();
    let found: BTreeSet<String> = findings.iter().map(|f| f.key(test)).collect();
    let unexpected: Vec<String> = findings
        .iter()
        .filter(|f| !red.contains(&f.key(test)))
        .map(|f| f.row(test))
        .collect();
    let prefix = format!("{test} | ");
    let stale: Vec<&String> = red
        .iter()
        .filter(|key| {
            !sampled
                && key.starts_with(&prefix)
                && !found.contains(*key)
                && key.split(" | ").nth(3).is_none_or(in_shard)
        })
        .collect();
    if unexpected.is_empty() && stale.is_empty() {
        return;
    }
    panic!(
        "{test}: {} of {checked} checked variants are red and not listed in \
         class_completeness_known_red.txt, {} listed variants pass\n{}\n{}",
        unexpected.len(),
        stale.len(),
        unexpected.join("\n"),
        stale
            .iter()
            .map(|key| format!("stale: {key}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

// ---- the text of an insertion ----

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) fn extension(path: &str) -> &str {
    file_name(path).rsplit_once('.').map_or("", |(_, ext)| ext)
}

// How a comment is written in a file, as (opening, closing); none where the
// format has no comment.
pub(crate) fn comment_of(path: &str) -> Option<(&'static str, &'static str)> {
    let name = file_name(path);
    if name == "Dockerfile" || name.starts_with("Dockerfile.") || name == "Makefile" {
        return Some(("#", ""));
    }
    Some(match extension(path) {
        "py" | "sh" | "bash" | "zsh" | "yaml" | "yml" | "toml" | "tf" | "tfvars" | "rb" | "pl"
        | "r" | "ini" | "cfg" | "conf" | "properties" | "ex" | "exs" | "jl" | "nix" | "mk" => {
            ("#", "")
        }
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "kt" | "kts" | "java" | "scala"
        | "groovy" | "gradle" | "go" | "php" | "c" | "h" | "cpp" | "hpp" | "cc" | "cxx" | "m"
        | "mm" | "swift" | "cs" | "dart" | "proto" => ("//", ""),
        "sql" | "lua" | "hs" => ("--", ""),
        "ml" | "mli" => ("(*", "*)"),
        "html" | "vue" | "svelte" | "astro" | "xml" | "md" => ("<!--", "-->"),
        _ => return None,
    })
}

// A line that spells the subject, in the way the file can hold it. A PHP file
// holds a comment only inside its tag.
pub(crate) fn mention(path: &str, symbol: &str) -> String {
    match comment_of(path) {
        Some((open, _)) if extension(path) == "php" => format!("<?php\n{open} {symbol}\n"),
        Some((open, close)) if extension(path) != "md" => {
            format!("{open} {symbol} {close}\n").replace("  \n", "\n")
        }
        _ => format!("see {symbol}(x) here\n"),
    }
}

// A statement that stands alone in a file of the language, around `call`. None
// where the format has no call to write standing alone.
fn standing(lang: Lang, call: &str) -> Option<String> {
    Some(match lang {
        Lang::Python | Lang::Shell => format!("{call}\n"),
        Lang::Script => format!("{call};\n"),
        Lang::Php => format!("<?php\n{call};\n"),
        Lang::Rust => format!("fn zz_register() {{\n    {call};\n}}\n"),
        Lang::C => format!("void zz_register(void) {{\n    {call};\n}}\n"),
        Lang::Kotlin => format!("fun zzRegister() {{\n    {call}\n}}\n"),
        Lang::Swift => format!("func zzRegister() {{\n    {call}\n}}\n"),
        Lang::Java => {
            format!("class ZzInserted {{\n    void zz() {{\n        {call};\n    }}\n}}\n")
        }
        Lang::Go => format!("package zz\n\nfunc zzRegister() {{\n\t{call}\n}}\n"),
        Lang::CSharp | Lang::Ruby | Lang::Terraform => return None,
    })
}

// A call of the parsed file's language with the subject's name as a string
// literal argument: a spelling that may be a reflective use, which a reader
// that follows names alone cannot trace. None where the format has no call
// to write standing alone.
pub(crate) fn literal_call(path: &str, symbol: &str) -> Option<String> {
    let lang = lang(path)?;
    let call = if lang == Lang::Shell {
        format!("register \"{symbol}\"")
    } else {
        format!("register(\"{symbol}\")")
    };
    standing(lang, &call)
}

// ---- the regions of a file that a parsed reader hides ----

// A spelling of the subject in a place the file's reader sees as something
// other than code: the body of a macro, the text after a parse error, a word in
// command position, the text of a template. All of them may be a use.
pub(crate) struct Region {
    pub site: &'static str,
    pub label: &'static str,
    pub path: String,
    pub text: String,
}

// A call of the subject written in the text of a macro, which the language
// expands only where it is invoked.
fn macro_body(path: &str, symbol: &str) -> Option<String> {
    Some(match lang(path)? {
        Lang::Rust => {
            format!("macro_rules! zz_macro {{\n    () => {{\n        {symbol}(x)\n    }};\n}}\n")
        }
        Lang::C => format!("#define ZZ_MACRO() {symbol}(x)\n"),
        _ => return None,
    })
}

// A call of the subject that follows a line the language cannot parse, so that
// the parse tree has an error node before it.
fn after_error(path: &str, symbol: &str) -> Option<String> {
    if extension(path) == "sql" {
        return Some(format!("SELECT FROM WHERE ) (;\nSELECT {symbol}(x);\n"));
    }
    let lang = lang(path)?;
    let call = if lang == Lang::Shell {
        format!("{symbol} x")
    } else {
        format!("{symbol}(x)")
    };
    let text = standing(lang, &call)?;
    let broken = match lang {
        Lang::Python => "def zz_broken(:",
        Lang::Script => "const zzBroken = (;",
        Lang::Rust => "fn zz_broken( {",
        Lang::C => "void zz_broken( {",
        Lang::Kotlin => "fun zzBroken( {",
        Lang::Swift | Lang::Go => "func zzBroken( {",
        Lang::Java => "int zz_broken( {",
        Lang::Php => "function zz_broken( {",
        Lang::Shell => "if then fi ) (",
        _ => return None,
    };
    Some(match lang {
        Lang::Php => text.replacen("<?php\n", &format!("<?php\n{broken}\n"), 1),
        Lang::Go => text.replacen("\n\n", &format!("\n\n{broken}\n"), 1),
        _ => format!("{broken}\n{text}"),
    })
}

// The regions of one subject, as new unchanged files. `own` is the file that
// defines it, which the language-bound regions follow; the others exist in a
// repository of any language.
pub(crate) fn regions(own: Option<&str>, symbol: &str, kind: SubjectKind) -> Vec<Region> {
    let mut all = Vec::new();
    let mut add = |site, label, path: String, text: String| {
        all.push(Region {
            site,
            label,
            path,
            text,
        });
    };
    if let Some(own) = own {
        let ext = extension(own);
        if let Some(text) = macro_body(own, symbol) {
            add(
                "macro body",
                "unchanged, macro body",
                format!("zz_class/macro.{ext}"),
                text,
            );
        }
        if let Some(text) = after_error(own, symbol) {
            add(
                "after a parse error",
                "unchanged, after a parse error",
                format!("zz_class/broken.{ext}"),
                text,
            );
        }
        if lang(own) == Some(Lang::Script) {
            add(
                "template text",
                "unchanged, template text (jsx)",
                "zz_class/template.tsx".into(),
                format!("export const ZzTemplate = () => <div>{{{symbol}(x)}}</div>;\n"),
            );
            add(
                "template text",
                "unchanged, template text (vue)",
                "zz_class/template.vue".into(),
                format!("<template>\n  <p>{{{{ {symbol}(x) }}}}</p>\n</template>\n"),
            );
            add(
                "template text",
                "unchanged, template text (svelte)",
                "zz_class/template.svelte".into(),
                format!("<p>{{{symbol}(x)}}</p>\n"),
            );
        }
        if lang(own) == Some(Lang::Php) {
            // A bare call reaches a function, never a method: a method is called
            // through its receiver.
            let call = if kind == SubjectKind::Method {
                format!("$x->{symbol}()")
            } else {
                format!("{symbol}($x)")
            };
            add(
                "template text",
                "unchanged, template text (php)",
                "zz_class/template.php".into(),
                format!("<p><?= {call} ?></p>\n"),
            );
        }
        if lang(own) == Some(Lang::Ruby) {
            add(
                "template text",
                "unchanged, template text (erb)",
                "zz_class/template.erb".into(),
                format!("<p><%= {symbol}(x) %></p>\n"),
            );
        }
    }
    add(
        "command position",
        "unchanged, command position (script)",
        "zz_class/run.sh".into(),
        format!("#!/bin/sh\n{symbol} x\n"),
    );
    add(
        "command position",
        "unchanged, command position (Makefile)",
        "zz_class/Makefile".into(),
        format!("zz:\n\t{symbol} x\n"),
    );
    add(
        "command position",
        "unchanged, command position (CI step)",
        ".github/workflows/zz_class.yml".into(),
        format!(
            "name: zz\non: push\njobs:\n  zz:\n    runs-on: ubuntu-latest\n    steps:\n      - run: {symbol} x\n"
        ),
    );
    add(
        "template text",
        "unchanged, template text (html)",
        "zz_class/template.html".into(),
        format!("<p>{{{{ {symbol}(x) }}}}</p>\n"),
    );
    add(
        "template text",
        "unchanged, template text (jinja)",
        "zz_class/template.j2".into(),
        format!("{{% if x %}}{{{{ {symbol}(x) }}}}{{% endif %}}\n"),
    );
    all
}

// ---- the kind of the subject ----

// What the subject is, where the case's own text shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubjectKind {
    // Anything a file of another language may use.
    Reachable,
    // Declared inside a function or a block: no other file can name it.
    Local,
    // Declared as a plain value, a string, number or boolean, and not imported:
    // no call names it.
    Literal,
    // An attribute of a class: it is read through an instance, never called.
    Field,
    // A function of a class body: called through its receiver, never by a bare
    // name.
    Method,
    // Declared in a Python file whose stem no import can name (`rotate-key.py`):
    // no file spells it bare, and a string naming it may read it through the module.
    Script,
    // A Rust module: a path names it (`inner::c`), a call `inner(x)` never does.
    Module,
}

// How a spelling of the subject is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    // A call in a place a parsed file hides: command position, template text.
    Region,
    // A call in an unread file.
    Call,
    // The name as a string literal, which may read it by name.
    Name,
}

impl SubjectKind {
    // The spelling of the subject is provably no use of it.
    pub(crate) fn excuses(self, shape: Shape) -> bool {
        match self {
            Self::Reachable | Self::Method => false,
            Self::Local => true,
            Self::Literal => shape == Shape::Region,
            Self::Field | Self::Script | Self::Module => shape != Shape::Name,
        }
    }
}

pub(crate) fn subject_kind(path: &str, text: &str, name: &str) -> SubjectKind {
    let local = match lang(path) {
        Some(Lang::Python) => python_local(text, name),
        Some(Lang::Script) if !matches!(extension(path), "vue" | "svelte" | "astro") => {
            script_local(text, name)
        }
        _ => false,
    };
    if local {
        SubjectKind::Local
    } else if lang(path) == Some(Lang::Python) && !importable(path) {
        SubjectKind::Script
    } else if literal_value(text, name) {
        SubjectKind::Literal
    } else if lang(path) == Some(Lang::Rust) && rust_module(text, name) {
        SubjectKind::Module
    } else if lang(path) == Some(Lang::Python) && python_field(text, name) {
        SubjectKind::Field
    } else if lang(path) == Some(Lang::Php) && php_method(text, name) {
        SubjectKind::Method
    } else if lang(path) == Some(Lang::Php) && php_field(text, name) {
        SubjectKind::Field
    } else {
        SubjectKind::Reachable
    }
}

// Every declaration of `name` is a module, and no function is called so.
fn rust_module(text: &str, name: &str) -> bool {
    let name = regex::escape(name);
    let module = rx(&format!(
        r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?mod[ \t]+{name}\b"
    ));
    let function = rx(&format!(r"\bfn\s+{name}\b"));
    module.is_match(text) && !function.is_match(text)
}

fn importable(path: &str) -> bool {
    let stem = std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str());
    stem.is_some_and(|s| s.chars().all(|c| c.is_alphanumeric() || c == '_'))
}

// Every declaration of `name` sits in the body of a `def`, not of a class.
fn python_local(text: &str, name: &str) -> bool {
    let name = regex::escape(name);
    let declares = rx(&format!(
        r"^(\s*)(?:(?:async\s+)?def\s+{name}\b|{name}\s*(?::[^=\n]+)?=[^=])"
    ));
    let lines: Vec<&str> = text.lines().collect();
    let mut found = false;
    for (at, line) in lines.iter().enumerate() {
        let Some(held) = declares.captures(line) else {
            continue;
        };
        let indent = held[1].len();
        if indent == 0 || scope_of(&lines[..at], indent) != Scope::Def {
            return false;
        }
        found = true;
    }
    found
}

// Every declaration of `name` is an attribute in the body of a class, and
// nothing defines it by `def`.
fn python_field(text: &str, name: &str) -> bool {
    let name = regex::escape(name);
    let declares = rx(&format!(
        r"^(\s+)(?:(?P<def>(?:async\s+)?def\s+{name}\b)|{name}\b(?:(?:\s*:[^=\n]+)?\s*=[^=]|\s*:[^=\n]+$))"
    ));
    let lines: Vec<&str> = text.lines().collect();
    let mut found = false;
    for (at, line) in lines.iter().enumerate() {
        let Some(held) = declares.captures(line) else {
            continue;
        };
        if held.name("def").is_some() || scope_of(&lines[..at], held[1].len()) != Scope::Class {
            return false;
        }
        found = true;
    }
    found
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Def,
    Class,
    Module,
}

// The nearest enclosing `def` or `class` of a line at `indent` (an `if` or a
// `for` between is no scope).
fn scope_of(before: &[&str], indent: usize) -> Scope {
    let mut limit = indent;
    for line in before.iter().rev() {
        let t = line.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let at = line.len() - t.len();
        if at < limit {
            if t.starts_with("def ") || t.starts_with("async def ") {
                return Scope::Def;
            }
            if t.starts_with("class ") {
                return Scope::Class;
            }
            if at == 0 {
                return Scope::Module;
            }
            limit = at;
        }
    }
    Scope::Module
}

fn php_function(name: &str) -> Regex {
    rx(&format!(r"\bfunction\s+&?\s*{}\s*\(", regex::escape(name)))
}

// Every declaration of `name` by `function` sits in the body of a class, trait,
// interface or enum.
fn php_method(text: &str, name: &str) -> bool {
    php_member(text, &php_function(name))
}

// Every declaration of `name` as a property sits in the body of a class or
// trait, a promoted constructor parameter included, and no function has the
// name: a property is read through an instance, never called by a bare name.
fn php_field(text: &str, name: &str) -> bool {
    let name = name.trim_start_matches('$');
    let property = rx(&format!(
        r"\b(?:(?:public|protected|private|var|static|readonly)\s+)+(?:[?\\\w|&]+\s+)?\${}\b",
        regex::escape(name)
    ));
    !php_function(name).is_match(&blanked(text)) && php_member(text, &property)
}

// Every match of `declares` sits in the body of a class, trait, interface or
// enum, and there is one.
fn php_member(text: &str, declares: &Regex) -> bool {
    let code = blanked(text);
    let mut found = false;
    for held in declares.find_iter(&code) {
        let before = &code[..held.start()];
        let mut open: Vec<usize> = Vec::new();
        for (at, c) in before.char_indices() {
            match c {
                '{' => open.push(at),
                '}' => {
                    open.pop();
                }
                _ => {}
            }
        }
        let header = open.last().map(|&brace| {
            let head = &before[..brace];
            &head[head.rfind([';', '{', '}']).map_or(0, |at| at + 1)..]
        });
        if !header.is_some_and(|h| rx(r"\b(?:class|trait|interface|enum)\b").is_match(h)) {
            return false;
        }
        found = true;
    }
    found
}

// The text with strings and comments blanked, byte for byte, so that a brace
// left in either does not count.
fn blanked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
        match quote {
            Some('/') => {
                if c == '\n' {
                    quote = None;
                }
                out.push(blank(c));
            }
            Some('*') => {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    quote = None;
                    out.push_str("  ");
                } else {
                    out.push(blank(c));
                }
            }
            Some(q) => {
                if c == '\\' {
                    chars.next();
                    out.push_str("  ");
                    continue;
                }
                if c == q || (c == '\n' && q != '`') {
                    quote = None;
                }
                out.push(blank(c));
            }
            None => match (c, chars.peek()) {
                ('/', Some('/')) => {
                    quote = Some('/');
                    out.push(' ');
                }
                ('/', Some('*')) => {
                    quote = Some('*');
                    out.push(' ');
                }
                ('"' | '\'' | '`', _) => {
                    quote = Some(c);
                    out.push(' ');
                }
                _ => out.push(c),
            },
        }
    }
    out
}

// Every declaration of `name` by `const`, `let`, `var` or `function` is
// inside braces, or at the top of an ES module, and not exported: a module's
// own names reach no other file. An ambient module exports all it declares.
fn script_local(text: &str, name: &str) -> bool {
    let code = blanked(text);
    if rx(r"\bdeclare\s+(?:module|global|namespace)\b").is_match(&code) {
        return false;
    }
    let module = rx(r"(?m)^[ \t]*(?:import[ \t]+[\w{*]|export\b)").is_match(&code);
    let declares = rx(&format!(
        r"(?m)(?P<export>\bexport\s+(?:default\s+)?)?\b(?:const|let|var|function\*?)\s+{}\b",
        regex::escape(name)
    ));
    let mut found = false;
    for held in declares.captures_iter(&code) {
        let at = held.get(0).map_or(0, |m| m.start());
        let depth = code[..at].matches('{').count() as i64 - code[..at].matches('}').count() as i64;
        if held.name("export").is_some() || (depth < 1 && !module) {
            return false;
        }
        found = true;
    }
    found
}

// Every assignment to `name` is a plain literal, and nothing declares it as a
// function or imports it. A null may be replaced by a callable: it is no value.
fn literal_value(text: &str, name: &str) -> bool {
    let name = regex::escape(name);
    let head = format!(r"(?m)^[ \t]*(?:[\w@<>\[\],.:?*&]+[ \t]+){{0,5}}{name}[ \t]*(?::[^=\n]+)?=");
    let assigned = rx(&format!("{head}[^=]")).find_iter(text).count();
    let plain = rx(&format!(
        r#"{head}[ \t]*(?:"[^"\n]*"|'[^'\n]*'|-?\d[\w.]*|true|false|True|False)[ \t]*[;,]?[ \t]*(?://.*|#.*)?$"#
    ))
    .find_iter(text)
    .count();
    let function = rx(&format!(r"\b(?:def|fn|func|function|fun)\s+{name}\b"));
    let imported = rx(&format!(
        r"(?m)^\s*(?:import|from|use|using|require)\b[^\n]*\b{name}\b"
    ));
    plain > 0 && plain == assigned && !function.is_match(text) && !imported.is_match(text)
}

// ---- a stripped caller that holds no route to the subject ----

// A caller the transformation leaves with no route to the subject proves
// nothing: a red answer for it is judged by kind, never dropped.
pub(crate) struct Stripped<'a> {
    pub path: &'a str,
    pub original: &'a str,
    pub stripped: &'a str,
    pub name: &'a str,
    pub definition: Option<&'a str>,
    // The caller declares a definition of the name, of this one or another.
    pub declares: bool,
    // The transformation removed the caller's import statements.
    pub imports_removed: bool,
}

// The nearest `package.json` above `path`: its directory and text.
fn manifest_of(path: &str, read: &impl Fn(&str) -> Option<String>) -> Option<(String, String)> {
    let mut dir = path;
    while let Some((parent, _)) = dir.rsplit_once('/') {
        dir = parent;
        if let Some(text) = read(&format!("{dir}/package.json")) {
            return Some((dir.to_string(), text));
        }
    }
    read("package.json").map(|text| (String::new(), text))
}

// Two projects under their own manifests, the caller's declaring nothing of the
// definition's.
fn across_projects(caller: &str, definition: &str, read: &impl Fn(&str) -> Option<String>) -> bool {
    let (Some((user, user_text)), Some((used, used_text))) =
        (manifest_of(caller, read), manifest_of(definition, read))
    else {
        return false;
    };
    let package = rx(r#""name"\s*:\s*"([^"]+)""#)
        .captures(&used_text)
        .map(|held| held[1].to_string());
    user != used && package.is_none_or(|name| !user_text.contains(&format!("\"{name}\"")))
}

// The words an import statement is written with, not names it brings.
const IMPORT_WORDS: [&str; 12] = [
    "import", "from", "as", "use", "using", "require", "static", "type", "extern", "crate",
    "super", "self",
];

// The caller reached the definition's module through its imports, and the
// stripped text names nothing they brought: what is left reaches the subject
// through a value nothing types, which no import leads to either.
fn import_was_the_route(held: &Stripped, definition: &str) -> bool {
    let Some(lang) = lang(held.path) else {
        return false;
    };
    let named =
        |text: &str, token: &str| rx(&format!(r"\b{}\b", regex::escape(token))).is_match(text);
    let file = file_name(definition);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let (statements, _) = split_imports(lang, held.original);
    let token = rx(r"[A-Za-z_]\w*");
    let reaching: Vec<&String> = statements.iter().filter(|s| named(s, stem)).collect();
    !reaching.is_empty()
        && reaching.iter().all(|statement| {
            token
                .find_iter(statement)
                .map(|t| t.as_str())
                .filter(|t| !IMPORT_WORDS.contains(t))
                .all(|t| !named(held.stripped, t))
        })
}

// Why the stripped caller is no caller, where its own text or its manifest
// shows it.
pub(crate) fn route_gone(
    held: &Stripped,
    read: &impl Fn(&str) -> Option<String>,
) -> Option<&'static str> {
    let name = regex::escape(held.name);
    let word = rx(&format!(r"\b{name}\b"));
    let without = strip_imports(held.path, held.stripped);
    if !word.is_match(without.as_deref().unwrap_or(held.stripped)) {
        return Some("the name is left only in an import");
    }
    let spelled = |text: &str| word.find_iter(text).count();
    if held.declares && spelled(held.stripped) == 1 && spelled(held.original) > 1 {
        return Some("the name is left only in its own definition");
    }
    if !held.imports_removed || held.definition == Some(held.path) {
        return None;
    }
    let imported = strip_imports(held.path, held.original)
        .is_some_and(|rest| word.find_iter(&rest).count() < word.find_iter(held.original).count());
    let rebound = rx(&format!(r"(?m)^\s*{name}\s*(?::[^=\n]+)?=[^=]"));
    if imported && rebound.is_match(held.stripped) {
        return Some("the caller assigns the name it imported");
    }
    let aliases = rx(r"(?m)^\s*(?:import|from|use)\b[^\n]*?\bas\s+(\w+)");
    for alias in aliases.captures_iter(held.original) {
        let head = rx(&format!(
            r"\b{}\s*(?:\.|::|->|\\)\s*{name}\b",
            regex::escape(&alias[1])
        ));
        if head.is_match(held.stripped) {
            return Some("the alias that headed the call is declared nowhere");
        }
    }
    if held
        .definition
        .is_some_and(|definition| import_was_the_route(held, definition))
    {
        return Some("nothing the import of the definition's module brought is named any more");
    }
    let crosses = imported
        && held
            .definition
            .is_some_and(|definition| across_projects(held.path, definition, read));
    crosses.then_some("the caller's project cannot name the definition's without the import")
}

// Whether the file at the base only hands `name` on: it spells it in no line but an
// import or a re-export. Nothing but an import of that file reaches the name there.
pub(crate) fn hands_on_only(base: &str, name: &str) -> bool {
    let word = rx(&format!(r"\b{}\b", regex::escape(name)));
    let passes = rx(r"^\s*(?:export\s*[*{]|(?:from|import|(?:pub(?:\([^)]*\))?\s+)?use)\b)");
    (base.lines().filter(|line| word.is_match(line))).all(|line| passes.is_match(line))
}

// ---- transformations of a caller ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    Python,
    Script,
    Rust,
    Kotlin,
    Java,
    Go,
    Php,
    C,
    Swift,
    Shell,
    CSharp,
    Ruby,
    Terraform,
}

fn lang(path: &str) -> Option<Lang> {
    if file_name(path) == "Dockerfile" {
        return None;
    }
    Some(match extension(path) {
        "py" => Lang::Python,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "vue" | "svelte" | "astro" => Lang::Script,
        "rs" => Lang::Rust,
        "kt" | "kts" | "scala" => Lang::Kotlin,
        "java" | "groovy" => Lang::Java,
        "go" => Lang::Go,
        "php" => Lang::Php,
        "c" | "h" | "cpp" | "hpp" | "cc" | "cxx" | "m" | "mm" => Lang::C,
        "swift" => Lang::Swift,
        "sh" | "bash" | "zsh" => Lang::Shell,
        "cs" => Lang::CSharp,
        "rb" => Lang::Ruby,
        "tf" => Lang::Terraform,
        _ => return None,
    })
}

fn rx(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("{pattern}: {e}"))
}

// How an import statement that starts on a line ends.
enum Until {
    // The statement is the line.
    Line,
    // The first line that holds this character.
    Char(char),
}

fn import_start(lang: Lang, line: &str) -> Option<Until> {
    let t = line.trim_start();
    let indented = t.len() != line.len();
    match lang {
        Lang::Python => {
            let imports = t.starts_with("import ")
                || (t.starts_with("from ") && t.contains(" import "))
                || t.starts_with("from __future__");
            imports.then(|| {
                if t.contains('(') && !t.contains(')') {
                    Until::Char(')')
                } else {
                    Until::Line
                }
            })
        }
        Lang::Script => {
            if t.starts_with("import ") || t.starts_with("import{") {
                let closed = t.contains('\'') || t.contains('"');
                Some(if closed {
                    Until::Line
                } else {
                    Until::Char('\'')
                })
            } else {
                (t.contains("= require(") || t.starts_with("require(")).then_some(Until::Line)
            }
        }
        Lang::Rust => (t.starts_with("use ") || t.starts_with("extern crate ")).then(|| {
            if t.ends_with(';') {
                Until::Line
            } else {
                Until::Char(';')
            }
        }),
        Lang::Kotlin | Lang::Java => t.starts_with("import ").then_some(Until::Line),
        Lang::Go => {
            if t.starts_with("import (") {
                Some(Until::Char(')'))
            } else {
                t.starts_with("import ").then_some(Until::Line)
            }
        }
        Lang::Php => {
            let imports = (!indented && t.starts_with("use "))
                || ["require ", "require_once ", "include ", "include_once "]
                    .iter()
                    .any(|k| t.starts_with(k));
            imports.then(|| {
                if t.ends_with(';') {
                    Until::Line
                } else {
                    Until::Char(';')
                }
            })
        }
        Lang::C => (t.starts_with("#include") || t.starts_with("#import")).then_some(Until::Line),
        Lang::Swift => (t.starts_with("import ")
            || t.starts_with("@testable import ")
            || t.starts_with("@_exported import "))
        .then_some(Until::Line),
        Lang::Shell => (t.starts_with(". ") || t.starts_with("source ")).then_some(Until::Line),
        Lang::CSharp => (t.starts_with("using ")
            && t.ends_with(';')
            && !t.starts_with("using var ")
            && !t.starts_with("using ("))
        .then_some(Until::Line),
        Lang::Ruby => (t.starts_with("require ")
            || t.starts_with("require_relative ")
            || t.starts_with("load "))
        .then_some(Until::Line),
        Lang::Terraform => (t.starts_with("source")
            && t["source".len()..].trim_start().starts_with('='))
        .then_some(Until::Line),
    }
}

fn changed(old: &str, new: String) -> Option<String> {
    (new != old).then_some(new)
}

fn joined(old: &str, lines: &[String]) -> String {
    let mut text = lines.join("\n");
    if old.ends_with('\n') {
        text.push('\n');
    }
    text
}

// The file's import statements, each whole, and the rest of its lines.
fn split_imports(lang: Lang, text: &str) -> (Vec<String>, Vec<String>) {
    let mut statements: Vec<String> = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    let mut until: Option<char> = None;
    for line in text.lines() {
        if let Some(end) = until {
            if line.contains(end) {
                until = None;
            }
            if let Some(open) = statements.last_mut() {
                open.push('\n');
                open.push_str(line);
            }
            continue;
        }
        match import_start(lang, line) {
            Some(how) => {
                if let Until::Char(end) = how {
                    // The first line may close it already.
                    let tail = line.split_once(['(', '{']).map_or("", |(_, rest)| rest);
                    if !tail.contains(end) {
                        until = Some(end);
                    }
                }
                statements.push(line.to_string());
            }
            None => kept.push(line.to_string()),
        }
    }
    (statements, kept)
}

// The file without its import statements.
pub(crate) fn strip_imports(path: &str, text: &str) -> Option<String> {
    let (_, kept) = split_imports(lang(path)?, text);
    changed(text, joined(text, &kept))
}

// The file without the types it declares: parameter and variable annotations,
// return types, and the types written before a name.
pub(crate) fn strip_annotations(path: &str, text: &str) -> Option<String> {
    let lang = lang(path)?;
    let colon =
        rx(r"(?P<n>[A-Za-z_$][\w$]*)\??\s*:\s*[A-Za-z_&*\[\(][^,;(){}=]*?(?P<e>\s*(?:[,)=;{]|$))");
    let arrow = rx(r"\)\s*->\s*[^:{;=]+");
    let after_paren = rx(r"\)\s*:\s*\??[A-Za-z_\\][\w<>\[\]|?\\ ,]*?(?:\s*(?:\{|=>|=|;|$))");
    let prefixed = rx(
        r"\b(?:final\s+|const\s+|static\s+|unsigned\s+|struct\s+)*(?:\w+\.)*(?:int|long|short|char|byte|float|double|boolean|bool|void|size_t|var|String|[A-Z]\w*(?:<[^<>]*>)?(?:::\w+)*)(?:\[\])*[\s*&]+(?P<n>[A-Za-z_]\w*)\s*(?P<e>[,)=;\[])",
    );
    let go_param = rx(r"(?P<n>\w+)\s+(?:\*|\[\]|\.\.\.)*[\w.]+(?P<e>\s*[,)])");
    let go_result = rx(r"\)\s+[\w\[\]*.]+\s*\{");
    let php_param = rx(r"\??[A-Za-z_\\][\w\\]*\s+(?P<v>\$\w+)");
    let php_result = rx(r"\)\s*:\s*\??[\w\\]+");
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let t = line.trim_start();
            if t.starts_with("//") || t.starts_with('#') || t.starts_with('*') {
                return line.to_string();
            }
            match lang {
                Lang::Python | Lang::Script | Lang::Rust | Lang::Kotlin | Lang::Swift => {
                    let mut out = if line.contains('(') || has_declaration(line) {
                        colon.replace_all(line, "$n$e").into_owned()
                    } else {
                        line.to_string()
                    };
                    out = arrow.replace_all(&out, ")").into_owned();
                    if lang != Lang::Python {
                        out = after_paren.replace_all(&out, ") {").into_owned();
                    }
                    out
                }
                Lang::Java | Lang::CSharp | Lang::C => {
                    prefixed.replace_all(line, "$n$e").into_owned()
                }
                Lang::Go if t.starts_with("func") => {
                    let out = go_param.replace_all(line, "$n$e").into_owned();
                    go_result.replace_all(&out, ") {").into_owned()
                }
                Lang::Php if line.contains("function") => {
                    let out = php_param.replace_all(line, "$v").into_owned();
                    php_result.replace_all(&out, ")").into_owned()
                }
                _ => line.to_string(),
            }
        })
        .collect();
    changed(text, joined(text, &lines))
}

fn has_declaration(line: &str) -> bool {
    rx(r"\b(?:let|var|val|const)\b").is_match(line)
}

// The package, namespace or module clause renamed to one nothing declares.
pub(crate) fn rename_clause(path: &str, text: &str) -> Option<String> {
    let (pattern, to) = match lang(path)? {
        Lang::Kotlin | Lang::Java => (r"(?m)^(package\s+)[\w.]+", "${1}zz.renamed"),
        Lang::Go => (r"(?m)^(package\s+)\w+", "${1}zzrenamed"),
        Lang::Php => (r"(?m)^(namespace\s+)[\w\\]+", "${1}Zz\\Renamed"),
        _ => return None,
    };
    changed(text, rx(pattern).replace(text, to).into_owned())
}

// The transformations of a caller, by name.
pub(crate) const TRANSFORMS: [(&str, fn(&str, &str) -> Option<String>); 3] = [
    ("strip_imports", strip_imports),
    ("strip_annotations", strip_annotations),
    ("rename_clause", rename_clause),
];

// All three, in turn, where at least one applies.
pub(crate) fn strip_everything(path: &str, text: &str) -> Option<String> {
    let mut now = text.to_string();
    for (_, transform) in TRANSFORMS {
        if let Some(next) = transform(path, &now) {
            now = next;
        }
    }
    changed(text, now)
}
