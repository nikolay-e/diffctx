//! The uses of changed names that no reader parses are searched in batches
//! bounded by the length of the pattern, so the `git grep` processes of a run do
//! not grow with the number of names, and every planted use is still named at its
//! line.

use std::collections::{BTreeMap, BTreeSet};

use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx_unclocked, init_repo, write};

const PER_KIND: usize = 50;
/// The numbers of every kind the small change edits; all the planted uses are of
/// these, and 8 is used by nothing.
const FEW: [usize; 5] = [1, 2, 8, 9, 49];

/// What a definition is used as, each kind by its own search.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Called,
    Pressed,
    Step,
    Ledger,
    Due,
    Short,
}
use Kind::{Called, Due, Ledger, Pressed, Short, Step};

const KINDS: [Kind; 6] = [Called, Pressed, Step, Ledger, Due, Short];

type Id = (Kind, usize);

fn letter(n: usize) -> char {
    char::from(b'a' + u8::try_from(n % 26).expect("a letter"))
}

fn name((kind, i): Id) -> String {
    let stem = match kind {
        Called => "ring_call",
        Pressed => "press_key",
        Step => "shell_step",
        Ledger => "export_ledger",
        Due => "total_due",
        Short => return format!("z{}{}", letter(i / 26), letter(i)),
    };
    // One name holds another whole.
    if (kind, i) == (Ledger, 9) {
        return format!("{}_all", name((Ledger, 8)));
    }
    // The part that differs comes first, so an alternation of the names shares
    // little and the patterns of one kind pass the length of one batch.
    let n = ((kind as usize * PER_KIND + i) * 7919 + 101) % (26 * 26 * 26);
    format!("{}{}{}_{stem}", letter(n / 676), letter(n / 26), letter(n))
}

/// The head of a name that a program completes at run time.
fn head(id: Id) -> String {
    let whole = name(id);
    whole[..=whole.rfind('_').expect("a qualified name")].to_string()
}

fn definitions(kind: Kind, edited: &dyn Fn(usize) -> bool) -> (&'static str, String) {
    let path = match kind {
        Called => "app/called.py",
        Pressed => "web/actions.js",
        Step => "scripts/lib.sh",
        Ledger => "app/jobs.py",
        Due => "app/views.py",
        Short => "app/short.py",
    };
    let text = (0..PER_KIND)
        .map(|i| {
            let (name, value) = (name((kind, i)), if edited(i) { 2 } else { 1 });
            match kind {
                Pressed => {
                    format!("export function {name}(el) {{\n  return el + {value};\n}}\n\n")
                }
                Step => format!("{name}() {{\n  echo {value}\n}}\n\n"),
                _ => format!("def {name}(x):\n    return x + {value}\n\n\n"),
            }
        })
        .collect();
    (path, text)
}

/// A caller of every definition that the tree resolves, so no answer comes from
/// the search for a name nothing is known of.
fn callers() -> [(&'static str, String); 3] {
    let every = |kinds: &[Kind], line: &dyn Fn(String) -> String| {
        kinds
            .iter()
            .flat_map(|&kind| (0..PER_KIND).map(move |i| (kind, i)))
            .map(|id| line(name(id)))
            .collect::<String>()
    };
    let python = every(&[Called, Ledger, Due, Short], &|n| format!("    {n}(1)\n"));
    let script = every(&[Pressed], &|n| format!("  actions.{n}(1);\n"));
    let shell = every(&[Step], &|n| format!("{n}\n"));
    [
        (
            "app/consumer.py",
            format!(
                "from app.called import *\nfrom app.jobs import *\nfrom app.views import *\n\
                 from app.short import *\n\n\ndef consume():\n{python}"
            ),
        ),
        (
            "web/consumer.js",
            format!(
                "import * as actions from \"./actions.js\";\n\n\
                 export function consume() {{\n{script}}}\n"
            ),
        ),
        (
            "scripts/run_all.sh",
            format!("#!/bin/sh\n. ./lib.sh\n{shell}"),
        ),
    ]
}

/// A line of a file the change does not touch, each `~` standing for the next of
/// its names and each `^` for the head of one.
enum Line {
    /// The answer lists every name of the line at it.
    Use(&'static str, &'static [Id]),
    /// Text that uses none of its names.
    Prose(&'static str, &'static [Id]),
    Plain(&'static str),
}
use Line::{Plain, Prose, Use};

#[derive(Clone, Copy)]
enum Layout {
    Lines,
    Crlf,
    NoFinalNewline,
}

const NAMERS: &[(&str, Layout, &[Line])] = &[
    (
        "ops/panel.ahk",
        Layout::NoFinalNewline,
        &[
            Prose("; ~ is only mentioned here", &[(Called, 8)]),
            Use("first := ~(1)", &[(Called, 1)]),
            Use("nested := ~(2)", &[(Called, 2)]),
            Use("both := ~(~(3))", &[(Called, 9), (Called, 49)]),
        ],
    ),
    (
        "web/page.j2",
        Layout::Lines,
        &[
            Use("<button onclick=\"~(this)\">one</button>", &[(Pressed, 1)]),
            Prose("<p>~ is prose here</p>", &[(Pressed, 8)]),
            Use(
                "<a onClick=\"~(1); ~(2)\">two</a>",
                &[(Pressed, 9), (Pressed, 49)],
            ),
        ],
    ),
    (
        "docs/notes.md",
        Layout::Lines,
        &[
            Plain("# Notes"),
            Prose("Call ~ by hand.", &[(Pressed, 8)]),
            Use(">>> ~(1)", &[(Pressed, 2)]),
        ],
    ),
    (
        "Makefile",
        Layout::Lines,
        &[
            Prose("# ~ runs nowhere", &[(Step, 8)]),
            Plain("first:"),
            Use("\t~ --all", &[(Step, 1)]),
            Plain("both:"),
            Use("\t~ && ~", &[(Step, 9), (Step, 49)]),
        ],
    ),
    (
        "app/launch.py",
        Layout::Lines,
        &[
            Plain("import subprocess"),
            Plain(""),
            Use("subprocess.run(\"~ --fast\", shell=True)", &[(Step, 2)]),
        ],
    ),
    (
        "config/jobs.yaml",
        Layout::Lines,
        &[
            Prose("# ~ has no job", &[(Ledger, 8)]),
            Use("job: ~", &[(Ledger, 1)]),
            Use("env: TF_VAR_~", &[(Ledger, 9)]),
            Use("entry: app.jobs:~", &[(Ledger, 49)]),
        ],
    ),
    (
        "web/register.js",
        Layout::Crlf,
        &[
            Use("register(\"~\");", &[(Ledger, 2)]),
            Use("run(\"^\" + kind);", &[(Ledger, 1)]),
        ],
    ),
    (
        "templates/order.html",
        Layout::Lines,
        &[
            Plain("<ul>"),
            Use("  <li>{{ order.~() }}</li>", &[(Due, 1)]),
            Use(
                "  <li>{{ order.~() }} of {{ order.~() }}</li>",
                &[(Due, 9), (Due, 49)],
            ),
            Prose("  <li>~ is prose</li>", &[(Due, 8)]),
            Plain("</ul>"),
        ],
    ),
    (
        "templates/row.erb",
        Layout::Lines,
        &[Use("<%= helpers.~() %>", &[(Due, 2)])],
    ),
    (
        "app/dispatch.py",
        Layout::Lines,
        &[
            Plain("from app import short"),
            Plain(""),
            Plain(""),
            Plain("def dispatch(table):"),
            Prose("    label = \"~ items\"", &[(Short, 8)]),
            Use("    getattr(short, \"~\")(1)", &[(Short, 1)]),
            Use("    table[\"~\"](2)", &[(Short, 2)]),
            Use(
                "    table[\"~\"](table[\"~\"](3))",
                &[(Short, 9), (Short, 49)],
            ),
        ],
    ),
];

fn filled(text: &str, names: &[Id]) -> String {
    let mut ids = names.iter();
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '~' => out.push_str(&name(*ids.next().expect("a name for the mark"))),
            '^' => out.push_str(&head(*ids.next().expect("a name for the mark"))),
            c => out.push(c),
        }
    }
    out
}

fn namers() -> impl Iterator<Item = (&'static str, String)> {
    NAMERS.iter().map(|(path, layout, lines)| {
        let end = if matches!(layout, Layout::Crlf) {
            "\r\n"
        } else {
            "\n"
        };
        let mut text = lines
            .iter()
            .map(|line| match line {
                Use(text, names) | Prose(text, names) => filled(text, names),
                Plain(text) => (*text).to_string(),
            })
            .collect::<Vec<_>>()
            .join(end);
        if !matches!(layout, Layout::NoFinalNewline) {
            text.push_str(end);
        }
        (*path, text)
    })
}

/// Name to the (file, line) pairs the answer lists for it.
type Uses = BTreeMap<String, BTreeSet<(String, u64)>>;

fn planted() -> Uses {
    let mut uses = Uses::new();
    for (path, _, lines) in NAMERS {
        for (number, line) in (1..).zip(lines.iter()) {
            if let Use(_, names) = line {
                for id in *names {
                    uses.entry(name(*id))
                        .or_default()
                        .insert(((*path).to_string(), number));
                }
            }
        }
    }
    uses
}

struct Answer {
    changed: BTreeSet<String>,
    uses: Uses,
    searches: usize,
}

/// The impact answer for a change of the body of every definition `edited`
/// picks, and the `git grep` processes the run started.
fn answer(edited: &dyn Fn(usize) -> bool) -> Answer {
    let repo = TempDir::new().expect("tempdir");
    let outside = TempDir::new().expect("tempdir");
    let root = repo.path();
    let trace = outside.path().join("trace.json");
    init_repo(root);
    for (path, text) in callers().into_iter().chain(namers()) {
        write(root, path, &text);
    }
    for (message, edited) in [
        ("base", &(|_| false) as &dyn Fn(usize) -> bool),
        ("change", edited),
    ] {
        for kind in KINDS {
            let (path, text) = definitions(kind, edited);
            write(root, path, &text);
        }
        commit_all(root, message);
    }
    let out = diffctx_unclocked()
        .current_dir(root)
        .env("DIFFCTX_CACHE_DIR", outside.path().join("cache"))
        .env("GIT_TRACE2_EVENT", &trace)
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "--unfold"])
        .args(["--budget", "1000000", "-f", "json", "-q"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("impact JSON");
    let mut changed = BTreeSet::new();
    let mut uses = Uses::new();
    for definition in doc["definitions"].as_array().expect("definitions") {
        let symbol = definition["symbol"].as_str().expect("a symbol").to_string();
        for file in definition["missed_in"].as_array().into_iter().flatten() {
            let path = file["path"].as_str().expect("a path");
            for line in file["lines"].as_array().into_iter().flatten() {
                uses.entry(symbol.clone())
                    .or_default()
                    .insert((path.to_string(), line.as_u64().expect("a line")));
            }
        }
        changed.insert(symbol);
    }
    let searches = std::fs::read_to_string(&trace)
        .expect("a git trace")
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("a trace event"))
        .filter(|event| {
            event["event"] == "start"
                && event["argv"]
                    .as_array()
                    .is_some_and(|argv| argv.iter().any(|arg| arg == "grep"))
        })
        .count();
    Answer {
        changed,
        uses,
        searches,
    }
}

fn names_of(edited: &dyn Fn(usize) -> bool) -> BTreeSet<String> {
    KINDS
        .iter()
        .flat_map(|&kind| {
            (0..PER_KIND)
                .filter(|&i| edited(i))
                .map(move |i| name((kind, i)))
        })
        .collect()
}

/// Six shapes of search, of which only the literal pattern of 300 names passes
/// one batch, then the run's few other searches: about a dozen. A search per 40
/// names makes eight of each shape.
const MOST_SEARCHES: usize = 16;

#[test]
fn three_hundred_changed_names_are_searched_in_a_few_batches_and_every_use_is_named() {
    let all = |_| true;
    let answer = answer(&all);
    assert_eq!(answer.changed, names_of(&all));
    assert_eq!(answer.uses, planted());
    assert!(
        answer.searches <= MOST_SEARCHES,
        "{} git grep processes",
        answer.searches
    );
}

#[test]
fn thirty_of_the_same_names_are_named_at_the_same_lines() {
    let few = |i| FEW.contains(&i);
    let answer = answer(&few);
    assert_eq!(answer.changed, names_of(&few));
    assert_eq!(answer.uses, planted());
    assert!(
        answer.searches <= MOST_SEARCHES,
        "{} git grep processes",
        answer.searches
    );
}
