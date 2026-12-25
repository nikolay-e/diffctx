// The headline and `scope.complete` say no absence the answer does not know: not when the cap
// sheds the definitions whose search is open, and not beside a file that was never read.

use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use serde_json::Value;
use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx, init_repo, repo, write};

const RANGE: &str = "HEAD~1..HEAD";
const WHOLE: &str = "8000";

const SH_CALLER: &str = "#!/bin/sh\n. ./lib.sh\ngreet world\n";
const ZSH_HEAD: &str = "#!/bin/zsh\nsource ./lib.sh\nwhy=(a b)\n";

fn answer(repo: &Path, format: &str, budget: &str) -> String {
    let cache = TempDir::new().unwrap();
    let out = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache.path())
        .args([".", "--diff", RANGE, "--mode", "impact"])
        .args(["-f", format, "--budget", budget])
        .output()
        .expect("spawn diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn document(repo: &Path, budget: &str) -> Value {
    serde_json::from_str(&answer(repo, "json", budget)).unwrap()
}

fn headline(markdown: &str) -> &str {
    markdown
        .lines()
        .find(|line| line.starts_with("diffctx impact for"))
        .unwrap_or_else(|| panic!("no headline: {markdown}"))
}

fn scope_complete(document: &Value) -> bool {
    document["coverage"]["scope"]["complete"].as_bool().unwrap()
}

/// Eight overloads of one name, each called from a file of its own.
fn overloads() -> TempDir {
    const TYPES: [&str; 8] = [
        "int", "long", "float", "double", "boolean", "char", "short", "byte",
    ];
    let price = |prefix: &str| {
        let methods: String = TYPES
            .iter()
            .map(|t| {
                format!(
                    "    static String fmt({t} v) {{\n        return \"{prefix}\" + v;\n    }}\n"
                )
            })
            .collect();
        format!("public class Price {{\n{methods}}}\n")
    };
    let tmp = TempDir::new().unwrap();
    init_repo(tmp.path());
    write(tmp.path(), "src/Price.java", &price("a"));
    for (i, t) in TYPES.iter().enumerate() {
        write(
            tmp.path(),
            &format!("src/C{i}.java"),
            &format!(
                "public class C{i} {{\n    String show({t} v) {{\n        return Price.fmt(v);\n    }}\n}}\n"
            ),
        );
    }
    commit_all(tmp.path(), "one");
    write(tmp.path(), "src/Price.java", &price("b"));
    commit_all(tmp.path(), "two");
    tmp
}

fn functions(names: &[String], word: &str) -> String {
    let bodies: String = names
        .iter()
        .map(|name| format!("{name}() {{\n  echo \"{word} $1\"\n}}\n"))
        .collect();
    format!("#!/bin/sh\n{bodies}")
}

/// Changed functions of a `.sh` file, and the callers the second file holds, unchanged.
fn shell(names: &[String], caller: Option<(&str, &str)>) -> TempDir {
    let (before, after) = (functions(names, "hi"), functions(names, "hello"));
    let mut base = vec![("lib.sh", before.as_str())];
    base.extend(caller);
    repo(&base, &[("lib.sh", after.as_str())])
}

fn greet() -> Vec<String> {
    vec!["greet".to_string()]
}

fn zsh_calls(names: &[String]) -> String {
    let calls: String = names
        .iter()
        .map(|name| [name.as_str(), " \"${(j:, :)why}\"\n"].concat())
        .collect();
    [ZSH_HEAD, &calls].concat()
}

#[test]
fn shed_overloads_are_unresolved_callers_never_none() {
    let tmp = overloads();
    let markdown = answer(tmp.path(), "md", "300");
    let possible = document(tmp.path(), "300")["summary"]["possible"]
        .as_u64()
        .unwrap();
    assert!(possible > 0, "{markdown}");
    let headline = headline(&markdown);
    assert!(
        headline.contains("callers unresolved for `fmt`"),
        "{headline}"
    );
    assert!(
        headline.contains(&format!("{possible} possible")),
        "{headline}"
    );
    assert!(!headline.contains("no caller found"), "{headline}");
}

#[test]
fn the_budget_does_not_change_whether_the_scope_is_whole() {
    let tmp = overloads();
    assert_eq!(
        scope_complete(&document(tmp.path(), "300")),
        scope_complete(&document(tmp.path(), WHOLE))
    );
}

#[test]
fn shedding_every_definition_keeps_the_unread_file_in_the_scope() {
    let names: Vec<String> = (0..12).map(|i| format!("greet_{i}")).collect();
    let tmp = shell(&names, Some(("run.zsh", &zsh_calls(&names))));
    let shed = document(tmp.path(), "100");
    assert_eq!(
        shed["omitted"]["definitions"]["total"], 12,
        "the cap has to shed them all: {shed}"
    );
    assert!(!scope_complete(&shed), "{shed}");
    assert!(!scope_complete(&document(tmp.path(), WHOLE)));
}

#[test]
fn a_caller_in_an_unread_file_leaves_the_callers_unresolved() {
    let tmp = shell(&greet(), Some(("run.zsh", &zsh_calls(&greet()))));
    let markdown = answer(tmp.path(), "md", WHOLE);
    let headline = headline(&markdown);
    assert!(
        headline.contains("callers unresolved for `greet`"),
        "{headline}"
    );
    assert!(!headline.contains("no caller found"), "{headline}");
    assert!(markdown.contains("run.zsh"), "{markdown}");
    assert!(!scope_complete(&document(tmp.path(), WHOLE)));
}

#[test]
fn a_caller_in_a_read_file_is_found() {
    let tmp = shell(&greet(), Some(("run.sh", SH_CALLER)));
    let markdown = answer(tmp.path(), "md", WHOLE);
    assert!(
        headline(&markdown).contains("1 caller(s) outside the diff"),
        "{markdown}"
    );
    assert!(markdown.contains("called from run.sh"), "{markdown}");
}

#[test]
fn a_definition_nothing_calls_stays_a_zero_over_a_whole_scope() {
    let tmp = shell(&greet(), None);
    let markdown = answer(tmp.path(), "md", WHOLE);
    assert!(
        headline(&markdown).contains("0 caller(s) outside the diff"),
        "{markdown}"
    );
    assert!(scope_complete(&document(tmp.path(), WHOLE)));
}

fn hook(repo: &Path, cache: &Path, event: &str, name: &str) -> String {
    let payload = serde_json::json!({
        "session_id": "s1",
        "hook_event_name": name,
        "tool_name": "Bash",
        "cwd": repo.to_string_lossy(),
        "tool_input": {"command": "git commit -qam two"}
    })
    .to_string();
    let mut child = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache)
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .args(["hook", event])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hook");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
}

#[test]
fn a_hook_answer_of_ordinary_text_is_delivered_as_written() {
    let tmp = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    init_repo(tmp.path());
    write(tmp.path(), "lib.sh", &functions(&greet(), "hi"));
    write(tmp.path(), "run.sh", SH_CALLER);
    commit_all(tmp.path(), "one");
    write(tmp.path(), "lib.sh", &functions(&greet(), "hello"));
    hook(tmp.path(), cache.path(), "pretooluse", "PreToolUse");
    commit_all(tmp.path(), "two");
    let out = hook(tmp.path(), cache.path(), "posttooluse", "PostToolUse");
    let reply: Value =
        serde_json::from_str(out.trim()).unwrap_or_else(|_| panic!("no hook JSON: {out}"));
    let context = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.contains("lib.sh::greet"), "{context}");
    assert!(context.contains("called from run.sh"), "{context}");
    assert!(!context.contains("REDACTED"), "{context}");
}
