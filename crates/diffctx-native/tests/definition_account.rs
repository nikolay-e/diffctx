// Every changed definition has an outcome (fj#486): a test fixes the changed
// definitions in advance, and the answer must account for each as an entry, a
// named listing, a shed name, the count of the definitions it shed without a
// name, or a fold into a definition that is itself answered. A definition the
// test does not allow to fold must have a row of its own. Run on real git
// repositories through the shipped binary, at the default budget, at 200000
// tokens and at a budget narrow enough to shed definitions.
// `DIFFCTX_BIN=<path>` runs another binary, as the class-test gate does.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx_unclocked, git, init_repo, write};

/// The side of the change a definition lives on: a removed one is where the base had it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Side {
    Base,
    Head,
}

/// A definition by side and where it starts: two methods of one name in one file
/// differ by line, a removed one and a present one at one place differ by side.
/// The span end is not part of the key: the answer's `DefRef` and a row both carry it,
/// and no fixture here moves a definition's end alone.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Ident {
    side: Side,
    path: String,
    symbol: String,
    line: u32,
}

impl Ident {
    fn on(side: Side, path: &str, symbol: &str, line: u32) -> Self {
        Self {
            side,
            path: path.to_string(),
            symbol: symbol.to_string(),
            line,
        }
    }

    fn new(path: &str, symbol: &str, line: u32) -> Self {
        Self::on(Side::Head, path, symbol, line)
    }

    fn removed(path: &str, symbol: &str, line: u32) -> Self {
        Self::on(Side::Base, path, symbol, line)
    }
}

impl fmt::Display for Ident {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let side = if self.side == Side::Base {
            " (removed, base side)"
        } else {
            ""
        };
        write!(f, "{}::{}@{}{side}", self.path, self.symbol, self.line)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    /// An entry, or an item of a named listing.
    Shown,
    /// In no entry of its own; the span of a shown class holds it, or the shown
    /// definition it was lifted into stands for it. The answer records no fold, so the
    /// consumer is inferred from the whole answer's rows.
    Folded(Ident),
    /// Named by the entry that stands for the definitions the cap shed.
    Named,
    /// Shed with no name: it is what the counts leave, and the count must say so.
    Unnamed,
    /// In no part of the answer, before delivery or after.
    Missing,
}

impl Outcome {
    fn kind(&self) -> &'static str {
        match self {
            Self::Shown => "shown",
            Self::Folded(_) => "folded",
            Self::Named => "named",
            Self::Unnamed => "unnamed",
            Self::Missing => "missing",
        }
    }
}

/// A row of the whole answer: where it ends and whether it is a class.
#[derive(Clone, Debug)]
struct Extent {
    end: u32,
    class: bool,
}

/// What an answer says of the changed definitions, as owned data.
struct Account {
    /// The definitions of the whole answer, before delivery shed any.
    before: Vec<Ident>,
    /// The rows of the whole answer, to find what a fold went into.
    extents: BTreeMap<Ident, Extent>,
    /// Entries, and the items of the listings that name a definition.
    listed: Vec<Ident>,
    /// The definitions the shed entry names.
    named: Vec<Ident>,
    /// The definitions the answer counts as shed without naming them.
    unnamed: usize,
}

/// A definition the test requires an outcome for.
#[derive(Clone, Debug)]
struct Expected {
    ident: Ident,
    /// The answer may stand for it by a row it already has, with no row of its own.
    may_fold: bool,
}

struct Verdict {
    /// One per expected definition, in order.
    outcomes: Vec<(Ident, Outcome)>,
    problems: Vec<String>,
}

fn repeated(idents: &[Ident]) -> BTreeSet<&Ident> {
    let mut seen = BTreeSet::new();
    idents.iter().filter(|i| !seen.insert(*i)).collect()
}

/// The shown row a definition missing from every part of the delivered answer
/// stands inside: the class whose span holds a present one, the class a removed
/// member belonged to, or the present definition of that name it was lifted into.
fn consumer_of(want: &Ident, account: &Account) -> Option<Ident> {
    let leaf = want.symbol.rsplit('.').next().unwrap_or("");
    let container = want
        .symbol
        .rsplit_once('.')
        .and_then(|(container, _)| container.rsplit('.').next());
    account
        .extents
        .iter()
        .find(|(row, extent)| {
            if row.side != Side::Head || *row == want {
                return false;
            }
            match want.side {
                Side::Head => {
                    extent.class
                        && row.path == want.path
                        && row.line <= want.line
                        && want.line <= extent.end
                }
                Side::Base => {
                    (extent.class && Some(row.symbol.as_str()) == container) || row.symbol == leaf
                }
            }
        })
        .map(|(row, _)| row.clone())
}

/// Holds an account to the expected definitions. The unnamed ones are derived by
/// identity (before, less what is listed or named) and must equal the count.
/// `allowed` are definitions the change may also have touched (a class whose body
/// moved): never required, never reported as outside the expectation.
fn judge(expected: &[Expected], allowed: &[Ident], account: &Account) -> Verdict {
    let mut problems = Vec::new();
    let after: Vec<Ident> = account
        .listed
        .iter()
        .chain(&account.named)
        .cloned()
        .collect();
    for ident in repeated(&account.before) {
        problems.push(format!("{ident} is named twice before delivery"));
    }
    for ident in repeated(&after) {
        problems.push(format!(
            "{ident} is named twice after delivery: an entry, a listing or a shed name counts it again"
        ));
    }
    let before: BTreeSet<&Ident> = account.before.iter().collect();
    let listed: BTreeSet<&Ident> = account.listed.iter().collect();
    let named: BTreeSet<&Ident> = account.named.iter().collect();
    let left: Vec<&Ident> = before
        .iter()
        .copied()
        .filter(|i| !listed.contains(i) && !named.contains(i))
        .collect();
    if left.len() != account.unnamed {
        problems.push(format!(
            "{} definition(s) are in no entry, listing or shed name, and the answer counts {} without a name: [{}]",
            left.len(),
            account.unnamed,
            left.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", ")
        ));
    }
    for ident in listed
        .iter()
        .chain(named.iter())
        .copied()
        .filter(|i| !before.contains(i))
    {
        problems.push(format!(
            "{ident} is in the delivered answer and not in the whole one"
        ));
    }
    let known: BTreeSet<&Ident> = expected
        .iter()
        .map(|e| &e.ident)
        .chain(allowed.iter())
        .collect();
    let outside: BTreeSet<&Ident> = before
        .iter()
        .chain(listed.iter())
        .chain(named.iter())
        .copied()
        .filter(|i| !known.contains(i))
        .collect();
    for ident in outside {
        problems.push(format!("{ident} is changed in no way the test expected"));
    }
    let outcomes: Vec<(Ident, Outcome, bool)> = expected
        .iter()
        .map(|want| {
            let ident = &want.ident;
            let outcome = if listed.contains(ident) {
                Outcome::Shown
            } else if named.contains(ident) {
                Outcome::Named
            } else if before.contains(ident) {
                Outcome::Unnamed
            } else if let Some(consumer) = consumer_of(ident, account) {
                Outcome::Folded(consumer)
            } else {
                Outcome::Missing
            };
            (ident.clone(), outcome, want.may_fold)
        })
        .collect();
    for (want, outcome, may_fold) in &outcomes {
        match outcome {
            Outcome::Missing => problems.push(format!(
                "{want} is in no part of the answer, whole or delivered"
            )),
            Outcome::Folded(consumer) if !may_fold => problems.push(format!(
                "{want} is only folded into {consumer}: it has no entry of its own, and the test does not allow a fold"
            )),
            _ => {}
        }
    }
    Verdict {
        outcomes: outcomes.into_iter().map(|(i, o, _)| (i, o)).collect(),
        problems,
    }
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn count(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap_or(0)).unwrap_or(usize::MAX)
}

/// The first and last line of a `"a-b"` span.
fn span(def: &Value) -> (u32, u32) {
    let text = def["lines"].as_str().unwrap_or("");
    let mut parts = text.split('-').map(|n| n.parse().unwrap_or(0));
    let start = parts.next().unwrap_or(0);
    (start, parts.next().unwrap_or(start))
}

fn ident_of(def: &Value, side: Side) -> Ident {
    Ident::on(
        side,
        def["path"].as_str().unwrap_or(""),
        def["symbol"].as_str().unwrap_or(""),
        span(def).0,
    )
}

fn row_side(row: &Value) -> Side {
    if row["change"]["kind"].as_str() == Some("removed") {
        Side::Base
    } else {
        Side::Head
    }
}

type Sides = BTreeMap<(String, String, u32), Side>;

/// The side of each row of the whole answer: a listing's `DefRef` carries none.
fn sides_of(doc: &Value) -> Sides {
    items(&doc["definitions"])
        .map(|row| {
            let at = ident_of(row, Side::Head);
            ((at.path, at.symbol, at.line), row_side(row))
        })
        .collect()
}

fn extents_of(doc: &Value) -> BTreeMap<Ident, Extent> {
    items(&doc["definitions"])
        .map(|row| {
            (
                ident_of(row, row_side(row)),
                Extent {
                    end: span(row).1,
                    class: row["kind"].as_str() == Some("class"),
                },
            )
        })
        .collect()
}

/// What a listing counts and does not show.
fn shortfall(listing: &Value) -> usize {
    count(&listing["total"]).saturating_sub(items(&listing["items"]).count())
}

/// The account of one answer; `before` and `extents` are filled by the caller.
fn account_of(doc: &Value, sides: &Sides) -> Account {
    let by_ref = |def: &Value| {
        let at = ident_of(def, Side::Head);
        let side = sides
            .get(&(at.path.clone(), at.symbol.clone(), at.line))
            .copied()
            .unwrap_or(Side::Head);
        ident_of(def, side)
    };
    let rows: Vec<Ident> = items(&doc["definitions"])
        .map(|row| ident_of(row, row_side(row)))
        .collect();
    let mut listed = rows.clone();
    // A definition only the diff calls stands in its row and in this listing: one definition.
    for item in items(&doc["unlisted"]["called_in_diff"]["items"]) {
        let ident = by_ref(item);
        if !rows.contains(&ident) {
            listed.push(ident);
        }
    }
    listed.extend(items(&doc["unlisted"]["no_caller"]["items"]).map(by_ref));
    listed.extend(items(&doc["unlisted"]["entered_by"]["items"]).map(|e| by_ref(&e["def"])));
    listed.extend(items(&doc["unlisted"]["layout_only"]["items"]).map(by_ref));
    let named = items(&doc["omitted"]["definitions"]["items"])
        .map(|d| by_ref(&d["def"]))
        .collect();
    let unnamed = shortfall(&doc["omitted"]["definitions"])
        + shortfall(&doc["unlisted"]["layout_only"])
        + count(&doc["coverage"]["not_searched"]);
    Account {
        before: Vec::new(),
        extents: BTreeMap::new(),
        listed,
        named,
        unnamed,
    }
}

fn binary() -> Command {
    match std::env::var_os("DIFFCTX_BIN") {
        Some(bin) => Command::new(bin),
        None => diffctx_unclocked(),
    }
}

fn answer(repo: &Path, budget: Option<u32>, unfold: bool) -> Value {
    let mut cmd = binary();
    cmd.current_dir(repo).args([
        "--diff",
        "HEAD~1..HEAD",
        "--mode",
        "impact",
        "-q",
        "-f",
        "json",
    ]);
    if unfold {
        cmd.arg("--unfold");
    }
    if let Some(budget) = budget {
        cmd.args(["--budget", &budget.to_string()]);
    }
    let out = cmd.output().expect("run diffctx");
    assert!(
        out.status.success(),
        "budget {budget:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("impact JSON")
}

/// A definition the change touches, found by a line of the file that starts it.
/// The answer names a present field by its bare name and a removed member by its
/// qualified one; `label` is the name the test says it by.
struct Want {
    label: String,
    side: Side,
    path: String,
    symbol: String,
    anchor: String,
    nth: usize,
    may_fold: bool,
}

/// A definition of the head, named as the answer names a present one: `Class.member`
/// is `member`.
fn want(path: &str, name: &str, anchor: &str, nth: usize) -> Want {
    Want {
        label: name.to_string(),
        side: Side::Head,
        path: path.to_string(),
        symbol: name.rsplit('.').next().unwrap_or(name).to_string(),
        anchor: anchor.to_string(),
        nth,
        may_fold: false,
    }
}

/// A definition the change removed, found in the base and named qualified.
fn removed(path: &str, name: &str, anchor: &str, nth: usize) -> Want {
    Want {
        side: Side::Base,
        symbol: name.to_string(),
        ..want(path, name, anchor, nth)
    }
}

impl Want {
    fn foldable(mut self) -> Self {
        self.may_fold = true;
        self
    }

    fn labelled(mut self, prefix: &str) -> Self {
        self.label = format!("{prefix}.{}", self.label);
        self
    }
}

type Files = Vec<(String, String)>;

fn files(list: &[(&str, &str)]) -> Files {
    list.iter()
        .map(|(path, content)| (path.to_string(), content.to_string()))
        .collect()
}

fn find<'a>(files: &'a Files, path: &str) -> Option<&'a str> {
    files
        .iter()
        .find(|(p, _)| p == path)
        .map(|(_, content)| content.as_str())
}

#[derive(Default)]
struct Shape {
    name: &'static str,
    base: Files,
    change: Files,
    /// Files the change removes.
    deleted: Vec<String>,
    expected: Vec<Want>,
    allowed: Vec<Want>,
    /// A definition of the whole answer and a function whose row it must name as a reader.
    reached_by: Vec<(Want, &'static str)>,
}

impl Shape {
    fn ident(&self, want: &Want) -> Ident {
        let content = match want.side {
            Side::Base => find(&self.base, &want.path),
            Side::Head => find(&self.change, &want.path).or_else(|| find(&self.base, &want.path)),
        }
        .unwrap_or_else(|| panic!("{}: no file {}", self.name, want.path));
        let at = content
            .lines()
            .enumerate()
            .filter(|(_, line)| *line == want.anchor)
            .nth(want.nth)
            .unwrap_or_else(|| panic!("{}: no line `{}` in {}", self.name, want.anchor, want.path))
            .0;
        Ident::on(
            want.side,
            &want.path,
            &want.symbol,
            u32::try_from(at + 1).expect("line number"),
        )
    }

    fn expected(&self) -> Vec<Expected> {
        self.expected
            .iter()
            .map(|w| Expected {
                ident: self.ident(w),
                may_fold: w.may_fold,
            })
            .collect()
    }

    fn allowed(&self) -> Vec<Ident> {
        self.allowed.iter().map(|w| self.ident(w)).collect()
    }
}

/// The repository: the base in one commit, the change in the next, its files added
/// one by one in the order given.
fn build(repo: &Path, shape: &Shape, reversed_adds: bool) {
    init_repo(repo);
    for (path, content) in &shape.base {
        write(repo, path, content);
    }
    commit_all(repo, "base");
    let mut change: Vec<&(String, String)> = shape.change.iter().collect();
    if reversed_adds {
        change.reverse();
    }
    for (path, content) in change {
        write(repo, path, content);
        git(repo, &["add", path.as_str()]);
    }
    for path in &shape.deleted {
        git(repo, &["rm", "-q", path.as_str()]);
    }
    git(repo, &["commit", "-q", "-m", "change"]);
}

struct Run {
    at: String,
    /// The answer shed a definition, named or not.
    shed: bool,
    verdict: Verdict,
}

const WHOLE: u32 = 200_000;

/// The readers a definition of the whole answer names, by the symbols of its rows.
fn reader_problems(shape: &Shape, whole: &Value) -> Vec<String> {
    shape
        .reached_by
        .iter()
        .filter_map(|(want, reader)| {
            let at = shape.ident(want);
            let row =
                items(&whole["definitions"]).find(|row| ident_of(row, row_side(row)) == at)?;
            let named = items(&row["rows"]).any(|r| r["symbol"].as_str() == Some(*reader));
            (!named).then(|| format!("{at} does not name its reader {reader} in its rows"))
        })
        .chain(shape.reached_by.iter().filter_map(|(want, _)| {
            let at = shape.ident(want);
            let shown = items(&whole["definitions"]).any(|row| ident_of(row, row_side(row)) == at);
            (!shown).then(|| format!("{at} has no row, so no reader is named for it"))
        }))
        .collect()
}

/// The shape at the default budget, at `WHOLE` and at the first narrow budget that sheds
/// a definition (a third of what the whole answer needs, a tenth, one token); the
/// narrow run is last. The whole answer, unfolded, is what delivery starts from.
fn runs(repo: &Path, shape: &Shape) -> Vec<Run> {
    let expected = shape.expected();
    let allowed = shape.allowed();
    let whole = answer(repo, Some(WHOLE), true);
    assert!(
        whole["omitted"].is_null(),
        "{}: the unfolded answer at {WHOLE} tokens shed a definition",
        shape.name
    );
    let sides = sides_of(&whole);
    let extents = extents_of(&whole);
    let mut before = account_of(&whole, &sides);
    assert_eq!(
        before.unnamed, 0,
        "{}: the whole answer counts a definition without naming it",
        shape.name
    );
    let before = std::mem::take(&mut before.listed);
    let run = |at: String, doc: &Value| {
        let mut account = account_of(doc, &sides);
        account.before.clone_from(&before);
        account.extents.clone_from(&extents);
        Run {
            at,
            shed: !account.named.is_empty() || account.unnamed > 0,
            verdict: judge(&expected, &allowed, &account),
        }
    };
    let default = answer(repo, None, false);
    let wide = answer(repo, Some(WHOLE), false);
    let needs = wide["fit"]["needs"].as_u64().unwrap_or(0);
    let mut out = vec![
        run("the default budget".to_string(), &default),
        run(format!("{WHOLE} tokens"), &wide),
    ];
    out[1]
        .verdict
        .problems
        .extend(reader_problems(shape, &whole));
    let mut narrow = None;
    for tokens in [needs / 3, needs / 10, 1] {
        let tokens = u32::try_from(tokens.max(1)).unwrap_or(u32::MAX);
        let doc = answer(repo, Some(tokens), false);
        let attempt = run(format!("a narrow budget of {tokens} tokens"), &doc);
        let shed = attempt.shed;
        narrow = Some(attempt);
        if shed {
            break;
        }
    }
    out.extend(narrow);
    out
}

fn assert_accounted(name: &str, runs: &[Run]) {
    let mut failures = Vec::new();
    for run in runs {
        for problem in &run.verdict.problems {
            failures.push(format!("{name}, {}: {problem}", run.at));
        }
    }
    if let Some(narrow) = runs.last().filter(|r| !r.shed) {
        failures.push(format!(
            "{name}, {}: no definition was shed, so the account of a shed one was not tested",
            narrow.at
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn check(shape: &Shape) {
    let tmp = TempDir::new().expect("tempdir");
    build(tmp.path(), shape, false);
    assert_accounted(shape.name, &runs(tmp.path(), shape));
}

const READERS: &str = "def argument(a: Argument) -> str:\n    return str(a.help)\n\n\ndef option(o: Option) -> str:\n    return str(o.help)\n";

fn readers_of(module: &str) -> String {
    format!("from {module} import Argument, Option\n\n\n{READERS}")
}

// fj#486: the field Parameter.help moved up into a base the class already had.
fn pulled_up() -> Shape {
    let page = r#"from params import Argument, Option


def argument(a: Argument) -> str:
    return getattr(a, "help", "") or str(a.help)


def option(o: Option) -> str:
    return str(o.help)
"#;
    Shape {
        name: "pull-up",
        base: files(&[
            (
                "params.py",
                "class Parameter:\n    name = \"p\"\n\n\nclass Argument(Parameter):\n    kind = 1\n\n\nclass Option(Parameter):\n    flag = 2\n    help = None\n",
            ),
            ("page.py", page),
        ]),
        change: files(&[(
            "params.py",
            "class Parameter:\n    name = \"p\"\n    help = None\n\n\nclass Argument(Parameter):\n    kind = 1\n\n\nclass Option(Parameter):\n    flag = 2\n",
        )]),
        expected: vec![
            want("params.py", "Parameter.help", "    help = None", 0),
            want("params.py", "Option", "class Option(Parameter):", 0),
            removed("params.py", "Option.help", "    help = None", 0).foldable(),
        ],
        allowed: vec![
            want("params.py", "Parameter", "class Parameter:", 0),
            want("params.py", "Argument", "class Argument(Parameter):", 0),
        ],
        ..Shape::default()
    }
}

// fj#486, the sibling direction: Argument.help is gone for its reader.
fn moved_to_a_sibling() -> Shape {
    Shape {
        name: "sibling",
        base: files(&[
            (
                "params.py",
                "class Argument:\n    kind = 1\n    help = None\n\n\nclass Option:\n    flag = 2\n",
            ),
            (
                "page.py",
                "from params import Argument\n\n\ndef argument(a: Argument) -> str:\n    return str(a.help)\n",
            ),
        ]),
        change: files(&[(
            "params.py",
            "class Argument:\n    kind = 1\n\n\nclass Option:\n    flag = 2\n    help = None\n",
        )]),
        expected: vec![
            removed("params.py", "Argument.help", "    help = None", 0),
            want("params.py", "Option.help", "    help = None", 0),
        ],
        allowed: vec![
            want("params.py", "Argument", "class Argument:", 0),
            want("params.py", "Option", "class Option:", 0),
        ],
        ..Shape::default()
    }
}

// The reader of Argument.help breaks and no other class gains the field for it: a push-down.
fn pushed_down() -> Shape {
    Shape {
        name: "push-down",
        base: files(&[
            (
                "params.py",
                "class Parameter:\n    name = \"p\"\n    help = None\n\n\nclass Argument(Parameter):\n    kind = 1\n\n\nclass Option(Parameter):\n    flag = 2\n",
            ),
            ("page.py", &readers_of("params")),
        ]),
        change: files(&[(
            "params.py",
            "class Parameter:\n    name = \"p\"\n\n\nclass Argument(Parameter):\n    kind = 1\n\n\nclass Option(Parameter):\n    flag = 2\n    help = None\n",
        )]),
        expected: vec![
            removed("params.py", "Parameter.help", "    help = None", 0),
            want("params.py", "Option.help", "    help = None", 0),
        ],
        allowed: vec![
            want("params.py", "Parameter", "class Parameter:", 0),
            want("params.py", "Option", "class Option(Parameter):", 0),
        ],
        ..Shape::default()
    }
}

const INIT: &str = "\n    def __init__(self, help=None):\n        self.help = help\n";

/// The base and the head of a module whose subclasses each declare `help` as a bare
/// annotation and whose base `Parameter` already existed: the head declares it once there.
fn lifted_module(option_init: bool, argument_init: bool) -> (String, String) {
    let init = |on: bool| if on { INIT } else { "" };
    let base = format!(
        "class Parameter:\n    name: str = \"p\"\n\n\nclass Argument(Parameter):\n    kind = 1\n    help: str | None\n{}\n\nclass Option(Parameter):\n    flag = 2\n    help: str | None\n{}",
        init(argument_init),
        init(option_init)
    );
    let head = format!(
        "class Parameter:\n    name: str = \"p\"\n    help: str | None\n\n\nclass Argument(Parameter):\n    kind = 1\n{}\n\nclass Option(Parameter):\n    flag = 2\n{}",
        init(argument_init),
        init(option_init)
    );
    (base, head)
}

/// The classes of `lifted_module`, and its `__init__`s where it has them.
fn lifted_allowed(path: &str, option_init: bool, argument_init: bool) -> Vec<Want> {
    let mut allowed = vec![
        want(path, "Parameter", "class Parameter:", 0),
        want(path, "Argument", "class Argument(Parameter):", 0),
        want(path, "Option", "class Option(Parameter):", 0),
    ];
    let mut nth = 0;
    for (on, name) in [
        (argument_init, "Argument.__init__"),
        (option_init, "Option.__init__"),
    ] {
        if on {
            allowed.push(want(path, name, "    def __init__(self, help=None):", nth));
            nth += 1;
        }
    }
    allowed
}

/// The three outcomes of a bare annotation lifted into a base that already existed:
/// the field in its new place has its own entry, the two removed annotations may fold.
fn lift_expected(path: &str) -> Vec<Want> {
    vec![
        want(path, "Parameter.help", "    help: str | None", 0),
        removed(path, "Argument.help", "    help: str | None", 0).foldable(),
        removed(path, "Option.help", "    help: str | None", 1).foldable(),
    ]
}

// fj#486 (R85): a bare annotation lifted into a base that already existed. The
// variants keep an `__init__` that assigns the field in a subclass.
/// A second changed definition with one caller, for a shape whose answer is one row: the
/// cap never sheds the only definition listed (gh#893), so a narrow budget would shed
/// nothing and the account of a shed one would go untested.
fn with_a_spare(mut shape: Shape) -> Shape {
    shape.base.extend(files(&[
        ("spare.py", "def spare(x):\n    return x\n"),
        (
            "use_spare.py",
            "from spare import spare\n\n\ndef use_spare():\n    return spare(1)\n",
        ),
    ]));
    shape
        .change
        .extend(files(&[("spare.py", "def spare(x):\n    return x + 1\n")]));
    shape
        .expected
        .push(want("spare.py", "spare", "def spare(x):", 0));
    shape
}

fn bare_lift(name: &'static str, option_init: bool, argument_init: bool) -> Shape {
    let (base, head) = lifted_module(option_init, argument_init);
    with_a_spare(Shape {
        name,
        base: files(&[("params.py", &base), ("page.py", &readers_of("params"))]),
        change: files(&[("params.py", &head)]),
        expected: lift_expected("params.py"),
        allowed: lifted_allowed("params.py", option_init, argument_init),
        ..Shape::default()
    })
}

const CLICK_BASE: &str = "class Parameter:\n    name: str = \"p\"\n    deprecated: bool | str\n\n    def __init__(self, name):\n        self.name = name\n\n\nclass Argument(Parameter):\n    kind = 1\n\n    def __init__(self, name, help=None):\n        super().__init__(name)\n        self.help = help\n\n\nclass Option(Parameter):\n    flag = 2\n    help: str | None\n\n    def __init__(self, name, help=None):\n        super().__init__(name)\n        self.help = help\n";

const CLICK_HEAD: &str = "class Parameter:\n    name: str = \"p\"\n    deprecated: bool | str\n    help: str | None\n\n    def __init__(self, name, help=None):\n        self.name = name\n        self.help = help\n\n\nclass Argument(Parameter):\n    kind = 1\n\n    def __init__(self, name, help=None):\n        super().__init__(name, help)\n\n\nclass Option(Parameter):\n    flag = 2\n\n    def __init__(self, name, help=None):\n        super().__init__(name, help)\n";

// The shape of the real case behind fj#486 (a field annotated on a subclass, assigned
// in the `__init__`s, lifted into the base whose `__init__` now assigns it): the lifted
// annotation is named at its head place, whatever else folds.
fn click_shape() -> Shape {
    let assign = "        self.help = help";
    Shape {
        name: "click shape",
        base: files(&[
            ("params.py", CLICK_BASE),
            ("page.py", &readers_of("params")),
        ]),
        change: files(&[("params.py", CLICK_HEAD)]),
        expected: vec![
            want("params.py", "Parameter.help", "    help: str | None", 0),
            removed("params.py", "Option.help", "    help: str | None", 0).foldable(),
        ],
        allowed: vec![
            want("params.py", "Parameter", "class Parameter:", 0),
            want("params.py", "Argument", "class Argument(Parameter):", 0),
            want("params.py", "Option", "class Option(Parameter):", 0),
            want(
                "params.py",
                "Parameter.__init__",
                "    def __init__(self, name, help=None):",
                0,
            ),
            want(
                "params.py",
                "Argument.__init__",
                "    def __init__(self, name, help=None):",
                1,
            ),
            want(
                "params.py",
                "Option.__init__",
                "    def __init__(self, name, help=None):",
                2,
            ),
            want("params.py", "Parameter.help", assign, 0),
            removed("params.py", "Argument.help", assign, 0),
            removed("params.py", "Option.help", assign, 1),
        ],
        ..Shape::default()
    }
}

const DATACLASS_HEAD: &str = "from dataclasses import dataclass\n\n\n@dataclass\nclass Parameter:\n    name: str = \"\"\n\n\n@dataclass\nclass Option(Parameter):\n    help: str | None = None\n";

// A new dataclass base for Option. When it puts `name` before `help`, the positional
// constructor of Option changes for its caller; when it keeps the order, nothing does.
fn new_dataclass_base(name: &'static str, reorders: bool) -> Shape {
    let base_body = if reorders {
        "    help: str | None = None\n    name: str = \"\"\n"
    } else {
        "    name: str = \"\"\n    help: str | None = None\n"
    };
    let base =
        format!("from dataclasses import dataclass\n\n\n@dataclass\nclass Option:\n{base_body}");
    let option = want("params.py", "Option", "@dataclass", 1);
    Shape {
        name,
        base: files(&[
            ("params.py", &base),
            (
                "make.py",
                "from params import Option\n\n\ndef make():\n    return Option(\"text\", \"n\")\n",
            ),
        ]),
        change: files(&[("params.py", DATACLASS_HEAD)]),
        expected: vec![
            option,
            removed("params.py", "Option.name", "    name: str = \"\"", 0).foldable(),
        ],
        allowed: vec![
            want("params.py", "Parameter", "@dataclass", 0),
            want("params.py", "Parameter.name", "    name: str = \"\"", 0),
            want("params.py", "Option.help", "    help: str | None = None", 0),
            removed("params.py", "Option.help", "    help: str | None = None", 0),
        ],
        reached_by: if reorders {
            vec![(want("params.py", "Option", "@dataclass", 1), "make")]
        } else {
            Vec::new()
        },
        ..Shape::default()
    }
}

/// The same field name lifted in two files; `reversed_names` gives the first source the
/// later file name, so the files sort and are read in the other order.
fn several_sources(reversed_names: bool) -> Shape {
    let names = if reversed_names {
        ["m_b.py", "m_a.py"]
    } else {
        ["m_a.py", "m_b.py"]
    };
    let (mut base, mut change, mut expected, mut allowed) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (nth, (role, path)) in ["first", "second"].into_iter().zip(names).enumerate() {
        let (module_base, module_head) = lifted_module(false, false);
        let lead = "VERSION = 1\n\n\n".repeat(nth);
        let module = path.trim_end_matches(".py");
        base.push((path.to_string(), format!("{lead}{module_base}")));
        change.push((path.to_string(), format!("{lead}{module_head}")));
        base.push((format!("use_{module}.py"), readers_of(module)));
        expected.extend(lift_expected(path).into_iter().map(|w| w.labelled(role)));
        allowed.extend(lifted_allowed(path, false, false));
    }
    Shape {
        name: "several sources",
        base,
        change,
        expected,
        allowed,
        ..Shape::default()
    }
}

// A whole-file rename that carries the lift: old_params.py is params.py in the head.
fn renamed_with_a_lift() -> Shape {
    let (base, head) = lifted_module(false, false);
    Shape {
        name: "whole-file rename",
        base: files(&[
            ("old_params.py", &base),
            ("page.py", &readers_of("old_params")),
        ]),
        change: files(&[("params.py", &head), ("page.py", &readers_of("params"))]),
        deleted: vec!["old_params.py".to_string()],
        expected: vec![
            want("params.py", "Parameter.help", "    help: str | None", 0),
            removed("old_params.py", "Argument.help", "    help: str | None", 0).foldable(),
            removed("old_params.py", "Option.help", "    help: str | None", 1).foldable(),
        ],
        allowed: lifted_allowed("params.py", false, false),
        ..Shape::default()
    }
}

/// One function name defined in two files, both changed, each with a caller of its own.
fn same_name_in_two_files() -> Shape {
    Shape {
        name: "same name, two files",
        base: files(&[
            (
                "a.py",
                "def render(x):\n    return x + 1\n\n\ndef keep(x):\n    return x\n",
            ),
            ("b.py", "def render(x):\n    return x + 2\n"),
            (
                "c.py",
                "from a import render\n\n\ndef use_a():\n    return render(1)\n",
            ),
            (
                "d.py",
                "from b import render\n\n\ndef use_b():\n    return render(1)\n",
            ),
        ]),
        change: files(&[
            (
                "a.py",
                "def render(x):\n    return x + 10\n\n\ndef keep(x):\n    return x\n",
            ),
            ("b.py", "def render(x):\n    return x + 20\n"),
        ]),
        expected: vec![
            Want {
                label: "a.render".to_string(),
                ..want("a.py", "render", "def render(x):", 0)
            },
            Want {
                label: "b.render".to_string(),
                ..want("b.py", "render", "def render(x):", 0)
            },
        ],
        ..Shape::default()
    }
}

/// One method name in two classes of one file, both changed, each reached through its own class.
fn same_name_in_two_classes() -> Shape {
    let base = "class Left:\n    def run(self):\n        return 1\n\n\nclass Right:\n    def run(self):\n        return 2\n";
    let change = "class Left:\n    def run(self):\n        return 11\n\n\nclass Right:\n    def run(self):\n        return 12\n";
    let user = "from m import Left, Right\n\n\ndef go_left(item: Left):\n    return item.run()\n\n\ndef go_right(item: Right):\n    return item.run()\n";
    Shape {
        name: "same name, two classes",
        base: files(&[("m.py", base), ("use.py", user)]),
        change: files(&[("m.py", change)]),
        expected: vec![
            Want {
                label: "Left.run".to_string(),
                ..want("m.py", "run", "    def run(self):", 0)
            },
            Want {
                label: "Right.run".to_string(),
                ..want("m.py", "run", "    def run(self):", 1)
            },
        ],
        allowed: vec![
            want("m.py", "Left", "class Left:", 0),
            want("m.py", "Right", "class Right:", 0),
        ],
        ..Shape::default()
    }
}

/// `per_file` small functions in each of `files` modules, each called from a module of its
/// own and each body changed. The modules are named in reverse order when `reversed_names`.
fn many_functions(files: usize, per_file: usize, reversed_names: bool) -> Shape {
    let module = |file: usize| {
        let at = if reversed_names {
            files - 1 - file
        } else {
            file
        };
        format!("m{at:02}")
    };
    let function = |file: usize, k: usize| format!("fn_{file}_{k}");
    let (mut base, mut change, mut expected) = (Vec::new(), Vec::new(), Vec::new());
    for file in 0..files {
        let body = |step: usize| -> String {
            (0..per_file)
                .map(|k| {
                    format!(
                        "def {}(x):\n    return x + {k}{}\n\n\n",
                        function(file, k),
                        if step == 0 { "" } else { " + 1" }
                    )
                })
                .collect()
        };
        let path = format!("{}.py", module(file));
        base.push((path.clone(), body(0)));
        change.push((path.clone(), body(1)));
        let names: Vec<String> = (0..per_file).map(|k| function(file, k)).collect();
        let callers: String = (0..per_file)
            .map(|k| {
                format!(
                    "def use_{file}_{k}():\n    return {}(1)\n\n\n",
                    function(file, k)
                )
            })
            .collect();
        base.push((
            format!("use_{file:02}.py"),
            format!(
                "from {} import {}\n\n\n{callers}",
                module(file),
                names.join(", ")
            ),
        ));
        for k in 0..per_file {
            expected.push(Want {
                label: function(file, k),
                ..want(
                    &path,
                    &function(file, k),
                    &format!("def {}(x):", function(file, k)),
                    0,
                )
            });
        }
    }
    Shape {
        name: "many functions",
        base,
        change,
        expected,
        ..Shape::default()
    }
}

#[test]
fn a_field_pulled_up_to_a_base_is_accounted() {
    check(&pulled_up());
}

#[test]
fn a_field_moved_to_a_sibling_class_is_accounted() {
    check(&moved_to_a_sibling());
}

#[test]
fn a_field_pushed_down_to_a_subclass_is_accounted() {
    check(&pushed_down());
}

// fj#486: the field is in the base now; the answer names it there, not only inside
// the class row that happens to span its line.
#[test]
fn a_bare_annotation_lifted_into_an_existing_base_is_named_at_its_head_place() {
    check(&bare_lift("annot", false, false));
}

#[test]
fn a_lift_that_keeps_an_option_init_is_named_at_its_head_place() {
    check(&bare_lift("annot+option_init", true, false));
}

#[test]
fn a_lift_that_keeps_an_argument_init_is_named_at_its_head_place() {
    check(&bare_lift("annot+argument_init", false, true));
}

#[test]
fn the_lift_of_the_real_case_names_the_field_at_its_head_place() {
    check(&click_shape());
}

#[test]
fn a_new_dataclass_base_that_reorders_the_constructor_shows_the_class_and_its_caller() {
    check(&new_dataclass_base("dataclass reorder", true));
}

#[test]
fn a_new_dataclass_base_that_keeps_the_constructor_order_is_accounted() {
    check(&new_dataclass_base("dataclass keep", false));
}

#[test]
fn a_whole_file_rename_that_carries_a_lift_is_accounted() {
    check(&renamed_with_a_lift());
}

#[test]
fn same_named_functions_in_two_files_are_accounted() {
    check(&same_name_in_two_files());
}

#[test]
fn same_named_methods_in_two_classes_of_one_file_are_accounted() {
    check(&same_name_in_two_classes());
}

#[test]
fn forty_changed_functions_over_eight_files_are_accounted() {
    check(&many_functions(8, 5, false));
}

// More changed definitions than the shed entry names (40): the rest are only counted.
#[test]
fn definitions_past_the_names_the_shed_entry_holds_are_accounted() {
    check(&many_functions(10, 5, false));
}

fn outcome_map(shape: &Shape, run: &Run) -> BTreeMap<String, &'static str> {
    shape
        .expected
        .iter()
        .zip(&run.verdict.outcomes)
        .map(|(want, (_, outcome))| (want.label.clone(), outcome.kind()))
        .collect()
}

/// `make(reversed_names)` is accounted the same whatever the file names sort as and
/// whatever order its files are added in.
fn assert_account_is_order_free(make: impl Fn(bool) -> Shape) {
    let mut maps = Vec::new();
    for (reversed_names, reversed_adds) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        let shape = make(reversed_names);
        let tmp = TempDir::new().expect("tempdir");
        build(tmp.path(), &shape, reversed_adds);
        let runs = runs(tmp.path(), &shape);
        assert_accounted(shape.name, &runs);
        let wide = runs
            .iter()
            .find(|r| r.at == format!("{WHOLE} tokens"))
            .expect("the wide run");
        maps.push((
            format!("names reversed: {reversed_names}, added reversed: {reversed_adds}"),
            outcome_map(&shape, wide),
        ));
    }
    for (variant, map) in &maps[1..] {
        assert_eq!(
            map, &maps[0].1,
            "{variant} accounts for the definitions otherwise than {}",
            maps[0].0
        );
    }
}

#[test]
fn the_account_does_not_depend_on_file_names_or_the_order_files_are_added() {
    assert_account_is_order_free(|reversed| many_functions(4, 4, reversed));
}

#[test]
fn a_field_lifted_in_several_sources_is_accounted_in_either_file_order() {
    assert_account_is_order_free(several_sources);
}

#[test]
fn a_definition_the_change_does_not_touch_is_reported() {
    let mut shape = same_name_in_two_files();
    shape.expected.push(want("a.py", "keep", "def keep(x):", 0));
    let tmp = TempDir::new().expect("tempdir");
    build(tmp.path(), &shape, false);
    let runs = runs(tmp.path(), &shape);
    let wide = runs
        .iter()
        .find(|r| r.at == format!("{WHOLE} tokens"))
        .expect("the wide run");
    let untouched = shape.ident(&shape.expected[2]);
    assert!(
        wide.verdict
            .outcomes
            .iter()
            .any(|(ident, outcome)| *ident == untouched && *outcome == Outcome::Missing),
        "the untouched {untouched} is not reported missing: {:?}",
        wide.verdict.problems
    );
    assert!(
        wide.verdict.problems.iter().any(|p| p.contains("keep")),
        "{:?}",
        wide.verdict.problems
    );
    assert!(
        wide.verdict
            .outcomes
            .iter()
            .filter(|(ident, _)| *ident != untouched)
            .all(|(_, outcome)| *outcome != Outcome::Missing),
        "the touched definitions are named: {:?}",
        wide.verdict.outcomes
    );
}

fn account(before: &[Ident], listed: &[Ident], named: &[Ident], unnamed: usize) -> Account {
    Account {
        before: before.to_vec(),
        extents: BTreeMap::new(),
        listed: listed.to_vec(),
        named: named.to_vec(),
        unnamed,
    }
}

fn expect(idents: &[Ident]) -> Vec<Expected> {
    idents
        .iter()
        .map(|ident| Expected {
            ident: ident.clone(),
            may_fold: false,
        })
        .collect()
}

#[test]
fn a_definition_counted_twice_and_another_lost_with_equal_totals_is_refused() {
    let (a, b) = (Ident::new("a.py", "f", 1), Ident::new("b.py", "f", 1));
    let verdict = judge(
        &expect(&[a.clone(), b.clone()]),
        &[],
        &account(&[a.clone(), b.clone()], &[a.clone(), a.clone()], &[], 0),
    );
    assert!(
        verdict
            .problems
            .iter()
            .any(|p| p.contains("named twice after delivery")),
        "{:?}",
        verdict.problems
    );
    assert!(
        verdict
            .problems
            .iter()
            .any(|p| p.contains("counts 0 without a name")),
        "{:?}",
        verdict.problems
    );
}

#[test]
fn a_lost_definition_with_the_unnamed_count_short_by_one_is_refused() {
    let (a, b) = (Ident::new("a.py", "f", 1), Ident::new("b.py", "f", 1));
    let verdict = judge(
        &expect(&[a.clone(), b.clone()]),
        &[],
        &account(&[a.clone(), b.clone()], &[a], &[], 0),
    );
    assert!(
        verdict
            .problems
            .iter()
            .any(|p| p.contains("counts 0 without a name")),
        "{:?}",
        verdict.problems
    );
    assert_eq!(verdict.outcomes[1], (b, Outcome::Unnamed));
}

#[test]
fn a_correct_account_passes() {
    let a = Ident::new("a.py", "f", 1);
    let b = Ident::new("b.py", "f", 1);
    let c = Ident::new("b.py", "g", 9);
    let verdict = judge(
        &expect(&[a.clone(), b.clone(), c.clone()]),
        &[],
        &account(
            &[a.clone(), b.clone(), c.clone()],
            &[a.clone()],
            &[b.clone()],
            1,
        ),
    );
    assert!(verdict.problems.is_empty(), "{:?}", verdict.problems);
    assert_eq!(
        verdict.outcomes,
        vec![
            (a, Outcome::Shown),
            (b, Outcome::Named),
            (c, Outcome::Unnamed)
        ]
    );
}

fn folded_into_a_class() -> (Ident, Ident, Account) {
    let class = Ident::new("p.py", "Parameter", 1);
    let field = Ident::new("p.py", "help", 3);
    let mut account = account(&[class.clone()], &[class.clone()], &[], 0);
    account.extents.insert(
        class.clone(),
        Extent {
            end: 5,
            class: true,
        },
    );
    (class, field, account)
}

#[test]
fn a_definition_only_a_class_row_spans_is_refused_unless_it_may_fold() {
    let (class, field, account) = folded_into_a_class();
    let strict = judge(&expect(&[class.clone(), field.clone()]), &[], &account);
    assert!(
        strict
            .problems
            .iter()
            .any(|p| p.contains("only folded into")),
        "{:?}",
        strict.problems
    );
    let lenient = judge(
        &[
            Expected {
                ident: class.clone(),
                may_fold: false,
            },
            Expected {
                ident: field.clone(),
                may_fold: true,
            },
        ],
        &[],
        &account,
    );
    assert!(lenient.problems.is_empty(), "{:?}", lenient.problems);
    assert_eq!(lenient.outcomes[1], (field, Outcome::Folded(class)));
}

#[test]
fn a_removed_member_folds_into_the_present_definition_of_its_name() {
    let lifted = Ident::new("p.py", "help", 3);
    let gone = Ident::removed("q.py", "Option.help", 7);
    let mut account = account(&[lifted.clone()], &[lifted.clone()], &[], 0);
    account.extents.insert(
        lifted.clone(),
        Extent {
            end: 3,
            class: false,
        },
    );
    let verdict = judge(
        &[
            Expected {
                ident: lifted.clone(),
                may_fold: false,
            },
            Expected {
                ident: gone.clone(),
                may_fold: true,
            },
        ],
        &[],
        &account,
    );
    assert!(verdict.problems.is_empty(), "{:?}", verdict.problems);
    assert_eq!(verdict.outcomes[1], (gone, Outcome::Folded(lifted)));
}

#[test]
fn a_removed_definition_and_a_present_one_at_one_place_are_two() {
    let head = Ident::new("a.py", "f", 1);
    let base = Ident::removed("a.py", "f", 1);
    let verdict = judge(
        &expect(&[head.clone(), base.clone()]),
        &[],
        &account(&[head.clone(), base.clone()], &[head], &[], 0),
    );
    assert!(
        verdict
            .problems
            .iter()
            .any(|p| p.contains("counts 0 without a name") && p.contains("removed, base side")),
        "{:?}",
        verdict.problems
    );
}
