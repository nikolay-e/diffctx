// What the answer says it could not resolve, and what it can rule out
// (#505): an unknown is named, never read as nothing.

use std::path::Path;

use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx, diffctx_unclocked, fill, fill_steps, repo, write};

fn symbol_markdown(repo: &Path, name: &str) -> String {
    let out = diffctx_unclocked()
        .current_dir(repo)
        .args([".", "--symbol", name, "-q", "-f", "md"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8")
}

fn impact_markdown_within(repo: &Path, budget: &str) -> String {
    let out = diffctx_unclocked()
        .current_dir(repo)
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "--mode",
            "impact",
            "-q",
            // The suite asserts what is resolved and what is unknown, not what is folded.
            "--unfold",
            "-f",
            "md",
            "--budget",
            budget,
        ])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8")
}

fn impact_markdown(repo: &Path) -> String {
    let out = diffctx_unclocked()
        .current_dir(repo)
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "--mode",
            "impact",
            "-q",
            // The suite asserts what is resolved and what is unknown, not what is folded.
            "--unfold",
            "-f",
            "md",
        ])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8")
}

/// #389: `out = []; out.append(x)` appends to a list, whatever else defines
/// `append`. The same name through a `Report` is the caller, and through a
/// parameter nothing types it stays possible in a module that imports
/// `report`; a script that never does is no row, only a read in the gap.
#[test]
fn a_builtin_container_receiver_is_no_caller_of_a_same_named_method() {
    let report = |body: &str| {
        format!(
            "class Report:\n    def __init__(self):\n        self.lines = []\n\n    def append(self, text):\n        {body}\n"
        )
    };
    let base = report("self.lines.append(text)");
    let tmp = repo(
        &[
            ("report.py", &base),
            (
                "lists.py",
                "def collect(xs):\n    out = []\n    for x in xs:\n        out.append(x)\n    return out\n",
            ),
            (
                "built.py",
                "def gather():\n    acc = list()\n    acc.append(1)\n    return acc\n",
            ),
            (
                "writer.py",
                "from report import Report\n\n\ndef write():\n    r = Report()\n    r.append(\"x\")\n",
            ),
            (
                "loose.py",
                "import report\n\n\ndef emit(w):\n    w.append(\"y\")\n",
            ),
            ("stray.py", "def drain(w):\n    w.append(\"z\")\n"),
        ],
        &[("report.py", &report("self.lines.append(text.strip())"))],
    );
    let md = impact_markdown(tmp.path());
    assert!(md.contains("called from writer.py::write"), "{md}");
    assert!(md.contains("possibly called from loose.py::emit"), "{md}");
    assert!(!md.contains("lists.py"), "{md}");
    assert!(!md.contains("built.py"), "{md}");
    assert!(
        !md.contains("stray.py::"),
        "a script no import reaches is no row: {md}"
    );
    assert!(
        md.contains("possibly called from loose.py:5, stray.py:2"),
        "the gap names the read of a module that imports `report` and the script's, whose `drain` code outside the snapshot may call: {md}"
    );
}

/// #389 on TypeScript: `new Map()` is a `Map`, and its `get` is not
/// `PreferencesService.get`.
#[test]
fn a_ts_builtin_map_receiver_is_no_caller_of_get() {
    let service = |n: u32| {
        format!(
            "export class PreferencesService {{\n  get(key: string): number {{\n    return key.length + {n};\n  }}\n}}\n"
        )
    };
    let tmp = repo(
        &[
            ("prefs.ts", &service(1)),
            (
                "cache.ts",
                "const m = new Map<string, number>();\n\nexport function look(k: string) {\n  return m.get(k);\n}\n",
            ),
            (
                "use.ts",
                "import { PreferencesService } from './prefs';\n\nexport function read() {\n  const p = new PreferencesService();\n  return p.get('a');\n}\n",
            ),
        ],
        &[("prefs.ts", &service(2))],
    );
    let md = impact_markdown(tmp.path());
    assert!(md.contains("called from use.ts::read"), "{md}");
    assert!(!md.contains("cache.ts"), "{md}");
}

/// #399: `cart.total` through a parameter nothing types may read the
/// changed property or any other object's. Listing it was noise; dropping
/// it read as "nothing calls them". It is counted as not resolved.
#[test]
fn a_read_through_an_untyped_receiver_is_counted_not_dropped() {
    let cart =
        |n: u32| format!("class Cart:\n    @property\n    def total(self):\n        return {n}\n");
    let tmp = repo(
        &[
            ("cart.py", &cart(1)),
            (
                "app.py",
                "import cart\n\n\ndef checkout(cart):\n    return cart.total\n",
            ),
        ],
        &[("cart.py", &cart(2))],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("callers not resolved: 1 read(s) of `.total`"),
        "{md}"
    );
    assert!(!md.contains("nothing calls them"), "{md}");
    assert!(!md.contains("called from app.py"), "{md}");
    // Its reads are undetermined; its calls were searched whole.
    assert!(md.contains("no call found in the analysed scope"), "{md}");
}

/// A read and a call through the same untyped receiver (`if w.switch:
/// w.switch()`) is a possible caller of a module that imports the class's: the
/// call is named first, and the read stands beside it (gh#1242).
#[test]
fn a_call_beside_a_read_through_one_receiver_stays_a_possible_caller() {
    let engine = |n: u32| format!("class Engine:\n    def switch(self):\n        return {n}\n");
    let tmp = repo(
        &[
            ("engine.py", &engine(1)),
            (
                "client.py",
                "import engine\n\n\ndef run(w):\n    if w.switch:\n        return w.switch()\n",
            ),
        ],
        &[("engine.py", &engine(2))],
    );
    let md = impact_markdown(tmp.path());
    assert!(md.contains("possibly called from client.py::run"), "{md}");
    assert!(
        md.contains("possibly called from client.py:6; 1 read(s) of `.switch`"),
        "{md}"
    );
}

/// #427: a CI script feeds Python to the interpreter through a heredoc and
/// that code calls the function. Nothing reads embedded code, so the script
/// is named as not analysed; a script that only echoes the name is not.
#[test]
fn a_script_whose_embedded_code_names_the_symbol_is_named() {
    let tmp = repo(
        &[
            ("src/__init__.py", ""),
            (
                "src/seed_demo_data.py",
                "def seed_demo_data(n):\n    return list(range(n))\n",
            ),
            (
                "scripts/seed.sh",
                "#!/bin/sh\npython - <<'EOF'\nfrom src.seed_demo_data import seed_demo_data\nseed_demo_data(3)\nEOF\n",
            ),
            (
                "scripts/note.sh",
                "#!/bin/sh\necho \"run seed_demo_data after the migration\"\n",
            ),
            (
                "scripts/fmt.sh",
                "#!/bin/sh\npython3 - <<'PY'\n# seed_demo_data runs after this\nprint(\"seed_demo_data\")\nPY\n",
            ),
            (
                "tests/test_seed.py",
                "from src.seed_demo_data import seed_demo_data\n\n\ndef test_seed():\n    assert seed_demo_data(2) == [0, 1]\n",
            ),
        ],
        &[],
    );
    let md = symbol_markdown(tmp.path(), "seed_demo_data");
    assert!(md.contains("its embedded code is not analysed"), "{md}");
    assert!(md.contains("scripts/seed.sh"), "{md}");
    assert!(!md.contains("note.sh"), "{md}");
    assert!(!md.contains("fmt.sh"), "{md}");
    assert!(md.contains("called from tests/test_seed.py"), "{md}");
}

/// #393: the server config's only consumers name it by path, outside
/// Python: the entrypoint's command line and the Dockerfile that copies
/// it. A document or a comment that mentions it is no consumer.
#[test]
fn a_config_named_by_a_command_line_lists_where() {
    let conf = |n: u32| format!("workers = {n}\naccesslog = '-'\n");
    let tmp = repo(
        &[
            ("app/gunicorn_conf.py", &conf(2)),
            (
                "app/docker-entrypoint.sh",
                "#!/bin/sh\nexec gunicorn -c /app/gunicorn_conf.py \"src.app:server\"\n",
            ),
            (
                "app/Dockerfile",
                "FROM python:3.12\nCOPY gunicorn_conf.py docker-entrypoint.sh /app/\n",
            ),
            ("README.md", "Tune workers in app/gunicorn_conf.py.\n"),
            (
                "app/notes.sh",
                "#!/bin/sh\n# app/gunicorn_conf.py is read at boot\necho ok\n",
            ),
        ],
        &[("app/gunicorn_conf.py", &conf(4))],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("app/docker-entrypoint.sh:2 names app/gunicorn_conf.py"),
        "{md}"
    );
    assert!(
        md.contains("app/Dockerfile:2 names app/gunicorn_conf.py"),
        "{md}"
    );
    assert!(!md.contains("README.md"), "{md}");
    assert!(!md.contains("notes.sh"), "{md}");
    assert!(!md.contains("No resolved static callers"), "{md}");
}

/// #523: the settings and scripts that run a changed shell script by path,
/// absolute inside the repository or relative. A bare `lint.sh` names it
/// only while one file has that name.
#[test]
fn a_script_run_by_config_lists_the_entries_that_run_it() {
    let tmp = TempDir::new().expect("tempdir");
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let settings = format!(
        "{{\"hooks\": {{\"PreToolUse\": [\n  {{\"command\": \"{}/bin/guard.sh\"}},\n  {{\"command\": \"bin/lint.sh\"}}\n]}}}}\n",
        root.display()
    );
    fill(
        &root,
        &[
            (
                "bin/guard.sh",
                "#!/bin/bash\ncheck() { grep -q x <<<\"$1\"; }\ncheck \"$@\"\n",
            ),
            (
                "bin/lint.sh",
                "#!/bin/bash\nlint() { echo \"$1\"; }\nlint \"$@\"\n",
            ),
            ("other/lint.sh", "#!/bin/bash\necho other\n"),
            ("settings.json", &settings),
            (
                "package.json",
                "{\"scripts\": {\"guard\": \"./bin/guard.sh\"}}\n",
            ),
            ("tools/run.sh", "#!/bin/bash\nbash lint.sh\n"),
            (
                ".github/workflows/ci.yml",
                "on: push\njobs:\n  l:\n    runs-on: ubuntu-latest\n    steps:\n      - run: bash bin/lint.sh a\n",
            ),
        ],
        &[
            (
                "bin/guard.sh",
                "#!/bin/bash\ncheck() { grep -qi x <<<\"$1\"; }\ncheck \"$@\"\n",
            ),
            (
                "bin/lint.sh",
                "#!/bin/bash\nlint() { echo \"lint: $1\"; }\nlint \"$@\"\n",
            ),
        ],
    );
    let md = impact_markdown(&root);
    assert!(md.contains("settings.json:2 names bin/guard.sh"), "{md}");
    assert!(md.contains("settings.json:3 names bin/lint.sh"), "{md}");
    assert!(md.contains("package.json:1 names bin/guard.sh"), "{md}");
    assert!(
        md.contains(".github/workflows/ci.yml:6 names bin/lint.sh"),
        "{md}"
    );
    assert!(!md.contains("tools/run.sh"), "{md}");
}

/// #673, #682: a root file is named by a path that resolves to it in this
/// repository. Another tree's path ending in the same name, a row of data,
/// a transcript and an ignore file's entry name no consumer of its content.
#[test]
fn a_root_file_is_named_only_by_this_repositorys_path_to_it() {
    let tmp = TempDir::new().expect("tempdir");
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let check = format!(
        "#!/bin/sh\n[ -f \"$HOME/other-project/GUIDE.md\" ]\n[ -f {}/GUIDE.md ]\n",
        root.display()
    );
    let mut base: Vec<(String, String)> = vec![
        ("GUIDE.md".into(), "# demo\n".into()),
        (".gitignore".into(), "tmp/\n!GUIDE.md\n".into()),
        ("scripts/check.sh".into(), check),
        (
            "data/corpus.tsv".into(),
            "id\tpath\n1\t/home/someone/elsewhere/GUIDE.md\n".into(),
        ),
        (
            "Dockerfile".into(),
            "FROM alpine\nCOPY GUIDE.md /srv/\n".into(),
        ),
    ];
    for i in 1..=4 {
        base.push((
            format!("data/exports/Chat {i}"),
            "user: I updated GUIDE.md\nassistant: GUIDE.md looks fine\n".into(),
        ));
    }
    let base: Vec<(&str, &str)> = base.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
    fill(&root, &base, &[("GUIDE.md", "# demo\n\nmore\n")]);
    let md = impact_markdown(&root);
    assert!(md.contains("Dockerfile:2 names GUIDE.md"), "{md}");
    assert!(md.contains("scripts/check.sh:3 names GUIDE.md"), "{md}");
    assert!(!md.contains("check.sh:2"), "{md}");
    assert!(!md.contains("corpus.tsv"), "{md}");
    assert!(!md.contains("Chat "), "{md}");
    assert!(!md.contains(".gitignore"), "{md}");
    assert!(!md.contains("more"), "{md}");
}

/// #686, #609: a changed config's keys are searched as text, and the lines
/// naming them are listed as textual references. A key nobody names is said
/// to be searched; a file whose changed words are too common stays unfollowed.
#[test]
fn a_changed_configs_keys_are_searched_as_text() {
    let values = |n: u32| format!("db:\n  maxPoolSize: {n}\n  statementTimeoutMs: 500\n");
    let tmp = repo(
        &[
            ("deploy/values.yaml", &values(10)),
            (
                "deploy/templates/app.yaml",
                "env:\n  - name: POOL\n    value: {{ .Values.db.maxPoolSize }}\n",
            ),
            (
                "src/db.py",
                "def pool(cfg):\n    return cfg[\"db\"][\"maxPoolSize\"]\n",
            ),
            ("README.md", "Set maxPoolSize in deploy/values.yaml.\n"),
            ("deploy/other.yaml", "replicas: 2\n"),
            ("deploy/lonely.toml", "[cache]\nevictionWindowSec = 30\n"),
        ],
        &[
            ("deploy/values.yaml", &values(20)),
            ("deploy/other.yaml", "replicas: 3\n"),
            ("deploy/lonely.toml", "[cache]\nevictionWindowSec = 60\n"),
        ],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("src/db.py:2 names maxPoolSize (deploy/values.yaml)"),
        "{md}"
    );
    assert!(
        md.contains("deploy/templates/app.yaml:3 names maxPoolSize (deploy/values.yaml)"),
        "{md}"
    );
    assert!(!md.contains("README.md"), "{md}");
    assert!(md.contains("evictionWindowSec"), "{md}");
    assert!(md.contains("not followed"), "{md}");
    assert!(md.contains("deploy/other.yaml"), "{md}");
    let not_followed = md
        .lines()
        .find(|l| l.contains("not followed —"))
        .unwrap_or_default();
    assert!(!not_followed.contains("values.yaml"), "{md}");
    assert!(!not_followed.contains("lonely.toml"), "{md}");
}

/// Forgejo #109: a changed value another config spells is named, whatever
/// the key, block or flow style, and however the change rewrote it. A file
/// that spells another value, the same word as a key, or the selector in
/// prose is no reader.
#[test]
fn a_changed_selector_names_the_config_that_reads_it() {
    let alerts = |selector: &str| {
        format!(
            "groups:\n  - name: demo\n    rules:\n      - alert: DemoDown\n        expr: '{selector} == 0'\n"
        )
    };
    let bystanders: &[(&str, &str)] = &[
        (
            "app/dashboard.yaml",
            "panels:\n  - title: demo\n    query: 'up{job=\"demo\"}'\n",
        ),
        (
            "app/other.yaml",
            "job: demo\npanels:\n  - title: other\n    query: 'up{job=\"other\"}'\n",
        ),
        (
            "docs/alerts.md",
            "The alert fires when up{job=\"demo\"} is zero.\n",
        ),
    ];
    for after in [
        "up{job=\"demo\", pod=\"x\"}",
        "up{job=\"demo-eu\"}",
        "up{service=\"demo\"}",
    ] {
        let mut base: Vec<(&str, String)> = vec![("rules/alerts.yaml", alerts("up{job=\"demo\"}"))];
        base.extend(bystanders.iter().map(|(p, t)| (*p, (*t).to_string())));
        let base: Vec<(&str, &str)> = base.iter().map(|(p, t)| (*p, t.as_str())).collect();
        let changed = alerts(after);
        let tmp = repo(&base, &[("rules/alerts.yaml", &changed)]);
        let md = impact_markdown(tmp.path());
        assert!(
            md.contains(
                "app/dashboard.yaml:3 names [REDACTED:value of groups.rules.expr] (rules/alerts.yaml)"
            ),
            "{after}: {md}"
        );
        assert!(!md.contains("up{job=\"demo\"}"), "{after}: {md}");
        assert!(!md.contains("app/other.yaml"), "{after}: {md}");
        assert!(!md.contains("docs/alerts.md"), "{after}: {md}");
        assert!(!md.contains("not followed"), "{after}: {md}");
    }

    let tmp = repo(
        &[
            (
                "rules/alerts.yaml",
                "groups: [{name: demo, rules: [{alert: DemoDown, expr: 'up{job=\"demo\"} == 0'}]}]\n",
            ),
            (
                "app/dashboard.yaml",
                "panels: [{title: demo, query: 'up{job=\"demo\"}'}]\n",
            ),
        ],
        &[(
            "rules/alerts.yaml",
            "groups: [{name: demo, rules: [{alert: DemoDown, expr: 'up{job=\"demo\", pod=\"x\"} == 0'}]}]\n",
        )],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains(
            "app/dashboard.yaml:1 names [REDACTED:value of groups.rules.expr] (rules/alerts.yaml)"
        ),
        "{md}"
    );
    assert!(!md.contains("up{job=\"demo\"}"), "{md}");
    assert!(!md.contains("not followed"), "{md}");
}

/// Forgejo #109: a changed route in an `OpenAPI` document names the handler
/// that serves it though the two spell the parameter differently; a handler
/// of another path, a document of another prefix and a prose mention are no
/// readers.
#[test]
fn a_changed_openapi_path_names_the_handler_through_the_key_table() {
    let document = |widgets: &str| {
        format!(
            "openapi: 3.0.0\ninfo:\n  title: shop\n  version: 1.0.0\npaths:\n  /v1/gadgets:\n    get: {{}}\n{widgets}"
        )
    };
    let widgets = "  /v1/widgets/{id}:\n    get: {}\n";
    let before = document("");
    let after = document(widgets);
    let tmp = repo(
        &[
            ("docs/api.yaml", &before),
            (
                "cmd/server/main.go",
                "package main\n\nimport \"net/http\"\n\nfunc main() {\n\tmux := http.NewServeMux()\n\tmux.HandleFunc(\"/v1/gadgets\", func(w http.ResponseWriter, r *http.Request) {})\n\tmux.HandleFunc(\"/v1/widgets/{widget_id}\", func(w http.ResponseWriter, r *http.Request) {})\n\t_ = mux\n}\n",
            ),
            (
                "cmd/admin/main.go",
                "package main\n\nimport \"net/http\"\n\nfunc main() {\n\tmux := http.NewServeMux()\n\tmux.HandleFunc(\"/v1/gadgets/{gadget_id}\", func(w http.ResponseWriter, r *http.Request) {})\n\t_ = mux\n}\n",
            ),
            (
                "docs/legacy.yaml",
                "openapi: 3.0.0\ninfo:\n  title: legacy\n  version: 0.1.0\npaths:\n  /v2/widgets/{id}:\n    get: {}\n",
            ),
            ("README.md", "GET /v1/widgets/{id} lists the widgets.\n"),
        ],
        &[("docs/api.yaml", &after)],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("cmd/server/main.go:8 names route /v1/widgets/{} (docs/api.yaml)"),
        "{md}"
    );
    assert!(!md.contains("cmd/admin/main.go"), "{md}");
    assert!(!md.contains("docs/legacy.yaml"), "{md}");
    assert!(!md.contains("README.md"), "{md}");
    assert!(!md.contains("not followed"), "{md}");
}

/// #678, #391: a crate's integration test that runs its binary reaches
/// `main`, and through it what `main` calls.
#[test]
fn a_test_that_runs_the_binary_reaches_main() {
    let main = |word: &str| {
        format!(
            "fn greet(name: &str) -> String {{\n    format!(\"{word} {{name}}\")\n}}\n\nfn main() {{\n    let arg = std::env::args().nth(1).unwrap_or_default();\n    println!(\"{{}}\", greet(&arg));\n}}\n"
        )
    };
    let cli = "use std::process::Command;\n\n#[test]\nfn greets() {\n    let out = Command::new(env!(\"CARGO_BIN_EXE_tool\")).arg(\"x\").output().unwrap();\n    assert!(out.status.success());\n}\n";
    let tmp = repo(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/main.rs", &main("hello")),
            ("tests/cli.rs", cli),
        ],
        &[("src/main.rs", &main("hi"))],
    );
    let md = impact_markdown(tmp.path());
    assert!(!md.contains("no static test link"), "{md}");
    assert!(md.contains("tests/cli.rs"), "{md}");

    // Another binary's run reaches this one's `main` no more than before.
    let other = cli.replace("CARGO_BIN_EXE_tool", "CARGO_BIN_EXE_other");
    let tmp = repo(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/main.rs", &main("hello")),
            ("tests/cli.rs", &other),
        ],
        &[("src/main.rs", &main("hi"))],
    );
    let md = impact_markdown(tmp.path());
    assert!(!md.contains("tests/cli.rs"), "{md}");
}

/// R1: a word match is listed as text, never counted or rendered as a caller.
/// #681: a removed shell function whose name sits in another script's path and
/// argument is no caller, and the shell facts read that script whole, so it is
/// no textual row either: the cell found no use of the function in it.
/// Forgejo #115: a Python constant named by a shell variable in a template is
/// a textual row. A C# method called from another file is one too (the lexical
/// tier: no binding model reads C#). A resolved Python caller beside them
/// stays a caller.
#[test]
fn a_word_match_is_listed_as_text_never_as_a_caller() {
    let tmp = TempDir::new().unwrap();
    fill_steps(
        tmp.path(),
        &[&[
            (
                "bin/tool.sh",
                "#!/bin/sh\nusage() {\n  echo \"usage: tool <x>\"\n}\n[ $# -gt 0 ] || usage\n",
            ),
            (
                "hooks/cap.sh",
                "#!/bin/sh\ndir=$HOME/state/usage\nsome-cli /usage > \"$dir/out\"\n",
            ),
            ("ops/settings.py", "NAMESPACES = [\"a\", \"b\"]\n"),
            (
                "ops/run.sh.j2",
                "#!/bin/sh\nNAMESPACES=\"a b\"\nfor ns in $NAMESPACES; do echo \"$ns\"; done\n",
            ),
            (
                "src/Rates.cs",
                "class Rates {\n    public static int Rate() {\n        return 1;\n    }\n}\n",
            ),
            (
                "src/Invoice.cs",
                "class Invoice {\n    int Total() {\n        return Rates.Rate() * 3;\n    }\n}\n",
            ),
            ("core/tax.py", "def vat(x):\n    return x * 1.19\n"),
            (
                "core/cart.py",
                "from core.tax import vat\n\n\ndef checkout(x):\n    return vat(x)\n",
            ),
            (
                "core/report.py",
                "from operator import attrgetter\n\nby = attrgetter(\"vat\")\n",
            ),
        ]],
    );
    std::fs::remove_file(tmp.path().join("bin/tool.sh")).unwrap();
    write(
        tmp.path(),
        "ops/settings.py",
        "NAMESPACES = [\"a\", \"b\", \"c\"]\n",
    );
    write(
        tmp.path(),
        "src/Rates.cs",
        "class Rates {\n    public static int Rate() {\n        return 2;\n    }\n}\n",
    );
    write(
        tmp.path(),
        "core/tax.py",
        "def vat(x):\n    return x * 1.2\n",
    );
    commit_all(tmp.path(), "change");
    let md = impact_markdown(tmp.path());
    let json = impact_json(tmp.path());
    let section = "Named in code outside the diff (a textual match, not a resolved binding):";
    let (head, text) = md.split_once(section).unwrap_or_else(|| panic!("{md}"));
    assert!(head.contains("1 caller(s) outside the diff"), "{md}");
    // A language without a cell never claims a complete set: its definition
    // carries the gap that names it.
    let rates = json["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["path"] == "src/Rates.cs")
        .unwrap_or_else(|| panic!("{json}"));
    assert!(
        rates["gaps"]
            .as_array()
            .is_some_and(|gaps| gaps.iter().any(|g| g["kind"] == "not_modelled")),
        "{json}"
    );
    for row in ["ops/run.sh.j2", "src/Invoice.cs:"] {
        assert!(text.contains(row), "{row}: {md}");
    }
    assert!(!md.contains("hooks/cap.sh"), "{md}");
    // The row cites the line that spells the name, not its function's start.
    assert!(text.contains("src/Invoice.cs:3 names Rate"), "{md}");
    // gh#941: a string is not "a file whose references are not traced".
    assert!(
        text.contains("core/report.py:3 names vat (text, not traced as a reference)"),
        "{md}"
    );
    for shown_as_caller in ["hooks/cap.sh", "ops/run.sh.j2", "src/Invoice.cs"] {
        assert!(!head.contains(shown_as_caller), "{shown_as_caller}: {md}");
    }
    assert!(!md.contains("callers may be missing"), "{md}");
    assert!(!md.contains("Callers outside Python"), "{md}");
    assert!(head.contains("called from core/cart.py::checkout"), "{md}");
    let evidence: Vec<&str> = json["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["rows"].as_array().unwrap())
        .filter(|c| c["path"] == "src/Invoice.cs")
        .map(|c| c["standing"].as_str().unwrap())
        .collect();
    assert_eq!(evidence, ["name"], "{json}");
}

/// #430: eight changed Scala methods named `make` and `build`, each defined
/// in four objects, say one thing between them. They take one folded line,
/// and the function whose callers resolve keeps them. Scala has no binding
/// model; Rust's resolves the same shape (`tests/lane_rs.rs`).
#[test]
fn names_too_common_to_trace_fold_into_one_line() {
    let ty = |name: &str, n: u32, extra: &str| {
        format!(
            "package app\n\nobject {name} {{\n  def make(): Int = {n}\n  def build(): Int = {n} + 1\n{extra}}}\n"
        )
    };
    let a = |n: u32| ty("A", n, &format!("  def uniqueHelper(): Int = {n}\n"));
    let tmp = repo(
        &[
            (
                "src/app/Lib.scala",
                "package app\n\nobject Lib {\n  def entry(): Int = {\n    A.make() + B.make() + C.make() + D.make() + A.uniqueHelper()\n  }\n}\n",
            ),
            ("src/app/A.scala", &a(1)),
            ("src/app/B.scala", &ty("B", 2, "")),
            ("src/app/C.scala", &ty("C", 3, "")),
            ("src/app/D.scala", &ty("D", 4, "")),
            (
                "src/app/Main.scala",
                "package app\n\nobject Main {\n  def main(args: Array[String]): Unit = {\n    println(Lib.entry() + A.uniqueHelper())\n  }\n}\n",
            ),
        ],
        &[
            ("src/app/A.scala", &a(10)),
            ("src/app/B.scala", &ty("B", 20, "")),
            ("src/app/C.scala", &ty("C", 30, "")),
            ("src/app/D.scala", &ty("D", 40, "")),
        ],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("- 8 changed definition(s) with names too common to trace by name (scala names are not resolved here"),
        "{md}"
    );
    assert!(!md.contains("callers not resolved: `make`"), "{md}");
    assert!(
        md.contains("src/app/Main.scala:5 names uniqueHelper"),
        "{md}"
    );
    assert!(
        md.contains("src/app/Lib.scala:5 names uniqueHelper"),
        "{md}"
    );
    assert!(!md.contains("called from src/app/Main.scala"), "{md}");
}

/// A name defined in forty modules is "too common to trace" before any
/// definition is searched: a same-file call of each `run` is not a row per
/// definition, it is the noise the one folded line stands for.
#[test]
fn a_name_in_forty_modules_is_folded_before_any_definition_is_searched() {
    let modules: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("lib/mod{i}.rb"),
                format!(
                    "class Mod{i}\n  def run(arg)\n    arg + 1\n  end\n\n  def helper{i}(a)\n    run(a)\n  end\nend\n"
                ),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = modules
        .iter()
        .map(|(path, body)| (path.as_str(), body.as_str()))
        .collect();
    let tmp = repo(&files, &[]);
    let md = symbol_markdown(tmp.path(), "run");
    assert!(
        md.contains("- 40 changed definition(s) with names too common to trace by name (ruby names are not resolved here"),
        "{md}"
    );
    assert!(!md.contains("named only textually"), "{md}");
    assert!(!md.contains("callers not resolved: `run`"), "{md}");
    assert!(md.len() < 1000, "{md}");
}

/// What names a changed file by path is context, never at a caller's
/// expense: under a tight cap the same callers show with or without the
/// configs that name the file, its omitted-count line included.
#[test]
fn named_by_never_displaces_a_caller() {
    let lib = |n: u32| format!("def total(items):\n    return sum(items) * {n}\n");
    let callers: Vec<(String, String)> = (1..=6)
        .map(|i| {
            (
                format!("use{i}.py"),
                format!("from lib import total\n\n\ndef use{i}(x):\n    return total(x) + {i}\n"),
            )
        })
        .collect();
    let configs: Vec<(String, String)> = (1..=10)
        .map(|i| {
            (
                format!("jobs/run{i}.yml"),
                format!("steps:\n  - run: python lib.py --part {i}\n"),
            )
        })
        .collect();
    let base = |named: bool| {
        let mut files: Vec<(&str, &str)> = vec![("lib.py", "")];
        files.extend(callers.iter().map(|(p, c)| (p.as_str(), c.as_str())));
        if named {
            files.extend(configs.iter().map(|(p, c)| (p.as_str(), c.as_str())));
        }
        files
    };
    let (one, two) = (lib(1), lib(2));
    let build = |named: bool| {
        let mut files = base(named);
        files[0].1 = &one;
        repo(&files, &[("lib.py", &two)])
    };
    let (plain, named) = (build(false), build(true));
    for budget in ["120", "160", "200", "260", "400"] {
        let count = |md: &str| md.matches("called from use").count();
        let (a, b) = (
            impact_markdown_within(plain.path(), budget),
            impact_markdown_within(named.path(), budget),
        );
        assert_eq!(count(&a), count(&b), "budget {budget}:\n{a}\n---\n{b}");
    }
    let md = impact_markdown(named.path());
    assert!(md.contains("jobs/run1.yml:2 names lib.py"), "{md}");
}

fn impact_json(repo: &Path) -> serde_json::Value {
    let out = diffctx_unclocked()
        .current_dir(repo)
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "--mode",
            "impact",
            "-q",
            // The suite asserts what is resolved and what is unknown, not what is folded.
            "--unfold",
            "-f",
            "json",
        ])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("impact JSON")
}

/// #559: only the lines naming a file by path are searched for a changed
/// file outside code, so a config, template, query or stylesheet whose
/// content something reads is named as not followed, never a clean zero. A
/// document or a binary is found by its path alone, a comment edit reaches
/// no reader, and code keeps its callers' answer: each control stays empty.
#[test]
fn a_change_whose_readers_nothing_traces_is_named_never_a_clean_zero() {
    let untraced: &[(&str, &str, &str)] = &[
        ("settings.json", "{\"retries\": 3}\n", "{\"retries\": 5}\n"),
        ("app.toml", "[pool]\nsize = 4\n", "[pool]\nsize = 8\n"),
        (
            "web/index.html",
            "<div id=\"cart\"></div>\n",
            "<div id=\"basket\"></div>\n",
        ),
        (
            "ui/site.css",
            ".btn { color: red; }\n",
            ".button { color: red; }\n",
        ),
        (
            "Dockerfile",
            "FROM alpine\nENV PORT=80\n",
            "FROM alpine\nENV PORT=8080\n",
        ),
        ("mail/body.j2", "Hello {{ user }}\n", "Hello {{ name }}\n"),
        ("requirements.txt", "requests==2.31\n", "requests==2.32\n"),
        (
            "CMakeLists.txt",
            "add_compile_definitions(MAX_USERS=10)\n",
            "add_compile_definitions(MAX_USERS=20)\n",
        ),
    ];
    let reader = (
        "healer.py",
        "def blocked(wf):\n    return wf.get(\"synchronization\")\n",
    );
    for (path, before, after) in untraced {
        let tmp = repo(&[(path, before), reader], &[(path, after)]);
        let json = impact_json(tmp.path());
        assert_eq!(json["empty"], false, "{path}: {json}");
        let listed = json["coverage"]["unanalysed"]["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        // A page is read by the TypeScript cell now: a change outside its scripts
        // is code outside any tracked definition, still named and never a zero.
        let (reason, wording) = if *path == "web/index.html" {
            (
                "outside_definitions",
                "changed code outside any tracked definition",
            )
        } else {
            ("content_untraced", "not followed")
        };
        assert!(
            listed
                .iter()
                .any(|f| f["path"] == *path && f["reason"] == reason),
            "{path}: {json}"
        );
        let md = impact_markdown(tmp.path());
        assert!(md.contains(wording), "{path}: {md}");
        assert!(!md.contains("No resolved static callers"), "{path}: {md}");
    }

    // A removed key a script reads is that script's line, by text (#686).
    let tmp = repo(
        &[
            (
                "template.yaml",
                "spec:\n  synchronization:\n    mutexes:\n      - name: build\n  entrypoint: main\n",
            ),
            reader,
        ],
        &[("template.yaml", "spec:\n  entrypoint: main\n")],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("healer.py:2 names synchronization (template.yaml)"),
        "{md}"
    );
    assert!(!md.contains("not followed"), "{md}");

    let png_before = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01".to_vec();
    let mut png_after = png_before.clone();
    png_after.push(0x02);
    let png_before = String::from_utf8_lossy(&png_before).into_owned();
    let png_after = String::from_utf8_lossy(&png_after).into_owned();
    let controls: &[(&str, &str, &str)] = &[
        ("README.md", "# shop\n", "# shop\n\nVAT included.\n"),
        ("logo.png", &png_before, &png_after),
        (
            "ci.yaml",
            "jobs:\n  test:\n    run: make\n",
            "# the only job\njobs:\n  test:\n    run: make\n",
        ),
        (
            "lib.py",
            "def f():\n    return 1\n",
            "def f():\n    return 2\n",
        ),
    ];
    for (path, before, after) in controls {
        let tmp = repo(&[(path, before)], &[(path, after)]);
        let json = impact_json(tmp.path());
        assert_eq!(json["empty"], true, "{path}: {json}");
        assert!(json["coverage"]["unanalysed"].is_null(), "{path}: {json}");
    }
}

/// A Dockerfile and a configuration are traced by their cell inside and
/// between the files; what builds or applies them lies outside. Nothing
/// naming the file is a gap, never a clean zero; a workflow that builds it by
/// its path is the reader, and the answer names it instead.
#[test]
fn a_dockerfile_nothing_names_is_a_gap_and_one_a_workflow_builds_is_named() {
    let before = "FROM alpine\nENV PORT=80\n";
    let after = "FROM alpine\nENV PORT=8080\n";
    let unnamed = repo(&[("Dockerfile", before)], &[("Dockerfile", after)]);
    let json = impact_json(unnamed.path());
    assert_eq!(json["empty"], false, "{json}");
    assert!(
        json["coverage"]["unanalysed"]["items"]
            .as_array()
            .is_some_and(|files| files
                .iter()
                .any(|f| f["path"] == "Dockerfile" && f["reason"] == "content_untraced")),
        "{json}"
    );

    let built = repo(
        &[
            ("Dockerfile", before),
            (
                ".github/workflows/ci.yml",
                "jobs:\n  image:\n    steps:\n      - run: docker build -f Dockerfile .\n",
            ),
        ],
        &[("Dockerfile", after)],
    );
    let json = impact_json(built.path());
    assert!(
        json["named"]["by_path"]["items"]
            .as_array()
            .is_some_and(|rows| rows
                .iter()
                .any(|r| r["target"] == "Dockerfile" && r["path"] == ".github/workflows/ci.yml")),
        "{json}"
    );
    assert!(json["coverage"]["unanalysed"].is_null(), "{json}");
}

/// #563: a changed document is named by the config or code that reads it
/// by path. A document naming it — a prose mention, an address with an `@`,
/// even an `@AGENTS.md` import that loads it — is left out: on every edit of
/// the file the same line would repeat (#564).
#[test]
fn a_document_is_named_by_what_reads_it_not_by_other_documents() {
    let tmp = repo(
        &[
            ("AGENTS.md", "# Agents\nRule one.\n"),
            ("CLAUDE.md", "@AGENTS.md\n"),
            ("docs/guide.md", "# Guide\n"),
            ("refs.yaml", "docs: docs/guide.md\nagents: AGENTS.md\n"),
            ("NOTES.md", "Read docs/guide.md and AGENTS.md first.\n"),
            ("CONTACT.md", "Write to ops@AGENTS.md.\n"),
            ("tool.py", "def run():\n    return 1\n"),
            ("README.md", "Run tool.py to start.\n"),
        ],
        &[
            ("AGENTS.md", "# Agents\nRule two.\n"),
            ("docs/guide.md", "# Guide\nx\n"),
            ("tool.py", "def run():\n    return 2\n"),
        ],
    );
    let md = impact_markdown(tmp.path());
    for named in [
        "refs.yaml:1 names docs/guide.md",
        "refs.yaml:2 names AGENTS.md",
    ] {
        assert!(md.contains(named), "{named}: {md}");
    }
    for decoy in ["CLAUDE.md", "NOTES.md", "CONTACT.md", "README.md"] {
        assert!(!md.contains(decoy), "{decoy}: {md}");
    }
}

/// #538: a name five Java classes define is no reason to drop the call
/// inside the definition's own class: `findOne` calling `toReport` is that
/// class's call, and the test reaching `findOne` reaches it. A same-named
/// method in another class is never listed, and since Java's binding model
/// tells the five apart (#335), a private one leaves nothing unresolved.
#[test]
fn an_ambiguous_name_still_resolves_inside_its_own_file() {
    let service = |name: &str, body: &str| {
        format!(
            "package com.example;\n\npublic class {name} {{\n    public Report findOne(String id) {{ return toReport(id); }}\n    private Report toReport(String id) {{\n        return {body};\n    }}\n}}\n"
        )
    };
    let mut base: Vec<(String, String)> = vec![
        (
            "src/main/java/com/example/ReportService.java".into(),
            service("ReportService", "new Report(id)"),
        ),
        (
            "src/test/java/com/example/ReportServiceTest.java".into(),
            "package com.example;\n\nclass ReportServiceTest {\n    @Test\n    void findsOne() {\n        new ReportService().findOne(\"1\");\n    }\n}\n".into(),
        ),
    ];
    for other in ["Alpha", "Beta", "Gamma", "Delta"] {
        base.push((
            format!("src/main/java/com/example/{other}Service.java"),
            service(&format!("{other}Service"), "new Report(id)"),
        ));
    }
    let changed = service("ReportService", "new Report(id.trim())");
    let base: Vec<(&str, &str)> = base.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
    let tmp = repo(
        &base,
        &[("src/main/java/com/example/ReportService.java", &changed)],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("called from src/main/java/com/example/ReportService.java::findOne"),
        "{md}"
    );
    assert!(md.contains("ReportServiceTest.java"), "{md}");
    assert!(!md.contains("not resolved"), "{md}");
    assert!(!md.contains("AlphaService"), "{md}");
}

/// #566: a member a supertype, an interface or the runtime can call is not
/// one nothing calls. With no direct caller, each language's route is named
/// instead of a clean zero; a private helper, a free function and a method
/// with a direct caller keep the answer they had.
#[test]
fn a_member_only_dispatch_can_reach_is_named_never_dead() {
    let dispatched: &[(&str, &str, &str, &str)] = &[
        (
            "src/Square.java",
            "public class Square implements Shape {\n    @Override\n    public double area() {\n        return 1.0;\n    }\n}\n",
            "public class Square implements Shape {\n    @Override\n    public double area() {\n        return 2.0;\n    }\n}\n",
            "`Shape`",
        ),
        (
            "money.py",
            "class Money:\n    def __eq__(self, other):\n        return True\n",
            "class Money:\n    def __eq__(self, other):\n        return False\n",
            "`__eq__`",
        ),
        (
            "writer.go",
            "package main\n\ntype Upper struct{}\n\nfunc (u Upper) Write(p []byte) (int, error) {\n\treturn 1, nil\n}\n",
            "package main\n\ntype Upper struct{}\n\nfunc (u Upper) Write(p []byte) (int, error) {\n\treturn 2, nil\n}\n",
            "interface",
        ),
        (
            "html.ts",
            "export class HtmlRenderer implements Renderer {\n  render(x: number): string {\n    return `<b>${x}</b>`;\n  }\n}\n",
            "export class HtmlRenderer implements Renderer {\n  render(x: number): string {\n    return `<i>${x}</i>`;\n  }\n}\n",
            "`Renderer`",
        ),
        (
            "Worker.kt",
            "class Worker(val n: Int) : Runnable {\n    override fun run() {\n        println(n)\n    }\n}\n",
            "class Worker(val n: Int) : Runnable {\n    override fun run() {\n        println(n + 1)\n    }\n}\n",
            "`Runnable`",
        ),
    ];
    for (path, before, after, via) in dispatched {
        let tmp = repo(&[(path, before)], &[(path, after)]);
        let json = impact_json(tmp.path());
        assert_eq!(json["empty"], false, "{path}: {json}");
        let gaps = json["definitions"][0]["gaps"].as_array();
        assert!(
            gaps.is_some_and(|gaps| gaps.iter().any(|g| g["kind"] == "overridable"
                && g["via"].as_str().is_some_and(|v| v.contains(via)))),
            "{path}: {json}"
        );
    }

    let controls: &[(&str, &str, &str)] = &[
        (
            "src/Square.java",
            "public class Square implements Shape {\n    private double helper() {\n        return 1.0;\n    }\n}\n",
            "public class Square implements Shape {\n    private double helper() {\n        return 2.0;\n    }\n}\n",
        ),
        (
            "money.py",
            "class Money(Base):\n    def _helper(self):\n        return 1\n",
            "class Money(Base):\n    def _helper(self):\n        return 2\n",
        ),
        (
            "util.go",
            "package main\n\nfunc helper() int {\n\treturn 1\n}\n",
            "package main\n\nfunc helper() int {\n\treturn 2\n}\n",
        ),
        (
            "util.ts",
            "export function helper(): number {\n  return 1;\n}\n",
            "export function helper(): number {\n  return 2;\n}\n",
        ),
    ];
    for (path, before, after) in controls {
        let tmp = repo(&[(path, before)], &[(path, after)]);
        let json = impact_json(tmp.path());
        assert_eq!(json["empty"], true, "{path}: {json}");
    }

    let tmp = repo(
        &[
            (
                "shop/money.py",
                "class Money(Base):\n    def total(self):\n        return 1\n",
            ),
            (
                "shop/cart.py",
                "from shop.money import Money\n\n\ndef pay():\n    return Money().total()\n",
            ),
        ],
        &[(
            "shop/money.py",
            "class Money(Base):\n    def total(self):\n        return 2\n",
        )],
    );
    let json = impact_json(tmp.path());
    let total = &json["definitions"][0];
    assert!(
        total["rows"].as_array().is_some_and(|c| !c.is_empty()),
        "{json}"
    );
    assert!(total.get("gaps").is_none(), "{json}");
}

/// gh#736: a method of a `NamedTuple` (or a `TypedDict`, a `Generic`) overrides
/// nothing, so no call goes through that base and the answer never blames it.
/// With no caller the method is one nothing calls; a method of a class with a
/// real base keeps naming that base.
#[test]
fn a_typing_construct_is_no_dispatch_route_for_its_methods() {
    let class = |base: &str, body: u8| {
        format!(
            "from typing import NamedTuple\n\n\nclass Bundle({base}):\n    copies: int\n\n    def total(self):\n        def add(a):\n            return a + {body}\n        return add(1)\n"
        )
    };
    for base in ["NamedTuple", "typing.NamedTuple", "Generic[T]"] {
        let tmp = repo(
            &[("pkg/core.py", &class(base, 1))],
            &[("pkg/core.py", &class(base, 2))],
        );
        let json = impact_json(tmp.path());
        assert!(
            json["unlisted"]["no_caller"]["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|i| i["symbol"] == "total")),
            "{base}: {json}"
        );
        assert!(!json.to_string().contains("overridable"), "{base}: {json}");
    }
    let tmp = repo(
        &[("pkg/core.py", &class("Base", 1))],
        &[("pkg/core.py", &class("Base", 2))],
    );
    let json = impact_json(tmp.path());
    assert!(
        json["definitions"][0]["gaps"]
            .as_array()
            .is_some_and(|gaps| gaps.iter().any(|g| g["kind"] == "overridable"
                && g["via"].as_str().is_some_and(|v| v.contains("Base")))),
        "{json}"
    );
    // The names are Python's: a Java class extending a type of its own called
    // `Generic` keeps that route.
    let java = |body: u8| {
        format!(
            "public class Impl extends Generic {{\n    @Override\n    public int total() {{\n        return {body};\n    }}\n}}\n"
        )
    };
    let tmp = repo(
        &[("src/Impl.java", &java(1))],
        &[("src/Impl.java", &java(2))],
    );
    let json = impact_json(tmp.path());
    assert!(
        json["definitions"][0]["gaps"]
            .as_array()
            .is_some_and(|gaps| gaps.iter().any(|g| g["kind"] == "overridable"
                && g["via"].as_str().is_some_and(|v| v.contains("Generic")))),
        "{json}"
    );
}

/// #442: an edit that changes the code's tokens, the block a line sits in
/// or a string's content is never layout, so its callers are listed. Each
/// has a formatting look-alike that stays layout and says its callers were
/// not traced: a call's trailing comma beside a tuple's, a whole-body
/// reindent beside a dedent out of a loop, a `;` beside a line break after
/// `return`, quote style beside a Go rune, names reordered beside aliases
/// swapped, whitespace and blank lines between tokens beside whitespace in
/// a string.
#[test]
fn an_edit_a_formatter_cannot_make_is_never_layout() {
    let py = (
        "main.py",
        "from calc import tally\n\n\ndef run():\n    return tally([1])\n",
        "called from main.py::run",
    );
    let js = (
        "main.js",
        "import { tally } from './calc.js';\n\nexport function run() {\n  return tally(1);\n}\n",
        "called from main.js::run",
    );
    let loop_body =
        |inner: &str| format!("def tally(xs):\n    s = 0\n    for x in xs:\n{inner}    return s\n");
    let ret = |e: &str| format!("def tally(x):\n    return {e}\n");
    let fun = |body: &str| format!("export function tally(a, b) {{\n{body}}}\n");
    let semantic: Vec<(&str, String, String, (&str, &str, &str))> = vec![
        (
            "calc.py",
            loop_body("        if x:\n            s += x\n        s += 1\n"),
            loop_body("        if x:\n            s += x\n    s += 1\n"),
            py,
        ),
        (
            "calc.py",
            loop_body("        s += x\n\n        s += 1\n"),
            loop_body("        s += x\n\n    s += 1\n"),
            py,
        ),
        ("calc.py", ret("(x,)"), ret("(x)"), py),
        ("calc.py", ret("x in ('ab',)"), ret("x in ('ab')"), py),
        ("calc.py", ret("d[1,]"), ret("d[1]"), py),
        (
            "calc.py",
            "def tally():\n    return \"\"\"\n# Release v1\n\"\"\"\n".into(),
            "def tally():\n    return \"\"\"\n# Release v2\n\"\"\"\n".into(),
            py,
        ),
        (
            "calc.py",
            "def tally():\n    return \"\"\"\nkeep  two\n\"\"\"\n".into(),
            "def tally():\n    return \"\"\"\nkeep two\n\"\"\"\n".into(),
            py,
        ),
        (
            "calc.py",
            "def tally():\n    from m import A as B, C as D\n    return B() + D()\n".into(),
            "def tally():\n    from m import A as D, C as B\n    return B() + D()\n".into(),
            py,
        ),
        (
            "calc.js",
            fun("  return a;\n"),
            fun("  return\n    a;\n"),
            js,
        ),
        (
            "calc.js",
            fun("  return /a +/.test(a);\n"),
            fun("  return /a+/.test(a);\n"),
            js,
        ),
        (
            "calc.js",
            fun("  return a + ++b;\n"),
            fun("  return a++ + b;\n"),
            js,
        ),
        (
            "calc.js",
            fun("  return `\n    https://a.example/${a}\n  `;\n"),
            fun("  return `\n    https://b.example/${a}\n  `;\n"),
            js,
        ),
        (
            "calc.go",
            "package m\n\nfunc Tally() any {\n\treturn 'a'\n}\n".into(),
            "package m\n\nfunc Tally() any {\n\treturn \"a\"\n}\n".into(),
            (
                "main.go",
                "package m\n\nfunc Run() {\n\tTally()\n}\n",
                "called from main.go::Run",
            ),
        ),
        (
            "src/calc.rs",
            "pub fn tally() -> (i32,) {\n    (1,)\n}\n".into(),
            "pub fn tally() -> (i32,) {\n    (1)\n}\n".into(),
            (
                "src/main.rs",
                "mod calc;\n\nfn main() {\n    println!(\"{:?}\", calc::tally());\n}\n",
                "called from src/main.rs::main",
            ),
        ),
    ];
    for (path, before, after, (caller, caller_src, listed)) in &semantic {
        let tmp = repo(&[(path, before), (caller, caller_src)], &[(path, after)]);
        let md = impact_markdown(tmp.path());
        assert!(md.contains(listed), "{path}: {after:?}\n{md}");
        assert!(
            !md.contains("callers not traced"),
            "{path}: {after:?}\n{md}"
        );
    }
    for (before, after) in [
        ("a:\n  b: 1\n  d: 2\n", "a:\n  b: 1\nd: 2\n"),
        ("a: 1\nb: 2\n", "a:1\nb: 2\n"),
    ] {
        let tmp = repo(&[("schemas/s.yaml", before)], &[("schemas/s.yaml", after)]);
        let json = impact_json(tmp.path());
        let contracts = json["contracts"]["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            contracts.iter().any(|c| c["kind"] == "schema"),
            "{after:?}: {json}"
        );
    }

    let layout: Vec<(&str, String, String, (&str, &str, &str))> = vec![
        (
            "calc.py",
            loop_body("        s += x\n        s += 1\n"),
            "def tally(xs):\n  s = 0\n  for x in xs:\n    s += x\n    s += 1\n  return s\n".into(),
            py,
        ),
        ("calc.py", ret("g(x,)"), ret("g(x)"), py),
        ("calc.py", ret("x + 'a'"), ret("x + \"a\""), py),
        (
            "calc.py",
            ret("x"),
            "def tally(x):\n    return x   \n".into(),
            py,
        ),
        (
            "calc.py",
            "def tally(x):\n    y = x\n    return y\n".into(),
            "def tally(x):\n    # kept\n    y = x\n\n    return y\n".into(),
            py,
        ),
        (
            "calc.py",
            "def tally():\n    from m import C, A\n    return A() + C()\n".into(),
            "def tally():\n    from m import A, C\n    return A() + C()\n".into(),
            py,
        ),
        (
            "calc.py",
            ret("\"keep  two\""),
            "def tally(x):\n    return   \"keep  two\"\n".into(),
            py,
        ),
        ("calc.js", fun("  return a\n"), fun("  return a;\n"), js),
        (
            "calc.js",
            fun("  const c = a + b;\n  return c;\n"),
            fun("      const c = a + b;\n      return c;\n"),
            js,
        ),
    ];
    for (path, before, after, (caller, caller_src, listed)) in &layout {
        let tmp = repo(&[(path, before), (caller, caller_src)], &[(path, after)]);
        let json = impact_json(tmp.path());
        let skipped = json["unlisted"]["layout_only"]["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            skipped.iter().any(|s| s["path"] == *path),
            "{path}: {after:?}\n{json}"
        );
        let md = impact_markdown(tmp.path());
        assert!(!md.contains(listed), "{path}: {after:?}\n{md}");
        assert!(md.contains("callers not traced"), "{path}: {after:?}\n{md}");
        assert!(
            !md.contains("No resolved static callers"),
            "{path}: {after:?}\n{md}"
        );
    }
}

fn pack_json(repo: &Path, extra: &[&str], polls: Option<u64>) -> serde_json::Value {
    let mut cmd = diffctx();
    cmd.current_dir(repo)
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "-q",
            "-f",
            "json",
            "--timeout",
            "600",
        ])
        .args(extra);
    if let Some(n) = polls {
        cmd.env("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", n.to_string());
    }
    let out = cmd.output().expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("pack JSON")
}

/// #550: a run nothing limited carries no coverage block, so when the fit
/// to `--budget` cuts it the block is added afterwards and nobody counted
/// what the run read. Its `resources` stay the zeros the schema requires,
/// and `unknown` names them. A block the run wrote itself was measured and
/// names nothing; a run that fits has no block at all.
#[test]
fn a_coverage_block_added_by_the_fit_names_its_counts_unknown() {
    // Eight changed functions: 900 tokens fit a few of them with room on
    // both sides, so the envelope's own size (its latencies) cannot move
    // the cut to all or nothing.
    let calc = |k: u32| -> String {
        (0..8)
            .map(|i| {
                format!(
                    "def step_{i}(values):\n    total = 0\n    for value in values:\n        if value > {i}:\n            total += value * {i}\n        else:\n            total -= value\n    return total + {k}\n\n\n"
                )
            })
            .collect()
    };
    let tmp = repo(
        &[
            ("calc.py", &calc(1)),
            (
                "main.py",
                "import calc\n\n\ndef run(xs):\n    return [getattr(calc, f'step_{i}')(xs) for i in range(8)]\n",
            ),
        ],
        &[("calc.py", &calc(2))],
    );
    let cut = pack_json(tmp.path(), &["--budget", "900"], None);
    assert!(
        cut["fragments"].as_array().is_some_and(|f| !f.is_empty()),
        "{cut}"
    );
    let coverage = &cut["coverage"];
    assert!(
        coverage["limits"]
            .as_array()
            .is_some_and(|r| r.iter().any(|r| r == "selection_budget_exceeded")),
        "{cut}"
    );
    assert_eq!(
        coverage["unknown"],
        serde_json::json!(["resources"]),
        "{cut}"
    );
    assert!(coverage["resources"].is_object(), "{cut}");

    let measured = pack_json(tmp.path(), &[], Some(0));
    assert_eq!(measured["coverage"]["status"], "partial", "{measured}");
    assert!(measured["coverage"].get("unknown").is_none(), "{measured}");

    let whole = pack_json(tmp.path(), &[], None);
    assert!(whole.get("coverage").is_none(), "{whole}");
}

/// R2, Forgejo #114: a name no file defines but files spell is answered with
/// where they spell it, labelled a textual match; documents and data are not
/// readers; a name nothing spells keeps its error.
#[test]
fn a_name_nothing_defines_is_listed_where_files_spell_it() {
    let metric = "restic_last_success_seconds";
    let mut files: Vec<(String, String)> = vec![
        (
            "rules/backup.yaml".into(),
            format!("groups:\n  - rules:\n      - expr: time() - {metric} > 86400\n"),
        ),
        (
            "scripts/backup.sh".into(),
            format!("#!/bin/sh\necho \"{metric} $(date +%s)\"\n"),
        ),
        ("docs/notes.md".into(), format!("Watch {metric}.\n")),
        ("data/runs.csv".into(), format!("{metric},1\n")),
        (".gitignore".into(), format!("{metric}\n")),
        ("src/app.py".into(), "def other():\n    return 1\n".into()),
    ];
    for i in 0..13 {
        files.push((format!("zz/{i:02}.sh"), format!("echo {metric}\n")));
    }
    let base: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let tmp = repo(&base, &[]);
    let out = diffctx()
        .current_dir(tmp.path())
        .args([".", "--symbol", metric, "-q", "-f", "md"])
        .output()
        .expect("run diffctx");
    let md = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        md.starts_with(&format!(
            "diffctx impact for symbol {metric}: no definition found; named in 15 file(s) (a textual match, not a resolved binding):"
        )),
        "{md}"
    );
    assert!(md.contains("rules/backup.yaml:3"), "{md}");
    assert!(md.contains("scripts/backup.sh:2"), "{md}");
    for excluded in ["notes.md", "runs.csv", ".gitignore"] {
        assert!(!md.contains(excluded), "{excluded}: {md}");
    }
    assert!(md.contains("and 3 more"), "{md}");
    assert_eq!(
        md.lines().filter(|l| l.starts_with("  - ")).count(),
        13,
        "{md}"
    );

    let json = diffctx()
        .current_dir(tmp.path())
        .args([".", "--symbol", metric, "-q", "-f", "json"])
        .output()
        .expect("run diffctx");
    assert!(json.status.success());
    let doc: serde_json::Value = serde_json::from_slice(&json.stdout).expect("json");
    assert_eq!(doc["spelled"]["files"], 15, "{doc:#}");
    assert_eq!(
        doc["spelled"]["rows"][0]["path"], "rules/backup.yaml",
        "{doc:#}"
    );
    assert_eq!(doc["spelled"]["rows"][0]["line"], 3, "{doc:#}");

    let none = diffctx()
        .current_dir(tmp.path())
        .args([".", "--symbol", "no_such_function", "-q", "-f", "md"])
        .output()
        .expect("run diffctx");
    assert_eq!(none.status.code(), Some(1));
    assert_eq!(none.stdout, b"");
    assert_eq!(
        String::from_utf8_lossy(&none.stderr),
        "diffctx: no definition of \"no_such_function\" found\n"
    );
}

/// #542: `--symbol` reads the files that name the symbol, so a module over
/// the candidate size cap that subclasses it is a caller, and a test over
/// it that calls it is a test link. The facts read a test over the cap
/// whole, so one that calls only a caller links that caller and no hedge
/// about an unread file is printed; one that spells a caller's name only in a
/// comment or a string links nothing, and the caller reads untested. A comment
/// and a string in an over-cap file stay no caller.
#[test]
fn a_file_over_the_size_cap_that_names_the_symbol_is_read() {
    let pad = |what: &str, n: usize| -> String {
        (0..n)
            .map(|i| format!("\n\ndef {what}_{i}(x):\n    '''Padding {i} of a long module.'''\n    return x + {i}\n"))
            .collect()
    };
    let server = format!(
        "from pkg.base import StrictServer\n\n\nclass ChildServer(StrictServer):\n    def call_tool(self, name):\n        return name\n{}",
        pad("tool", 1500)
    );
    let notes = format!(
        "# StrictServer is the base every server extends.\nLABEL = \"StrictServer\"\n{}",
        pad("note", 1500)
    );
    let base_test = format!(
        "from pkg.base import StrictServer\n\n\ndef test_strict():\n    assert StrictServer().call_tool('a') == 'a'\n{}",
        pad("test_pad", 1500)
    );
    let child_test = format!(
        "from pkg.server import ChildServer\n\n\ndef test_child():\n    assert ChildServer().call_tool('a') == 'a'\n{}",
        pad("test_more", 1500)
    );
    let docs_test = format!(
        "# make is documented here, never called\nUSAGE = \"make builds one\"\n{}",
        pad("test_docs", 1500)
    );
    let tmp = repo(
        &[
            ("pkg/__init__.py", ""),
            (
                "pkg/base.py",
                "class StrictServer:\n    def call_tool(self, name):\n        return name\n",
            ),
            (
                "pkg/small.py",
                "from pkg.base import StrictServer\n\n\ndef make():\n    return StrictServer()\n\ndef build():\n    return StrictServer()\n",
            ),
            ("pkg/server.py", &server),
            ("pkg/notes.py", &notes),
            ("tests/test_base.py", &base_test),
            ("tests/test_child.py", &child_test),
            ("tests/test_docs.py", &docs_test),
            (
                "tests/test_unrelated.py",
                &format!("def make():\n    return 1\n{}", pad("other", 1500)),
            ),
            (
                "tests/test_unrelated.js",
                &format!(
                    "function build() {{}}\nconst small = 1;\n{}",
                    "// padding\n".repeat(11000)
                ),
            ),
        ],
        &[],
    );
    for big in [
        "pkg/server.py",
        "pkg/notes.py",
        "tests/test_base.py",
        "tests/test_child.py",
        "tests/test_docs.py",
    ] {
        let len = std::fs::metadata(tmp.path().join(big)).unwrap().len();
        assert!(len > 100_000, "{big} is {len} bytes, under the cap");
    }
    let md = symbol_markdown(tmp.path(), "StrictServer");
    assert!(md.contains("from pkg/server.py::ChildServer"), "{md}");
    assert!(
        md.contains(
            "called from tests/test_base.py::test_strict (4-5) — reachable from tests: tests/test_base.py"
        ),
        "{md}"
    );
    // The facts read the over-cap test whole: it is the test of the subclass, and no
    // hedge about an unread file is left to print.
    assert!(
        md.contains("pkg/server.py::ChildServer (4-4) — reachable from tests: tests/test_child.py"),
        "{md}"
    );
    assert!(!md.contains("was not read (over the size cap)"), "{md}");
    assert!(
        md.contains("called from pkg/small.py::make (4-5) — no static test link found\n"),
        "{md}"
    );
    assert!(
        !md.contains("pkg/notes.py") && !md.contains("test_unrelated"),
        "{md}"
    );
    assert!(!md.contains("not fully analysed"), "{md}");
}

/// #432: an Astro content entry is read by its collection's name, never
/// imported or named by path, so its readers were a clean zero. Each call
/// naming the collection is listed — split over lines, through
/// `getEntry`, or with a name computed at run time; the same call for
/// another collection, in a comment, in a string or outside the Astro
/// project lists nothing. An edit outside any collection keeps its zero.
#[test]
fn a_content_entry_lists_the_calls_reading_its_collection() {
    let base = [
        (
            "site/astro.config.mjs",
            "import { defineConfig } from 'astro/config';\n\nexport default defineConfig({});\n",
        ),
        (
            "site/src/content/projects/a.md",
            "---\ntitle: A\norder: 1\n---\n\nProject A.\n",
        ),
        (
            "site/src/content/posts/hello.md",
            "---\ntitle: Hello\n---\n\nHi.\n",
        ),
        (
            "site/src/pages/projects/[slug].astro",
            "---\nimport { getCollection } from 'astro:content';\n\nexport async function getStaticPaths() {\n  const projects = (await getCollection('projects')).sort((a, b) => a.data.order - b.data.order);\n  return projects.map((p) => ({ params: { slug: p.slug } }));\n}\n---\n<h1>Projects</h1>\n",
        ),
        (
            "site/src/pages/index.astro",
            "---\nimport { getCollection } from 'astro:content';\nconst all = await getCollection(\n  'projects',\n  ({ data }) => data.order > 0,\n);\n---\n<p>{all.length}</p>\n",
        ),
        (
            "site/src/pages/blog.astro",
            "---\nimport { getCollection } from 'astro:content';\nconst posts = await getCollection('posts');\n---\n<ul>{posts.map((p) => <li>{p.data.title}</li>)}</ul>\n",
        ),
        (
            "site/src/lib/featured.ts",
            "import { getEntry } from 'astro:content';\n\nexport async function featured() {\n  // getCollection('projects') is not called here\n  return getEntry('projects', 'a');\n}\n",
        ),
        (
            "site/src/lib/any.ts",
            "import { getCollection } from 'astro:content';\n\nexport const load = (name: string) => getCollection(name);\n",
        ),
        (
            "site/src/lib/label.ts",
            "export const hint = \"call getCollection('projects') to list them\";\n",
        ),
        (
            "tools/list.js",
            "export const all = () => getCollection('projects');\n",
        ),
        ("site/README.md", "# Site\n"),
    ];
    let tmp = repo(
        &base,
        &[(
            "site/src/content/projects/a.md",
            "---\ntitle: A\norder: 3\n---\n\nProject A.\n",
        )],
    );
    let md = impact_markdown(tmp.path());
    for listed in [
        "callers not traced: only documents changed, 4 read(s) by collection name",
        "site/src/pages/projects/[slug].astro:5 reads collection projects",
        "site/src/pages/index.astro:3 reads collection projects",
        "site/src/lib/featured.ts:5 reads collection projects",
        "site/src/lib/any.ts:3 reads a collection named at run time",
    ] {
        assert!(md.contains(listed), "{listed}\n{md}");
    }
    for decoy in ["blog.astro", "featured.ts:4", "label.ts", "tools/list.js"] {
        assert!(!md.contains(decoy), "{decoy}\n{md}");
    }
    assert!(!md.contains("No resolved static callers"), "{md}");
    let json = impact_json(tmp.path());
    assert_eq!(json["empty"], false, "{json}");
    assert_eq!(
        json["named"]["collections"]["items"]
            .as_array()
            .map(Vec::len),
        Some(4),
        "{json}"
    );

    let control = repo(&base, &[("site/README.md", "# Site\n\nA portfolio.\n")]);
    let json = impact_json(control.path());
    assert_eq!(json["empty"], true, "{json}");
    assert!(json["named"]["collections"].is_null(), "{json}");
}

/// #579: a call inside a long function is a call from that function. Its
/// chunk (`processA[7]`) was reported as the caller, and no test edge
/// reaches a chunk, so a function the tests drive read untested. The
/// function is the caller, with every call site and the test reach of its
/// own callers; a long function no test reaches stays untested, and a
/// short one is listed as before.
#[test]
fn a_call_in_a_long_function_is_the_function_s_call() {
    let steps = |n: usize| -> String {
        (0..n)
            .map(|i| format!("        total += step{i}(pending.size)\n"))
            .collect()
    };
    let helpers: String = (0..30)
        .map(|i| format!("    private fun step{i}(n: Int): Int = n + {i}\n"))
        .collect();
    let worker = format!(
        "package demo\n\nclass Worker(private val store: Store) {{\n    fun run() {{ processA(); processB() }}\n\n    fun processA(): Int {{\n        var total = 0\n        val pending =\n            (\n                store.findPending(2) +\n                    store.findMissing(2)\n            ).distinct()\n{}        total += store.findPending(1).size\n{}        return total\n    }}\n\n    fun processB(): Int {{\n        val xs = store.findPending(3)\n        return xs.size\n    }}\n\n    fun processC(): Int {{\n        var total = 0\n        val pending = store.findPending(4)\n{}        return total\n    }}\n\n{helpers}}}\n",
        steps(15),
        steps(15),
        steps(30),
    );
    let tmp = repo(
        &[
            (
                "src/main/kotlin/demo/Store.kt",
                "package demo\n\nclass Store {\n    fun findPending(limit: Int): List<Int> = (0 until limit).toList()\n\n    fun findMissing(limit: Int): List<Int> = (limit until 2 * limit).toList()\n}\n",
            ),
            ("src/main/kotlin/demo/Worker.kt", &worker),
            (
                "src/test/kotlin/demo/WorkerTest.kt",
                "package demo\n\nimport kotlin.test.Test\n\nclass WorkerTest {\n    @Test\n    fun runs() {\n        Worker(Store()).run()\n    }\n}\n",
            ),
        ],
        &[],
    );
    let md = symbol_markdown(tmp.path(), "findPending");
    let caller = |name: &str| {
        md.lines()
            .find(|l| l.contains(&format!("Worker.kt::{name}")))
            .unwrap_or_else(|| panic!("{name}\n{md}"))
            .to_string()
    };
    let a = caller("processA");
    assert!(a.contains("processA (6-"), "{md}");
    assert!(
        a.ends_with("reachable from tests: src/test/kotlin/demo/WorkerTest.kt::runs via run"),
        "{md}"
    );
    assert!(
        caller("processB")
            .ends_with("reachable from tests: src/test/kotlin/demo/WorkerTest.kt::runs via run"),
        "{md}"
    );
    let c = caller("processC");
    assert!(
        !c.contains("processC[") && !c.contains("reachable from tests"),
        "{md}"
    );
    assert!(!md.contains("processA["), "{md}");
    assert!(
        md.contains("3 caller(s) (heuristic model), 1 caller(s) without a static test link"),
        "{md}"
    );
}

/// #562: a Kotlin test reaching its subject through a helper,
/// `private fun client() = ApiClient(…)`, left `client().f()` with an
/// untyped receiver, so a function whose test came with it read "no
/// static test link". The helper's expression body types the receiver.
/// A helper returning another class with a method of the same name links
/// nothing, and a direct `ApiClient().f()` links as before.
#[test]
fn a_test_helper_s_expression_body_types_the_receiver() {
    let client = |body: &str| {
        format!("package demo\n\nclass ApiClient {{\n    fun ping(): Int = 1\n{body}}}\n")
    };
    let added = "\n    fun fetchListeningSummary(days: Int): List<Int> {\n        return (0 until days).toList()\n    }\n";
    let test = |helper: &str, call: &str| {
        format!(
            "package demo\n\nimport kotlin.test.Test\nimport kotlin.test.assertEquals\n\nclass ApiClientListeningTest {{\n{helper}\n    @Test\n    fun fetchesSummary() {{\n        assertEquals(30, {call}.fetchListeningSummary(30).size)\n    }}\n}}\n"
        )
    };
    let base = [
        ("app/src/main/java/demo/ApiClient.kt", client("")),
        (
            "app/src/main/java/demo/Other.kt",
            "package demo\n\nclass Other {\n    fun fetchListeningSummary(days: Int): List<Int> = listOf(days)\n}\n".to_string(),
        ),
        (
            "app/src/test/java/demo/PingTest.kt",
            "package demo\n\nimport kotlin.test.Test\n\nclass PingTest {\n    @Test\n    fun pings() {\n        ApiClient().ping()\n    }\n}\n".to_string(),
        ),
    ];
    let base: Vec<(&str, &str)> = base.iter().map(|(p, c)| (*p, c.as_str())).collect();
    let run = |helper: &str, call: &str| {
        let after = client(added);
        let test = test(helper, call);
        let tmp = repo(
            &base,
            &[
                ("app/src/main/java/demo/ApiClient.kt", &after),
                ("app/src/test/java/demo/ApiClientListeningTest.kt", &test),
            ],
        );
        impact_markdown(tmp.path())
    };
    for (helper, call) in [
        (
            "    private fun client(path: String = \"/\") = ApiClient()\n",
            "client()",
        ),
        ("", "ApiClient()"),
    ] {
        let md = run(helper, call);
        assert!(!md.contains("without a static test link"), "{call}\n{md}");
    }
    let md = run("    private fun other() = Other()\n", "other()");
    assert!(
        md.contains("1 changed definition(s) without a static test link"),
        "{md}"
    );
}

/// #505, #613: a zero needs a witness. A module a `CronWorkflow` runs by
/// name, and a function only an `.astro` page calls, read as "0 callers"
/// though impact never looked where they are named. Now the config line is
/// named, and the page's template expression is read as code: the function
/// is called from it, through the import its frontmatter makes. A document
/// mentioning the name is no reader.
#[test]
fn a_name_spelled_where_nothing_is_traced_is_no_zero() {
    let infra = repo(
        &[
            (
                "controls/foo_check.py",
                "LIMIT = 5\n\n\ndef main():\n    print(\"checked\", LIMIT)\n",
            ),
            (
                "deploy/cron-foo-check.yaml",
                "kind: CronWorkflow\nspec:\n  workflowSpec:\n    arguments:\n      parameters:\n        - {name: control, value: foo_check}\n",
            ),
        ],
        &[(
            "controls/foo_check.py",
            "LIMIT = 7\n\n\ndef main():\n    print(\"checked\", LIMIT)\n",
        )],
    );
    let doc = impact_json(infra.path());
    assert!(
        doc["named"]["by_path"]["items"]
            .to_string()
            .contains("deploy/cron-foo-check.yaml"),
        "{doc:#}"
    );
    let site = repo(
        &[
            (
                "src/lib/dates.ts",
                "export function formatDate(d: Date): string {\n  return d.toISOString();\n}\n",
            ),
            (
                "src/pages/index.astro",
                "---\nimport { formatDate } from \"../lib/dates\";\n---\n<p>{formatDate(new Date())}</p>\n",
            ),
            ("README.md", "Uses formatDate for dates.\n"),
            (
                "src/lib/total.ts",
                "export function total(xs: number[]) {\n  return xs.length;\n}\n",
            ),
            ("data/labels.json", "{\"label\": \"total\"}\n"),
        ],
        &[
            (
                "src/lib/dates.ts",
                "export function formatDate(d: Date): string {\n  return d.toISOString().slice(0, 10);\n}\n",
            ),
            (
                "src/lib/total.ts",
                "export function total(xs: number[]) {\n  return xs.length + 0;\n}\n",
            ),
        ],
    );
    let doc = impact_json(site.path());
    assert_eq!(doc["empty"], false, "{doc:#}");
    let missed = doc["definitions"].to_string();
    assert!(missed.contains("src/pages/index.astro"), "{doc:#}");
    assert!(!missed.contains("README.md"), "{doc:#}");
    // A plain word in a data file is no reader of a function named `total`.
    assert!(!missed.contains("data/labels.json"), "{doc:#}");
    let dates = doc["definitions"]
        .as_array()
        .and_then(|d| d.iter().find(|d| d["symbol"] == "formatDate"))
        .unwrap_or_else(|| panic!("{doc:#}"));
    assert_eq!(dates["rows"][0]["path"], "src/pages/index.astro", "{doc:#}");
    assert_eq!(dates["rows"][0]["standing"], "resolved", "{doc:#}");
    let text = impact_markdown(site.path());
    assert!(
        text.contains("called from src/pages/index.astro:4"),
        "{text}"
    );
    assert!(!text.contains("callers may be missing"), "{text}");
}

/// A name too common to search as text is a hedge only while a file the engine did
/// not parse could spell it: a repository of Python files alone has none, and a
/// definition nothing in it calls is a complete zero; one script beside it is the
/// file that may.
#[test]
fn a_name_too_common_to_search_is_a_hedge_only_beside_an_unread_file() {
    let apply = |tail: &str| format!("def apply(cart):\n    return cart.base{tail}\n");
    let python_only = repo(
        &[("shop/discount.py", &apply(""))],
        &[("shop/discount.py", &apply(" - 1"))],
    );
    let doc = impact_json(python_only.path());
    assert_eq!(doc["definitions"], serde_json::json!([]), "{doc:#}");
    assert_eq!(doc["unlisted"]["no_caller"]["total"], 1, "{doc:#}");

    let with_script = repo(
        &[
            ("shop/discount.py", &apply("")),
            ("deploy.sh", "#!/bin/sh\necho deploy\n"),
        ],
        &[("shop/discount.py", &apply(" - 1"))],
    );
    let doc = impact_json(with_script.path());
    assert!(
        doc["definitions"][0]["gaps"]
            .to_string()
            .contains("name_unsearched"),
        "{doc:#}"
    );
    assert_eq!(
        doc["definitions"][0]["coverage"]["calls"]["complete"], false,
        "{doc:#}"
    );
}

/// A name the text search skips, handed as a string to a call of a file the engine
/// parsed, may be a reflective use no tree resolves: the zero keeps the hedge. The
/// same string inside a sentence reads as prose and leaves the zero complete.
#[test]
fn a_short_name_quoted_in_a_parsed_file_is_no_complete_zero() {
    let tax = |rate: u32| format!("def tax(amount):\n    return amount * {rate}\n");
    let hedged = |call: &str| {
        let case = repo(
            &[
                ("shop/price.py", &tax(2)),
                ("shop/hooks.py", &format!("def hook():\n    {call}\n")),
            ],
            &[("shop/price.py", &tax(3))],
        );
        let doc = impact_json(case.path());
        doc["definitions"][0]["gaps"]
            .to_string()
            .contains("name_unsearched")
    };
    assert!(hedged("register(\"tax\")"));
    assert!(!hedged("print(\"the tax is due\")"));
}

/// A language whose parsed files hide a region from their cell (a C macro body, a
/// shell command word) can spell a removed name in a sibling of its own group: the
/// hedge stays there, and a header alone, with no such sibling, is a complete zero.
#[test]
fn a_removed_name_too_common_to_search_hedges_beside_a_sibling_that_hides_a_region() {
    let header = |field: &str| format!("struct ctx {{\n{field}    int user;\n}};\n");
    let alone = repo(
        &[("src/ctx.h", &header("    int request;\n"))],
        &[("src/ctx.h", &header(""))],
    );
    let doc = impact_json(alone.path());
    assert!(
        !doc["definitions"].to_string().contains("name_unsearched"),
        "{doc:#}"
    );
    assert_eq!(
        doc["definitions"][0]["coverage"]["calls"]["complete"], true,
        "{doc:#}"
    );

    let with_macro = repo(
        &[
            ("src/ctx.h", &header("    int request;\n")),
            ("src/req.c", "#define REQ(c) ((c)->request)\n"),
        ],
        &[("src/ctx.h", &header(""))],
    );
    let doc = impact_json(with_macro.path());
    assert!(
        doc["definitions"][0]["gaps"]
            .to_string()
            .contains("name_unsearched"),
        "{doc:#}"
    );
}

/// PHP's cell reads a template's echo, a directive and an interpolated string as code,
/// so a PHP sibling hides no region: a removed name beside one is a complete zero, and
/// a Blade template that calls it is named, not left to a search the name escapes.
#[test]
fn a_removed_php_method_hides_in_no_php_sibling() {
    let class = |method: &str| {
        format!("<?php\nclass Ctx {{\n{method}    public function user() {{ return 1; }}\n}}\n")
    };
    let beside = |path: &str, text: &str| {
        repo(
            &[
                (
                    "src/Ctx.php",
                    &class("    public function request() { return 2; }\n"),
                ),
                (path, text),
            ],
            &[("src/Ctx.php", &class(""))],
        )
    };
    let doc =
        impact_json(beside("src/Other.php", "<?php\nfunction other() { return 3; }\n").path());
    assert!(
        !doc["definitions"].to_string().contains("name_unsearched"),
        "{doc:#}"
    );
    assert_eq!(
        doc["definitions"][0]["coverage"]["calls"]["complete"], true,
        "{doc:#}"
    );

    let doc = impact_json(
        beside(
            "resources/views/page.blade.php",
            "@if ($c->request())\n<p>yes</p>\n@endif\n",
        )
        .path(),
    );
    let gaps = doc["definitions"][0]["gaps"].to_string();
    assert!(
        gaps.contains("resources/views/page.blade.php") && !gaps.contains("name_unsearched"),
        "{doc:#}"
    );
}

/// Whether a definition says no binding model reads its language.
fn not_modelled(definition: &serde_json::Value) -> bool {
    definition["gaps"]
        .as_array()
        .is_some_and(|gaps| gaps.iter().any(|g| g["kind"] == "not_modelled"))
}

/// #505: a verdict needs a model. A changed method whose only caller is in
/// its own file, in a language no binding model reads (C#, Ruby),
/// read `empty`, "nothing calls them", and the hook said the commit reached
/// nothing. Its callers are now unresolved, named; a cross-file caller the
/// graph links and a Python same-file caller are still found.
#[test]
fn a_verdict_needs_a_model() {
    let unmodelled: &[(&str, &str, &str)] = &[
        (
            "src/Users.cs",
            "class Users {\n  int FindOne(int id) {\n    return id;\n  }\n  int ToReport(int id) {\n    return FindOne(id);\n  }\n}\n",
            "class Users {\n  int FindOne(int id) {\n    return id + 1;\n  }\n  int ToReport(int id) {\n    return FindOne(id);\n  }\n}\n",
        ),
        (
            "lib/users.rb",
            "class Users\n  def find_one(id)\n    id\n  end\n\n  def to_report(id)\n    find_one(id)\n  end\nend\n",
            "class Users\n  def find_one(id)\n    id + 1\n  end\n\n  def to_report(id)\n    find_one(id)\n  end\nend\n",
        ),
    ];
    for (path, base, change) in unmodelled {
        let tmp = repo(&[(path, base)], &[(path, change)]);
        let doc = impact_json(tmp.path());
        assert_eq!(doc["empty"], false, "{path}: {doc:#}");
        let changed = doc["definitions"].as_array().cloned().unwrap_or_default();
        assert!(changed.iter().any(not_modelled), "{path}: {doc:#}");
    }
    let python = repo(
        &[(
            "app/users.py",
            "def find_one(i):\n    return i\n\n\ndef to_report(i):\n    return find_one(i)\n",
        )],
        &[(
            "app/users.py",
            "def find_one(i):\n    return i + 1\n\n\ndef to_report(i):\n    return find_one(i)\n",
        )],
    );
    let doc = impact_json(python.path());
    assert!(
        !not_modelled(&doc["definitions"][0]),
        "a modelled language answers itself: {doc:#}"
    );
    let linked = repo(
        &[
            (
                "src/Users.cs",
                "class Users {\n  public static int FindOne(int id) {\n    return id;\n  }\n}\n",
            ),
            (
                "src/Report.cs",
                "class Report {\n  int Make(int id) { return Users.FindOne(id); }\n}\n",
            ),
        ],
        &[(
            "src/Users.cs",
            "class Users {\n  public static int FindOne(int id) {\n    return id + 1;\n  }\n}\n",
        )],
    );
    let doc = impact_json(linked.path());
    // A definition in a language without a cell carries the gap that names the
    // language, and its calls are not complete.
    assert!(
        doc["definitions"][0]["gaps"]
            .as_array()
            .is_some_and(|gaps| gaps.iter().any(|g| g["kind"] == "not_modelled")),
        "a definition without a cell carries the gap naming its language: {doc:#}"
    );
    assert_eq!(
        doc["definitions"][0]["coverage"]["calls"]["complete"], false,
        "{doc:#}"
    );
    assert!(
        doc["definitions"][0]["rows"][0]["path"] == "src/Report.cs",
        "a caller the graph links is still found: {doc:#}"
    );
}

/// Tier 3 never claims an absence: a changed function nothing calls, in
/// a language no model reads, is named as not modelled, and neither the
/// impact answer nor `--symbol` says that nothing calls it.
#[test]
fn a_language_without_a_model_never_claims_an_absence() {
    let unmodelled: &[(&str, &str, &str, &str)] = &[
        (
            "lib/users.rb",
            "orphan",
            "class Users\n  def orphan(id)\n    id\n  end\nend\n",
            "class Users\n  def orphan(id)\n    id + 1\n  end\nend\n",
        ),
        (
            "src/Users.cs",
            "Orphan",
            "class Users {\n  int Orphan(int id) {\n    return id;\n  }\n}\n",
            "class Users {\n  int Orphan(int id) {\n    return id + 1;\n  }\n}\n",
        ),
        (
            "src/app/Users.scala",
            "orphan",
            "package app\n\nobject Users {\n  def orphan(id: Int): Int = {\n    id\n  }\n}\n",
            "package app\n\nobject Users {\n  def orphan(id: Int): Int = {\n    id + 1\n  }\n}\n",
        ),
    ];
    let absence = [
        "nothing calls them",
        "No resolved static callers",
        "0 caller(s)",
        "no caller found",
        "no static caller found among",
        "no reference found among",
        "(heuristic model)",
    ];
    for (path, symbol, base, change) in unmodelled {
        let tmp = repo(&[(path, base)], &[(path, change)]);
        let doc = impact_json(tmp.path());
        assert_eq!(doc["empty"], false, "{path}: {doc:#}");
        let named = doc["definitions"].as_array().cloned().unwrap_or_default();
        assert!(
            named
                .iter()
                .any(|c| c["symbol"] == *symbol && not_modelled(c)),
            "{path}: {doc:#}"
        );
        for (door, md) in [
            ("impact", impact_markdown(tmp.path())),
            ("symbol", symbol_markdown(tmp.path(), symbol)),
        ] {
            assert!(md.contains("callers unresolved for"), "{path} {door}: {md}");
            for claim in absence {
                assert!(!md.contains(claim), "{path} {door}: {claim}\n{md}");
            }
        }
    }
}

/// #505, #591: a hedge needs reach. A file over the size cap that spells a
/// changed name but never names its module calls another of that name, so
/// it is no "callers may be missing". One that imports the module is read whole
/// by the facts layer: its calls are listed as callers, and no hedge is due
/// for what was read. A hedge stays for a file the facts layer read only in
/// part (`a_broken_parse_hedges_only_callers_of_its_own_runtime`).
#[test]
fn a_hedge_needs_reach() {
    let pad = |n: usize| -> String {
        (0..n)
            .map(|i| format!("\n\ndef pad_{i}(x):\n    return summary(x) + {i}\n"))
            .collect()
    };
    let base: &[(&str, &str)] = &[
        ("billing/__init__.py", ""),
        ("billing/years.py", "def summary(x):\n    return x\n"),
        (
            "billing/api.py",
            "from billing.years import summary\n\n\ndef listing(x):\n    return summary(x)\n",
        ),
        ("reports/__init__.py", ""),
    ];
    let change: &[(&str, &str)] = &[("billing/years.py", "def summary(x):\n    return x + 1\n")];
    let answer = |extra: (&str, String)| {
        let mut files: Vec<(&str, &str)> = base.to_vec();
        files.push((extra.0, extra.1.as_str()));
        let tmp = repo(&files, change);
        let len = std::fs::metadata(tmp.path().join(extra.0)).unwrap().len();
        assert!(len > 100_000, "{} is {len} bytes, under the cap", extra.0);
        impact_json(tmp.path())["definitions"][0].clone()
    };
    let in_file = |changed: &serde_json::Value, path: &str| {
        changed["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|c| c["path"] == path)
    };
    let unrelated = format!("def summary(x):\n    return x\n{}", pad(4000));
    let changed = answer(("reports/engine.py", unrelated));
    assert!(
        changed["missed_in"].is_null() && !in_file(&changed, "reports/engine.py"),
        "a file that never names billing cannot call billing.years.summary: {changed}"
    );
    let importer = format!("from billing.years import summary\n{}", pad(4000));
    let changed = answer(("reports/engine.py", importer));
    assert!(
        in_file(&changed, "reports/engine.py"),
        "a file that imports the module is read whole and its calls are callers: {changed}"
    );
    assert!(changed["missed_in"].is_null(), "{changed}");
}

/// #644: a bare file name names any file of that name. With a root and a
/// nested `AGENTS.md`, a test reading `"AGENTS.md"` beside the nested one
/// is no reader of the root's, on an edit or a deletion of it; a path that
/// names the root's from below still is.
#[test]
fn a_bare_name_shared_by_nested_files_names_neither() {
    let reader = "from pathlib import Path\n\nRULES = Path(__file__).resolve().parent.parent / \"AGENTS.md\"\n";
    let base: &[(&str, &str)] = &[
        ("AGENTS.md", "# root\n"),
        ("svc/AGENTS.md", "# svc\n"),
        ("svc/tests/test_rules.py", reader),
        (
            "tools/lint.py",
            "ROOT_RULES = \"../AGENTS.md\"\nPROBE = \"/../AGENTS.md\"\n",
        ),
    ];
    let edited = repo(base, &[("AGENTS.md", "# root, edited\n")]);
    let md = impact_markdown(edited.path());
    assert!(!md.contains("svc/tests/test_rules.py"), "{md}");
    assert!(md.contains("tools/lint.py:1 names AGENTS.md"), "{md}");
    let deleted = repo(base, &[]);
    support::git(deleted.path(), &["rm", "-q", "AGENTS.md"]);
    support::commit_all(deleted.path(), "drop the root rules");
    let md = impact_markdown(deleted.path());
    assert!(!md.contains("svc/tests/test_rules.py"), "{md}");
    assert!(md.contains("tools/lint.py:1"), "{md}");
}

/// R3: a fragment whose role is an entry point has an implicit caller. It is
/// never a test gap and never hedged for callers; where a static link exists
/// it is shown, otherwise the role is named.
const ENTRY_LIST: &str =
    "Changed, no traced caller: entered by a runner or the framework, or in a test file:";

fn assert_no_negative_claim(md: &str) {
    for claim in [
        "callers not resolved",
        "callers unresolved",
        "no static test link",
        "nothing calls them",
        "no test files in view",
    ] {
        assert!(!md.contains(claim), "{claim}: {md}");
    }
}

const TEST_FILE_ROLE: &str = "in a test file (a test or a helper)";

/// The definition is named with the role of its file: the absence of every hedge
/// is then a finding about it, not about an answer that listed nothing.
fn assert_in_a_test_file(md: &str, definition: &str) {
    assert!(
        md.lines()
            .any(|l| l.contains(definition) && l.ends_with(TEST_FILE_ROLE)),
        "{definition}: {md}"
    );
}

/// A helper is no test, whether a test calls it or nothing does: the label of
/// its file says only what holds for both. Outside a test path there is none.
#[test]
fn a_helper_in_a_test_file_is_not_called_a_test() {
    let tmp = repo(
        &[
            ("shop.py", "def total(x):\n    return x + 1\n"),
            (
                "tests/helpers.py",
                "from shop import total\n\n\ndef unused_helper():\n    return total(1)\n\n\ndef used_helper():\n    return total(2)\n",
            ),
            (
                "tests/test_shop.py",
                "from tests.helpers import used_helper\n\n\ndef test_total():\n    assert used_helper() == 3\n",
            ),
            (
                "tools.py",
                "from shop import total\n\n\ndef unused_tool():\n    return total(1)\n",
            ),
        ],
        &[
            (
                "tests/helpers.py",
                "from shop import total\n\n\ndef unused_helper():\n    return total(7)\n\n\ndef used_helper():\n    return total(8)\n",
            ),
            (
                "tools.py",
                "from shop import total\n\n\ndef unused_tool():\n    return total(7)\n",
            ),
        ],
    );
    let md = impact_markdown(tmp.path());
    assert_in_a_test_file(&md, "tests/helpers.py::unused_helper");
    assert_in_a_test_file(&md, "tests/helpers.py::used_helper");
    assert!(
        md.lines()
            .any(|l| l.ends_with("tools.py::unused_tool (4-5)")),
        "{md}"
    );
}

/// #671, #401, #664: a test is run by its runner. `TestCase` methods and
/// their helpers, pytest fixtures and parametrized tests, a Go `TestGreet`,
/// a Kotlin `JUnit` `@Test`: none is hedged, none is a gap. A queried one names
/// its role.
#[test]
fn a_test_is_run_by_its_runner() {
    let unittest = repo(
        &[
            ("tool.py", "def run(x):\n    return x + 1\n"),
            (
                "test_tool.py",
                "import unittest\nfrom tool import run\n\n\nclass ToolTest(unittest.TestCase):\n    def setUp(self):\n        self.x = 1\n\n    def run_tool(self):\n        return run(self.x)\n\n    def test_one(self):\n        self.assertEqual(self.run_tool(), 2)\n\n    def test_two(self):\n        self.assertEqual(self.run_tool(), 2)\n",
            ),
        ],
        &[(
            "test_tool.py",
            "import unittest\nfrom tool import run\n\n\nclass ToolTest(unittest.TestCase):\n    def setUp(self):\n        self.x = 2\n\n    def run_tool(self):\n        return run(self.x) + 0\n\n    def test_one(self):\n        self.assertEqual(self.run_tool(), 3)\n\n    def test_two(self):\n        self.assertEqual(self.run_tool(), 3)\n",
        )],
    );
    let md = impact_markdown(unittest.path());
    assert_no_negative_claim(&md);
    assert_in_a_test_file(&md, "test_tool.py::test_one");
    let queried = symbol_markdown(unittest.path(), "run_tool");
    assert!(queried.contains(TEST_FILE_ROLE), "{queried}");
    assert!(!queried.contains("callers not resolved"), "{queried}");

    let pytest = repo(
        &[
            ("app.py", "def f(x):\n    return x\n"),
            (
                "tests/test_app.py",
                "import pytest\nfrom app import f\n\n\n@pytest.fixture\ndef item():\n    return 1\n\n\n@pytest.mark.parametrize('v', [1, 2])\ndef test_f(v, item):\n    assert f(v) == v\n",
            ),
        ],
        &[(
            "tests/test_app.py",
            "import pytest\nfrom app import f\n\n\n@pytest.fixture\ndef item():\n    return 2\n\n\n@pytest.mark.parametrize('v', [1, 2, 3])\ndef test_f(v, item):\n    assert f(v) == v\n",
        )],
    );
    let md = impact_markdown(pytest.path());
    assert_no_negative_claim(&md);
    assert_in_a_test_file(&md, "tests/test_app.py::test_f");

    let go = repo(
        &[
            ("go.mod", "module ex\n\ngo 1.21\n"),
            (
                "greet.go",
                "package ex\n\nfunc Greet() string {\n\treturn \"hi\"\n}\n",
            ),
            (
                "greet_test.go",
                "package ex\n\nimport \"testing\"\n\nfunc TestGreet(t *testing.T) {\n\tif Greet() != \"hi\" {\n\t\tt.Fail()\n\t}\n}\n",
            ),
        ],
        &[(
            "greet_test.go",
            "package ex\n\nimport \"testing\"\n\nfunc TestGreet(t *testing.T) {\n\tif Greet() != \"hi\" {\n\t\tt.Fatal(1)\n\t}\n}\n",
        )],
    );
    let md = impact_markdown(go.path());
    assert_no_negative_claim(&md);
    assert_in_a_test_file(&md, "greet_test.go::TestGreet");

    // #664: a JUnit `@Test` whose body calls an inherited helper (the
    // released wheel read it as "callers not resolved: calls through
    // `HttpTestBase` are not traced").
    let cart = |extra: &str| {
        format!(
            "package shop\n\nimport org.junit.jupiter.api.Test\nimport kotlin.test.assertEquals\n\nclass CartTest : HttpTestBase() {{\n    @Test\n    fun `a cart with no items is empty`() {{\n        assertEquals(true, Cart().empty(0))\n    }}\n{extra}}}\n"
        )
    };
    let kotlin = repo(
        &[
            (
                "src/main/kotlin/shop/Cart.kt",
                "package shop\n\nclass Cart {\n    fun empty(items: Int): Boolean = items == 0\n}\n",
            ),
            (
                "src/test/kotlin/shop/HttpTestBase.kt",
                "package shop\n\nabstract class HttpTestBase {\n    fun get(path: String): Int = path.length\n}\n",
            ),
            ("src/test/kotlin/shop/CartTest.kt", &cart("")),
        ],
        &[(
            "src/test/kotlin/shop/CartTest.kt",
            &cart(
                "\n    @Test\n    fun `the cart page answers`() {\n        assertEquals(5, get(\"/cart\"))\n        assertEquals(false, Cart().empty(2))\n    }\n",
            ),
        )],
    );
    let md = impact_markdown(kotlin.path());
    assert_no_negative_claim(&md);
    assert_in_a_test_file(&md, "CartTest.kt::the cart page answers");
}

/// Python has no block scope: a name bound in the main guard is a module-level
/// definition, so `--symbol` finds it instead of reporting that nothing
/// defines it.
#[test]
fn a_binding_in_the_main_guard_is_found_by_symbol() {
    let script = repo(
        &[(
            "job.py",
            "def run(n):\n    return n\n\n\nif __name__ == '__main__':\n    outcome = run(1)\n    print(outcome)\n",
        )],
        &[],
    );
    let md = symbol_markdown(script.path(), "outcome");
    assert!(!md.contains("no definition found"), "{md}");
    assert!(md.contains("job.py::outcome"), "{md}");
}

/// Forgejo #111: a module's own `if __name__ == "__main__":` guard calling a
/// changed function is not a caller outside the diff and not a test gap; the
/// definition says it runs as a script. A Go and a Java `main` are program
/// entry points, not definitions nothing calls.
#[test]
fn a_script_guard_and_a_program_main_are_entry_points_not_callers() {
    let script = repo(
        &[
            (
                "job.py",
                "def main():\n    print('hi')\n\n\nif __name__ == '__main__':\n    main()\n",
            ),
            ("tests/test_other.py", "def test_x():\n    assert True\n"),
        ],
        &[(
            "job.py",
            "def main():\n    print('hello')\n\n\nif __name__ == '__main__':\n    main()\n",
        )],
    );
    let md = impact_markdown(script.path());
    assert!(md.contains("0 caller(s) outside the diff"), "{md}");
    assert_eq!(
        md.matches("run as a script (if __name__ == \"__main__\")")
            .count(),
        1,
        "{md}"
    );
    assert!(md.contains(ENTRY_LIST), "{md}");
    assert_no_negative_claim(&md);

    // A name only spelled inside a longer word of the guard's call is no
    // entry: `load` sits in `download=True`. It stays a definition nothing
    // calls.
    let substring = repo(
        &[
            (
                "job.py",
                "def load(path):\n    return open(path).read()\n\n\ndef main(download=False):\n    print('hi')\n\n\nif __name__ == '__main__':\n    main(download=True)\n",
            ),
            ("tests/test_other.py", "def test_x():\n    assert True\n"),
        ],
        &[(
            "job.py",
            "def load(path):\n    return open(path).read().strip()\n\n\ndef main(download=False):\n    print('hi')\n\n\nif __name__ == '__main__':\n    main(download=True)\n",
        )],
    );
    let md = impact_markdown(substring.path());
    assert!(!md.contains("run as a script"), "{md}");
    assert!(
        md.contains("no static test link:\n  - job.py::load"),
        "{md}"
    );
    assert!(
        md.contains("no static caller found among the candidates (heuristic model)"),
        "{md}"
    );

    // A Rust `main` links to the test that runs the binary; one no test runs
    // keeps its negative claim (the link is modelled): a test that runs
    // another binary is in view (changed with it), and none runs this one.
    let rust = repo(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/main.rs", "fn main() {\n    println!(\"hello\");\n}\n"),
            (
                "tests/other.rs",
                "use std::process::Command;\n\n#[test]\nfn runs_another_binary() {\n    let out = Command::new(env!(\"CARGO_BIN_EXE_other\")).output().unwrap();\n    assert!(out.status.success());\n}\n",
            ),
        ],
        &[
            ("src/main.rs", "fn main() {\n    println!(\"hi\");\n}\n"),
            (
                "tests/other.rs",
                "use std::process::Command;\n\n#[test]\nfn runs_another_binary() {\n    let out = Command::new(env!(\"CARGO_BIN_EXE_other\")).arg(\"x\").output().unwrap();\n    assert!(out.status.success());\n}\n",
            ),
        ],
    );
    let md = impact_markdown(rust.path());
    assert!(
        md.contains("no static test link:\n  - src/main.rs::main"),
        "{md}"
    );
    // The changed test is entered by its runner and named there; `main` is not.
    let roles = md.split_once(ENTRY_LIST).map_or("", |(_, roles)| roles);
    assert!(!roles.contains("src/main.rs::main"), "{md}");

    let go = repo(
        &[
            ("go.mod", "module ex\n\ngo 1.21\n"),
            (
                "main.go",
                "package main\n\nfunc main() {\n\tprintln(1)\n}\n",
            ),
            (
                "util_test.go",
                "package main\n\nimport \"testing\"\n\nfunc TestUtil(t *testing.T) {}\n",
            ),
        ],
        &[(
            "main.go",
            "package main\n\nfunc main() {\n\tprintln(2)\n}\n",
        )],
    );
    let md = impact_markdown(go.path());
    assert!(md.contains("main.go::main"), "{md}");
    assert!(md.contains("program entry point"), "{md}");
    assert_no_negative_claim(&md);

    let java = repo(
        &[
            (
                "src/main/java/App.java",
                "public class App {\n    public static void main(String[] args) {\n        System.out.println(\"hi\");\n    }\n}\n",
            ),
            (
                "src/test/java/OtherTest.java",
                "public class OtherTest {\n    public void other() {}\n}\n",
            ),
        ],
        &[(
            "src/main/java/App.java",
            "public class App {\n    public static void main(String[] args) {\n        System.out.println(\"hello\");\n    }\n}\n",
        )],
    );
    let md = impact_markdown(java.path());
    assert!(md.contains("program entry point"), "{md}");
    assert_no_negative_claim(&md);
}

/// A Scala file has no cell, so its imports are read off its text: an entry
/// annotation imported from a framework package is that framework's, one
/// imported from any other package may be one, a plain method is neither.
#[test]
fn a_scala_entry_annotation_is_judged_by_the_package_the_file_imports_it_from() {
    let api = |hello: &str, tick: &str| {
        format!(
            "package app\n\nimport org.springframework.web.bind.annotation.{{GetMapping, PostMapping => Post}}\nimport com.example.bus.Subscribe\n\nclass Api {{\n  @GetMapping(\"/hello\")\n  def hello(name: String): String = {hello}\n\n  @Subscribe\n  def onTick(e: Any): Int = {tick}\n\n  @Post(\"/x\")\n  def post(): Int = {tick}\n\n  def plain(): Int = {tick}\n}}\n"
        )
    };
    let (before, after) = (api("\"hi\"", "1"), api("\"hello\"", "2"));
    let scala = repo(
        &[("src/main/scala/app/Api.scala", &before)],
        &[("src/main/scala/app/Api.scala", &after)],
    );
    let md = impact_markdown(scala.path());
    assert!(
        md.contains("Api.scala::hello (7-8) — registered by `GetMapping` — reached through the framework, not traced"),
        "{md}"
    );
    assert!(
        md.contains("Api.scala::onTick (10-11) — entry point: may be entered by the framework (annotation `@Subscribe` from com.example.bus)"),
        "{md}"
    );
    assert!(
        md.contains("Api.scala::post (13-14) — registered by `PostMapping`"),
        "{md}"
    );
    assert!(!md.contains("Api.scala::plain (16-16) — "), "{md}");
}

/// Forgejo #108, #679, #107: a framework-registered handler and a
/// `do_<METHOD>` of an HTTP handler class are reached through the framework.
/// A handler no test spells reads as registered, not as untested; the
/// class a test builds links `do_POST`; a plain function nothing calls and
/// no test reaches keeps its negative claim.
#[test]
fn a_registered_or_dispatched_handler_is_named_not_untested() {
    let api = repo(
        &[
            (
                "api.py",
                "from fastapi import APIRouter\n\nrouter = APIRouter()\n\n\n@router.get('/reviews')\ndef reviews():\n    return []\n\n\ndef list_items():\n    return []\n\n\ntool('list_items')(list_items)\n\n\ndef plain():\n    return 0\n",
            ),
            ("tests/test_other.py", "def test_x():\n    assert True\n"),
        ],
        &[(
            "api.py",
            "from fastapi import APIRouter\n\nrouter = APIRouter()\n\n\n@router.get('/reviews')\ndef reviews():\n    return [1]\n\n\ndef list_items():\n    return [2]\n\n\ntool('list_items')(list_items)\n\n\ndef plain():\n    return 1\n",
        )],
    );
    let md = impact_markdown(api.path());
    assert!(md.contains(ENTRY_LIST), "{md}");
    assert!(
        md.contains("api.py::reviews (6-8) — entry point: route GET /reviews (fastapi)"),
        "{md}"
    );
    assert!(
        md.contains("api.py::list_items (11-12) — registered by `tool('list_items')` — reached through the framework, not traced"),
        "{md}"
    );
    assert!(!md.contains("referenced from api.py"), "{md}");
    // The registration passes the function as an argument: a leak, so its calls
    // stay unresolved beside the role, and it is named, never read as absent.
    assert!(md.contains("callers unresolved for `list_items`"), "{md}");
    assert!(!md.contains("0 caller(s) outside the diff"), "{md}");
    // The negative control: a plain function keeps its claim.
    let (claims, roles) = md.split_once(ENTRY_LIST).unwrap_or_else(|| panic!("{md}"));
    assert!(
        claims.contains("no static test link:\n  - api.py::plain"),
        "{md}"
    );
    assert!(!roles.contains("api.py::plain"), "{md}");
    assert!(
        !claims.contains("api.py::reviews") && !claims.contains("  - api.py::list_items"),
        "{md}"
    );

    let server = |tested: bool| {
        let mut files = vec![(
            "srv.py",
            "from http.server import BaseHTTPRequestHandler, HTTPServer\n\n\nclass Handler(BaseHTTPRequestHandler):\n    def do_POST(self):\n        self.send_response(200)\n\n\ndef make_server():\n    return HTTPServer(('', 0), Handler)\n",
        )];
        files.push((
            "tests/test_server.py",
            if tested {
                "from srv import make_server\n\n\ndef test_server():\n    s = make_server()\n    assert s\n"
            } else {
                "def test_other():\n    assert True\n"
            },
        ));
        repo(
            &files,
            &[(
                "srv.py",
                "from http.server import BaseHTTPRequestHandler, HTTPServer\n\n\nclass Handler(BaseHTTPRequestHandler):\n    def do_POST(self):\n        self.send_response(201)\n\n\ndef make_server():\n    return HTTPServer(('', 0), Handler)\n",
            )],
        )
    };
    let linked = server(true);
    let md = impact_markdown(linked.path());
    assert!(
        md.contains("dispatched by `BaseHTTPRequestHandler`; reachable from tests: tests/test_server.py::test_server via make_server"),
        "{md}"
    );
    assert_no_negative_claim(&md);
    let unlinked = server(false);
    let md = impact_markdown(unlinked.path());
    // The class link is modelled: no test reaching it is a true finding, with
    // the role named, and no entry-point exemption.
    let (claims, roles) = md.split_once(ENTRY_LIST).unwrap_or((md.as_str(), ""));
    assert!(
        claims.contains(
            "no static test link:\n  - srv.py::do_POST (5-6) — dispatched by `BaseHTTPRequestHandler`"
        ),
        "{md}"
    );
    assert!(!roles.contains("srv.py::do_POST"), "{md}");
    assert!(!md.contains("callers not resolved"), "{md}");
}

/// Forgejo #123: a test file the repository holds is in view whether or not
/// the walk reached it. A crate whose tests/other.rs runs nothing of the
/// change read "no test files in view" and got no negative claim at all,
/// while the same shape in Python was told which callers no test reaches.
#[test]
fn an_in_repo_test_file_outside_the_diff_is_a_test_in_view() {
    let manifest = "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let main = |greeting: &str| {
        format!(
            "fn greet(name: &str) -> String {{\n    format!(\"{greeting} {{name}}\")\n}}\n\nfn main() {{\n    println!(\"{{}}\", greet(\"x\"));\n}}\n"
        )
    };
    let with_tests = repo(
        &[
            ("Cargo.toml", manifest),
            ("src/main.rs", &main("hello")),
            (
                "tests/other.rs",
                "#[test]\nfn other() {\n    assert_eq!(1 + 1, 2);\n}\n",
            ),
        ],
        &[("src/main.rs", &main("hi"))],
    );
    let md = impact_markdown(with_tests.path());
    assert!(!md.contains("no test files in view"), "{md}");
    assert!(
        md.contains("called from src/main.rs::main (5-7) — no static test link found"),
        "{md}"
    );

    // A repository with no test file anywhere still says none is in view.
    let without = repo(
        &[("Cargo.toml", manifest), ("src/main.rs", &main("hello"))],
        &[("src/main.rs", &main("hi"))],
    );
    let md = impact_markdown(without.path());
    assert!(md.contains("no test files in view"), "{md}");
}

/// Forgejo #123: rows of data, evidence logs and notes (`.csv`, `.log`,
/// `.txt`) are neither followed nor counted as not followed. A changed file
/// whose content a tool reads still is: a manifest named for its tool
/// (`requirements.txt`, `requirements-dev.txt`) and an extensionless config (`Procfile`,
/// `CODEOWNERS`), which only a changed file's extension decides.
#[test]
fn a_changed_data_file_is_not_counted_as_not_followed() {
    let data = repo(
        &[
            ("data/rows.csv", "id,name\n1,a\n"),
            ("logs/run.log", "2026-10-28 ok\n"),
            ("notes/todo.txt", "buy milk\n"),
            ("m.py", "def f():\n    return 1\n"),
        ],
        &[
            ("data/rows.csv", "id,name\n1,b\n"),
            ("logs/run.log", "2026-10-29 ok\n"),
            ("notes/todo.txt", "buy bread\n"),
        ],
    );
    let md = impact_markdown(data.path());
    assert!(!md.contains("not followed"), "{md}");

    let mixed = repo(
        &[
            ("logs/run.log", "2026-10-28 ok\n"),
            ("requirements.txt", "requests==2.0\n"),
            ("requirements-dev.txt", "pytest==8.0\n"),
            ("Procfile", "web: python app.py\n"),
            ("CODEOWNERS", "* @team\n"),
        ],
        &[
            ("logs/run.log", "2026-10-29 ok\n"),
            ("requirements.txt", "requests==2.1\n"),
            ("requirements-dev.txt", "pytest==8.1\n"),
            ("Procfile", "web: python app2.py\n"),
            ("CODEOWNERS", "* @crew\n"),
        ],
    );
    let md = impact_markdown(mixed.path());
    // The count covers all four; the line names two per group and elides
    // the rest (`UNANALYSED_EXAMPLES`: the reader holds the diff).
    assert!(md.contains("4 not followed"), "{md}");
    assert!(md.contains("1 other: CODEOWNERS"), "{md}");
    assert!(md.contains("3 text: "), "{md}");
    let text_names = ["requirements.txt", "requirements-dev.txt", "Procfile"];
    let listed = text_names.iter().filter(|n| md.contains(**n)).count();
    assert_eq!(listed, 2, "{md}");
    assert!(md.contains(", …)"), "{md}");
    assert!(!md.contains("run.log"), "{md}");
}

/// Forgejo #94: the counter of a C-style `for` is no definition, so a change
/// on the loop line lists no `k`. A `for ... of` binds through a pattern and
/// a Python `for` target or comprehension variable is no assignment; both
/// stay out as they did.
#[test]
fn a_loop_variable_is_never_a_changed_definition() {
    let js = |level: i32| {
        format!(
            "{{\n  const bins = {{}};\n  for (const f0 of [100, 150])\n    for (let k = 1; k <= 20; k++) bins[k * f0] = {level};\n}}\n"
        )
    };
    let py = |step: &str| {
        format!(
            "rows = [1, 2, 3]\nfor row in rows{step}:\n    pass\nsquares = [n * n for n in range(3)]\n"
        )
    };
    // A test file in the tree makes an unreached definition a named one.
    let tmp = repo(
        &[
            ("regression.mjs", &js(-20)),
            ("loops.py", &py("")),
            ("tests/other.mjs", "console.log(\"t\");\n"),
        ],
        &[("regression.mjs", &js(-30)), ("loops.py", &py("[1:]"))],
    );
    let md = impact_markdown(tmp.path());
    // Both edits sit outside any tracked definition: disclosed, never silently lost.
    assert!(
        md.contains("2 with changed code outside any tracked definition"),
        "{md}"
    );
    assert!(
        md.contains("loops.py:2–2") && md.contains("regression.mjs:4–4"),
        "{md}"
    );
    for counter in [
        "regression.mjs::k (",
        "regression.mjs::f0 (",
        "loops.py::row (",
        "loops.py::n (",
    ] {
        assert!(!md.contains(counter), "{counter}: {md}");
    }
}

/// Forgejo #110: a file generated from another is its source's output; when
/// the source names the changed file too, the source is the one consumer
/// listed. A generated file whose source does not name it is the only
/// witness and stays.
#[test]
fn a_generated_file_is_listed_under_its_source() {
    let run = |greeting: &str| {
        format!(
            "def greet(name):\n    return \"{greeting} \" + name\n\n\nif __name__ == \"__main__\":\n    greet(\"a\")\n"
        )
    };
    let tmp = repo(
        &[
            ("tools/run.py", &run("hello")),
            (
                "src/dash.jsonnet",
                "// source of the dashboard\nlocal run = \"tools/run.py\";\n{ run: run }\n",
            ),
            (
                "out/dash.yaml",
                "# GENERATED from src/dash.jsonnet - do not edit\nrun: tools/run.py\n",
            ),
            ("src/solo.jsonnet", "{ run: \"elsewhere\" }\n"),
            (
                "out/solo.yaml",
                "# GENERATED from src/solo.jsonnet - do not edit\nrun: tools/run.py\n",
            ),
        ],
        &[("tools/run.py", &run("hi"))],
    );
    let md = impact_markdown(tmp.path());
    assert!(md.contains("src/dash.jsonnet:2 names tools/run.py"), "{md}");
    assert!(!md.contains("out/dash.yaml"), "{md}");
    assert!(md.contains("out/solo.yaml:2 names tools/run.py"), "{md}");
}

/// Forgejo #86, #649: a receiver nothing types is any object's attribute or
/// method, and a project that never imports the module cannot reach it. In a
/// monorepo of independent projects such a guess stays inside the project
/// that can import the definition; the sibling's `x.impact` and `w.write`
/// are not possible callers, the same project's still are when the module
/// names the definition's (a script that never does is no hedge, gh#666).
#[test]
fn an_untyped_guess_stays_within_its_project_root() {
    let item = |attr: &str| format!("class Item:\n    label = 1\n{attr}");
    let spool = |body: &str| format!("class Spool:\n    def write(self, data):\n        {body}\n");
    let manifest = "[project]\nname = \"p\"\n";
    let tmp = repo(
        &[
            ("a/pyproject.toml", manifest),
            ("a/src/models/__init__.py", &item("    impact = 1\n")),
            ("a/src/use.py", "def look(y):\n    return y.impact\n"),
            ("a/src/spool.py", &spool("return data")),
            (
                "a/src/emit.py",
                "import spool\n\n\ndef emit(w):\n    w.write(\"y\")\n",
            ),
            ("b/pyproject.toml", manifest),
            (
                "b/src/analytics/q.py",
                "def read(x):\n    return x.impact\n",
            ),
            ("b/src/log.py", "def emit(w):\n    w.write(\"y\")\n"),
        ],
        &[
            ("a/src/models/__init__.py", &item("")),
            ("a/src/spool.py", &spool("return data.strip()")),
        ],
    );
    let md = impact_markdown(tmp.path());
    assert!(md.contains("a/src/use.py"), "{md}");
    assert!(md.contains("a/src/emit.py"), "{md}");
    assert!(!md.contains("b/src"), "{md}");
}

/// #673: a sentence that spells a file's name in a config's string (a JSON
/// dump, a description) talks about the file and reads nothing; a page or
/// template that links to it ranks behind the scripts and configs that use
/// it, so the cap drops those first.
#[test]
fn a_data_files_prose_is_no_consumer_and_code_ranks_first() {
    let mut base: Vec<(String, String)> = vec![
        ("README.md".into(), "# demo\n".into()),
        (
            "data/dump.json".into(),
            "{\"issues\":[{\"msg\":\"setup steps are in README.md\"}]}\n".into(),
        ),
        (
            "ci/job.yaml".into(),
            "args: [\"./README.md\"]\ndescription: See README.md for the details\n".into(),
        ),
        (
            "scripts/read.sh".into(),
            "#!/bin/sh\ncat ./README.md\n".into(),
        ),
    ];
    for page in ["a", "b", "c"] {
        base.push((
            format!("docs-site/{page}.html"),
            "<a href=\"../README.md\">readme</a>\n".into(),
        ));
    }
    let base: Vec<(&str, &str)> = base.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
    let tmp = repo(&base, &[("README.md", "# demo\n\nmore\n")]);
    let md = impact_markdown(tmp.path());
    assert!(md.contains("ci/job.yaml:1 names README.md"), "{md}");
    assert!(md.contains("scripts/read.sh:2 names README.md"), "{md}");
    assert!(!md.contains("dump.json"), "{md}");
    assert!(!md.contains("ci/job.yaml:2"), "{md}");
    assert_eq!(md.matches("docs-site/").count(), 1, "{md}");
}

/// What `--diff HEAD~1..HEAD --mode impact` (or `--symbol`) printed with the
/// run's deadline cut at its `polls`-th poll, whatever the clock says.
fn stopped_at(repo: &Path, args: &[&str], polls: u64) -> std::process::Output {
    diffctx()
        .current_dir(repo)
        .env("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", polls.to_string())
        .args(args)
        .args(["-q", "-f", "md"])
        .output()
        .expect("run diffctx")
}

/// A run the deadline cut printed "0 caller(s) outside the diff found in a
/// partial run" for definitions it had not looked at: the count of a search
/// that never finished, as if it had (root A). Whatever poll the stop falls
/// on, every changed definition is either listed with its callers or named as
/// not determined, and the header never counts without saying the run stopped.
#[test]
fn a_stopped_run_names_the_definitions_it_did_not_finish_never_a_count_of_nothing() {
    const WIDTH: usize = 6;
    let source = |k: u32| -> Vec<(String, String)> {
        (0..WIDTH)
            .map(|i| {
                (
                    format!("pkg/m{i}.py"),
                    format!("def f{i}(x):\n    return x + {k}\n"),
                )
            })
            .collect()
    };
    let mut base = source(1);
    for i in 0..WIDTH {
        base.push((
            format!("app/use{i}.py"),
            format!("from pkg.m{i} import f{i}\n\n\ndef run{i}(x):\n    return f{i}(x)\n"),
        ));
    }
    let base: Vec<(&str, &str)> = base.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
    let change = source(2);
    let change: Vec<(&str, &str)> = change
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let tmp = repo(&base, &change);
    let args = ["--diff", "HEAD~1..HEAD", "--mode", "impact"];
    let whole = impact_markdown(tmp.path());
    for i in 0..WIDTH {
        assert!(
            whole.contains(&format!("called from app/use{i}.py::run{i}")),
            "{whole}"
        );
    }
    let finished =
        |out: &std::process::Output| !String::from_utf8_lossy(&out.stdout).contains("(partial:");
    let sweep = support::sweep_polls(|n| stopped_at(tmp.path(), &args, n), finished);
    assert!(sweep.len() > 1, "no poll stopped the run");
    for (n, out) in &sweep {
        assert!(
            out.status.success(),
            "poll {n}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let md = String::from_utf8_lossy(&out.stdout);
        if finished(out) {
            assert_eq!(md, whole, "poll {n}: a run that finished answers whole");
            continue;
        }
        let header = md.lines().next().unwrap_or_default();
        assert!(
            !header.contains("caller(s)") || header.contains("before the run stopped"),
            "poll {n}: a count of what a stopped run reached, as if it were all:\n{md}"
        );
        for i in 0..WIDTH {
            assert!(
                md.contains(&format!("pkg/m{i}.py")),
                "poll {n}: pkg/m{i}.py is neither listed with its callers nor named as not determined:\n{md}"
            );
        }
    }

    let symbol = ["--symbol", "f0"];
    let sweep = support::sweep_polls(|n| stopped_at(tmp.path(), &symbol, n), finished);
    for (n, out) in &sweep {
        assert!(
            out.status.success(),
            "poll {n}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let md = String::from_utf8_lossy(&out.stdout);
        if finished(out) {
            assert!(
                md.contains("called from app/use0.py::run0"),
                "poll {n}: {md}"
            );
        } else {
            assert!(
                md.lines()
                    .next()
                    .is_some_and(|header| header.contains("before the run stopped")),
                "poll {n}: a stopped lookup says nothing of it:\n{md}"
            );
        }
    }
}

/// fj#157: the fit polled nothing, so limits that ended inside it ran on past them.
/// A stop on one of its polls sheds what is left at once and names itself: every
/// caller counted, none listed. A stop before the fit never gives that answer.
#[test]
fn a_stop_inside_the_fit_sheds_the_rest_at_once_and_names_it() {
    let users: String = (0..150)
        .map(|i| format!("\n\ndef use_{i}(x):\n    return target(x) + {i}\n"))
        .collect();
    let users = format!("from core import target\n{users}");
    let base = [
        ("core.py", "def target(x):\n    return x\n"),
        ("users.py", users.as_str()),
    ];
    let tmp = repo(&base, &[("core.py", "def target(x):\n    return x + 1\n")]);
    // (stopped, callers counted, rows listed) of the answer cut at poll `n`.
    let at = |n: u64| {
        let out = diffctx()
            .current_dir(tmp.path())
            .env("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", n.to_string())
            .args("--diff HEAD~1..HEAD --mode impact -q --unfold -f json".split(' '))
            .output()
            .expect("run diffctx");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("impact JSON");
        let listed = doc["definitions"][0]["rows"].as_array().map_or(0, Vec::len);
        let stopped = doc["coverage"].to_string().contains("deadline");
        (stopped, doc["summary"]["callers"]["n"].as_u64(), listed)
    };
    let sweep = support::sweep_polls(at, |answer| !answer.0);
    let last = &sweep[sweep.len().saturating_sub(17)..];
    assert!(
        last.iter()
            .any(|(_, answer)| *answer == (true, Some(150), 0)),
        "{last:?}"
    );
}

/// A nested `Builder` whose qualified supertypes all end in `.Builder<Builder>`
/// resolves, by its last segment, to the class itself: nine of them made the
/// supertype walks `9^7` steps long and a Kotlin run never finished. The walks
/// remember the types they entered, so the work is bounded by the distinct
/// types reachable, and the lookup answers whole. The answer is asserted, never
/// the time: a run that did not finish would be partial.
#[test]
fn a_nested_builder_naming_itself_in_nine_supertypes_is_answered_whole() {
    const SUPERTYPES: usize = 9;
    let mut files: Vec<(String, String)> = (1..=SUPERTYPES)
        .map(|i| {
            (
                format!("P{i}.kt"),
                format!(
                    "package p\n\ninterface P{i} {{\n  interface Builder<T> {{\n    fun mark{i}(): T\n  }}\n}}\n"
                ),
            )
        })
        .collect();
    files.push((
        "Other.kt".into(),
        "package p\n\nclass Other {\n  fun addX(): Int = 1\n}\n".into(),
    ));
    let supertypes = (1..=SUPERTYPES)
        .map(|i| format!("P{i}.Builder<Builder>"))
        .collect::<Vec<_>>()
        .join(",\n      ");
    files.push((
        "F.kt".into(),
        format!(
            "package p\n\nclass F {{\n  class Builder :\n      {supertypes} {{\n    fun use(): Int {{\n      return addX()\n    }}\n  }}\n}}\n"
        ),
    ));
    let base: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let tmp = repo(&base, &[("README.md", "# demo\n")]);
    // Sixteen times the polls the walk takes with its memory: without it the run is cut.
    let out = stopped_at(tmp.path(), &["--symbol", "addX"], 3200);
    let md = String::from_utf8_lossy(&out.stdout);
    assert!(!md.contains("(partial:"), "{md}");
    assert!(md.contains("Other.kt::addX"), "{md}");
}

/// gh#713: a changed definition whose only caller sits in a file the run
/// withholds is not one "nothing calls". The run read what it could, so it says
/// that no caller was found in the analysed scope, and why that is all it says.
/// `empty` says the change reaches nothing, which holds only when no file the
/// run withheld could name it: the answer is not empty and counts the withheld
/// file; the same change with nothing withheld is.
#[test]
fn a_definition_beside_a_withheld_file_is_never_one_nothing_calls() {
    let base = [
        (".diffctx/ignore", "app/tests/\n"),
        ("app/__init__.py", ""),
        ("app/conf.py", "def workers(cpu):\n    return cpu * 2\n"),
        ("tests/test_other.py", "def test_x():\n    assert True\n"),
    ];
    let conf = ("app/conf.py", "def workers(cpu):\n    return cpu * 2 + 1\n");
    let tmp = repo(
        &base,
        &[
            conf,
            (
                "app/tests/test_conf.py",
                "from app.conf import workers\n\n\ndef test_workers():\n    assert workers(1) == 3\n",
            ),
        ],
    );
    let md = impact_markdown(tmp.path());
    let header = md.lines().next().unwrap_or_default();
    assert!(
        header.contains(
            "1 file(s) of the repository withheld by ignore rules, no caller found outside the diff in the analysed scope"
        ),
        "{md}"
    );
    assert!(!md.contains("nothing calls them"), "{md}");
    assert!(!md.contains("0 caller(s)"), "{md}");
    assert!(!md.contains("No resolved static callers"), "{md}");
    assert!(
        md.contains(
            "Changed, no caller found in the analysed scope (heuristic model) (1 file(s) withheld by ignore rules), no static test link:\n  - app/conf.py::workers"
        ),
        "{md}"
    );
    let json = impact_json(tmp.path());
    assert_eq!(json["empty"], false, "{json}");
    assert_eq!(json["inventory"]["withheld"], 1, "{json}");

    let open = repo(&base, &[conf]);
    let json = impact_json(open.path());
    assert_eq!(json["empty"], true, "{json}");
}

/// An untyped read of a member leaves the member's reads undetermined and says
/// nothing against its calls: the answer states both, and the second is a finding
/// the first does not cancel. One shape per language the facts' resolvers read.
fn assert_reads_undetermined_calls_found(
    md: &str,
    json: &serde_json::Value,
    name: &str,
    site: (&str, u32),
) {
    let read = format!("1 read(s) of `.{name}`");
    assert!(
        md.contains(&format!("callers not resolved: {read}")),
        "{md}"
    );
    assert!(md.contains("no call found in the analysed scope"), "{md}");
    assert!(!md.contains("nothing calls them"), "{md}");
    let row = json["definitions"]
        .as_array()
        .and_then(|rows| {
            // A field is named by its class (`Cart.total`).
            rows.iter().find(|c| {
                c["symbol"]
                    .as_str()
                    .is_some_and(|s| s.rsplit('.').next() == Some(name))
            })
        })
        .unwrap_or_else(|| panic!("{name} is not listed: {json:#}"));
    assert!(
        row["gaps"]
            .as_array()
            .is_some_and(|gaps| gaps.contains(&serde_json::json!({
                "kind": "unlanded",
                "name": name,
                "uses": 1,
                "sites": [{"path": site.0, "line": site.1, "via": "read"}]
            }))),
        "{json:#}"
    );
    assert_eq!(row["coverage"]["reads"]["complete"], false, "{json:#}");
    assert_eq!(row["coverage"]["calls"]["complete"], true, "{json:#}");
    assert_eq!(row["rows"].as_array().map(Vec::len), Some(0), "{json:#}");
}

#[test]
fn a_typescript_read_through_an_untyped_receiver_leaves_the_reads_undetermined_and_the_calls_found()
{
    let tmp = repo(
        &[
            ("src/cart.ts", "export class Cart {\n  total = 1;\n}\n"),
            (
                "src/checkout.ts",
                "export function checkout(cart) {\n  return cart.total;\n}\n",
            ),
        ],
        &[("src/cart.ts", "export class Cart {\n  total = 2;\n}\n")],
    );
    assert_reads_undetermined_calls_found(
        &impact_markdown(tmp.path()),
        &impact_json(tmp.path()),
        "total",
        ("src/checkout.ts", 2),
    );
}

#[test]
fn a_rust_read_through_an_untyped_receiver_leaves_the_reads_undetermined_and_the_calls_found() {
    let tmp = repo(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "pub mod cart;\npub mod checkout;\n"),
            ("src/cart.rs", "pub struct Cart {\n    pub total: u32,\n}\n"),
            (
                "src/checkout.rs",
                "use fetch::rows;\n\npub fn totals() -> Vec<u32> {\n    rows().map(|c| c.total).collect()\n}\n",
            ),
        ],
        &[("src/cart.rs", "pub struct Cart {\n    pub total: u64,\n}\n")],
    );
    assert_reads_undetermined_calls_found(
        &impact_markdown(tmp.path()),
        &impact_json(tmp.path()),
        "total",
        ("src/checkout.rs", 4),
    );
}

/// The closure parameter over a `Vec<Cart>` local is a `Cart`: its read is a
/// resolved reference, where the sequence of an outside crate leaves it untyped.
#[test]
fn a_rust_closure_parameter_over_a_typed_sequence_reads_the_member_resolved() {
    let tmp = repo(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "pub mod cart;\npub mod checkout;\n"),
            ("src/cart.rs", "pub struct Cart {\n    pub total: u32,\n}\n"),
            (
                "src/checkout.rs",
                "use crate::cart::Cart;\n\npub fn totals(carts: Vec<Cart>) -> Vec<u32> {\n    carts.iter().map(|c| c.total).collect()\n}\n",
            ),
        ],
        &[("src/cart.rs", "pub struct Cart {\n    pub total: u64,\n}\n")],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("referenced from src/checkout.rs::totals"),
        "{md}"
    );
    assert!(!md.contains("callers not resolved"), "{md}");
}

#[test]
fn a_kotlin_read_through_an_untyped_receiver_leaves_the_reads_undetermined_and_the_calls_found() {
    let tmp = repo(
        &[
            (
                "src/main/kotlin/Cart.kt",
                "class Cart {\n    val total: Int = 1\n}\n",
            ),
            (
                "src/main/kotlin/Checkout.kt",
                "fun checkout(): Int {\n    val cart = fetch()\n    return cart.total\n}\n",
            ),
        ],
        &[(
            "src/main/kotlin/Cart.kt",
            "class Cart {\n    val total: Int = 2\n}\n",
        )],
    );
    assert_reads_undetermined_calls_found(
        &impact_markdown(tmp.path()),
        &impact_json(tmp.path()),
        "total",
        ("src/main/kotlin/Checkout.kt", 3),
    );
}

/// `it` over a `List<Cart>` parameter is a `Cart`: its read is a resolved
/// reference, where a sequence of an outside package leaves it untyped.
#[test]
fn a_kotlin_lambda_parameter_over_a_typed_list_reads_the_member_resolved() {
    let tmp = repo(
        &[
            (
                "src/main/kotlin/Cart.kt",
                "class Cart {\n    val total: Int = 1\n}\n",
            ),
            (
                "src/main/kotlin/Checkout.kt",
                "fun checkout(carts: List<Cart>): List<Int> = carts.map { it.total }\n",
            ),
        ],
        &[(
            "src/main/kotlin/Cart.kt",
            "class Cart {\n    val total: Int = 2\n}\n",
        )],
    );
    let md = impact_markdown(tmp.path());
    assert!(
        md.contains("referenced from src/main/kotlin/Checkout.kt::checkout"),
        "{md}"
    );
    assert!(!md.contains("callers not resolved"), "{md}");
}
