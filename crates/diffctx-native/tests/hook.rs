// `diffctx hook pretooluse` / `posttooluse` through the binary, on real git
// repositories, with the payloads Claude Code sends. The contract under test
// is the one a hook lives or dies by: the right answer when there is one,
// silence and exit 0 in every other case.

use std::io::Write as _;
use std::path::Path;
#[cfg(unix)]
use std::process::Command;
use std::process::Stdio;

use tempfile::TempDir;

mod support;
use diffctx_snapshot::snapshot::git_command;
use support::{commit_all, diffctx, git, scrubbed_sh, write};

/// `pricing.total` is edited in the working tree; `checkout.charge` calls it
/// from another file and `test_checkout.py` pins `charge`.
fn repo_with_pending_change() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "."]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return sum(i.price for i in items)\n",
    );
    write(
        repo,
        "shop/checkout.py",
        "from shop.pricing import total\n\n\ndef charge(cart):\n    return cart.pay(total(cart.items))\n",
    );
    write(
        repo,
        "shop/inventory.py",
        "def restock(item):\n    return item.count + 1\n",
    );
    write(
        repo,
        "shop/shelf.py",
        "from shop.inventory import restock\n\n\ndef refill(items):\n    return [restock(i) for i in items]\n",
    );
    write(
        repo,
        "tests/test_checkout.py",
        "from shop.checkout import charge\n\n\ndef test_charge_pays_the_total(cart):\n    assert charge(cart) == 30\n",
    );
    write(repo, "README.md", "# shop\n");
    commit_all(repo, "initial");
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.19, 2)\n",
    );
    tmp
}

struct Hook {
    stdout: String,
    code: Option<i32>,
    /// The event and command it answered, and the hook's own log line for the
    /// run: what a silent answer's failure names, so a red reads itself.
    call: String,
}

fn hook_with(repo: &Path, cache: &Path, event: &str, extra: &[&str], stdin: &str) -> Hook {
    hook_in_env(repo, cache, event, extra, &[], stdin)
}

fn hook_in_env(
    repo: &Path,
    cache: &Path,
    event: &str,
    extra: &[&str],
    env: &[(&str, &Path)],
    stdin: &str,
) -> Hook {
    let mut child = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache)
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .envs(env.iter().copied())
        .args(["hook", event])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hook");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let command = serde_json::from_str::<serde_json::Value>(stdin)
        .ok()
        .and_then(|doc| doc["tool_input"]["command"].as_str().map(str::to_string))
        .unwrap_or_default();
    let logged = std::fs::read_to_string(cache.join("diffctx").join("hook-runs.log"))
        .ok()
        .and_then(|log| log.lines().last().map(str::to_string))
        .unwrap_or_else(|| "no log line".to_string());
    Hook {
        stdout: String::from_utf8(out.stdout).unwrap(),
        code: out.status.code(),
        call: format!("{event} `{command}`, its log line: {logged}"),
    }
}

fn hook(repo: &Path, cache: &Path, stdin: &str) -> Hook {
    hook_with(repo, cache, "pretooluse", &[], stdin)
}

fn payload_for(event: &str, repo: &Path, command: &str) -> String {
    serde_json::json!({
        "session_id": "s1",
        "hook_event_name": event,
        "tool_name": "Bash",
        "cwd": repo.to_string_lossy(),
        "tool_input": {"command": command}
    })
    .to_string()
}

fn payload(repo: &Path, command: &str) -> String {
    payload_for("PreToolUse", repo, command)
}

fn output_of(h: &Hook, event: &str) -> serde_json::Value {
    let doc: serde_json::Value = serde_json::from_str(h.stdout.trim())
        .unwrap_or_else(|_| panic!("no hook JSON: {:?} from {}", h.stdout, h.call));
    assert_eq!(doc["hookSpecificOutput"]["hookEventName"], event);
    doc["hookSpecificOutput"].clone()
}

fn context_of(h: &Hook) -> String {
    let doc: serde_json::Value = serde_json::from_str(h.stdout.trim())
        .unwrap_or_else(|_| panic!("no hook JSON: {:?} from {}", h.stdout, h.call));
    doc["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_string()
}

fn in_session(session: &str, payload: &str) -> String {
    let mut doc: serde_json::Value = serde_json::from_str(payload).unwrap();
    doc["session_id"] = serde_json::Value::String(session.to_string());
    doc.to_string()
}

fn payload_in_session(session: &str, repo: &Path, command: &str) -> String {
    in_session(session, &payload(repo, command))
}

/// `command` as the Bash tool runs it: through `sh`, in `cwd`. A line that
/// fails is still a line the agent ran.
fn sh(cwd: &Path, env: &[(&str, &Path)], command: &str) {
    scrubbed_sh(cwd, command)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("run sh");
}

/// One line as the agent runs it in `session`: its `PreToolUse`, which
/// only records the refs, the line itself, then the `PostToolUse` whose
/// answer is returned.
fn line_in(session: &str, cwd: &Path, cache: &Path, env: &[(&str, &Path)], command: &str) -> Hook {
    let pre = hook_in_env(
        cwd,
        cache,
        "pretooluse",
        &[],
        env,
        &payload_in_session(session, cwd, command),
    );
    assert_eq!(
        (pre.code, pre.stdout.as_str()),
        (Some(0), ""),
        "{command}: a recording line is answered once it ran"
    );
    sh(cwd, env, command);
    let after = in_session(session, &payload_for("PostToolUse", cwd, command));
    hook_in_env(cwd, cache, "posttooluse", &[], env, &after)
}

fn run_line(repo: &Path, cache: &Path, command: &str) -> Hook {
    line_in("s1", repo, cache, &[], command)
}

#[test]
fn a_change_one_session_was_shown_is_news_to_the_next() {
    // The marker used to be keyed by content alone, so a second session
    // committing content the first had reviewed got silence (#323).
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    let inspect_in = |session: &str| {
        let diff = in_session(session, &payload_for("PostToolUse", repo, "git diff"));
        hook_with(repo, cache.path(), "posttooluse", &[], &diff)
    };
    assert!(answered(&inspect_in("one")));
    assert_eq!(
        inspect_in("one").stdout,
        "",
        "the same session is not told twice"
    );
    let other = line_in("two", repo, cache.path(), &[], "git commit -am vat");
    let context = context_of(&other);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("shown earlier"), "{context}");
}

/// A manual impact run counts as the review, whether it names the working
/// tree against `HEAD` or leaves the diff to the default.
#[test]
fn a_manual_impact_run_counts_as_the_review() {
    for args in [
        &["--diff", "HEAD", "--mode", "impact", "-q"][..],
        &["--mode", "impact", "-q"][..],
    ] {
        let tmp = repo_with_pending_change();
        let repo = tmp.path();
        let cache = TempDir::new().unwrap();
        let manual = diffctx()
            .current_dir(repo)
            .env("DIFFCTX_CACHE_DIR", cache.path())
            .args(args)
            .stdout(Stdio::null())
            .status()
            .expect("run diffctx");
        assert!(manual.success(), "{args:?}");
        let h = run_line(repo, cache.path(), "git commit -am 'vat'");
        assert_reminder(&h);
    }
}

/// A line that recorded a change whose impact the agent already read: one
/// line that names what was shown, never the listing again and never
/// silence (#346, #501).
fn assert_reminder(h: &Hook) {
    assert_eq!(h.code, Some(0));
    let context = output_of(h, "PostToolUse")["additionalContext"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        context.starts_with("diffctx: this command recorded a change whose impact was"),
        "{context}"
    );
    assert!(
        context.contains("1 caller(s) outside the diff"),
        "{context}"
    );
    assert!(!context.contains("shop/checkout.py::charge"), "{context}");
    assert_eq!(context.lines().count(), 1, "{context}");
}

#[test]
fn a_commit_with_an_outside_caller_gets_the_impact_once() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let first = run_line(repo, cache.path(), "git commit -am 'vat'");
    assert_eq!(first.code, Some(0));
    let context = context_of(&first);
    assert!(
        context.starts_with("diffctx reviewed what this commit recorded."),
        "{context}"
    );
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(
        context.contains("reachable from tests: tests/test_checkout.py"),
        "{context}"
    );
    // Its one caller is reached by a test: nothing in it asks for a check (#656).
    assert!(!context.contains("before going on"), "{context}");
    assert!(context.chars().count() <= 9_200, "{}", context.len());
    let out = output_of(&first, "PostToolUse");
    assert!(
        out.get("permissionDecision").is_none(),
        "no gate by default"
    );

    let again = run_line(repo, cache.path(), "git commit -am 'vat'");
    assert_eq!(again.code, Some(0));
    assert_eq!(again.stdout, "", "a line that records nothing says nothing");
}

/// #524: a session keeps the plugin it started with. Its hook says once per
/// session that a newer version is installed beside it, without dropping the
/// review, and every log line names the version that wrote it.
#[test]
fn an_older_pin_says_once_per_session_that_a_newer_one_is_installed() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let plugins = TempDir::new().unwrap();
    let repo = tmp.path();
    let running = env!("CARGO_PKG_VERSION");
    let root = plugins.path().join(running);
    for dir in [
        running,
        "999.0.0rc1",
        "999.0.0-b.2",
        "998.0.0",
        "1000.0",
        "not-a-version",
    ] {
        std::fs::create_dir_all(plugins.path().join(dir)).unwrap();
    }
    let env = [("CLAUDE_PLUGIN_ROOT", root.as_path())];
    let notice = format!("diffctx 999.0.0rc1 is installed; this session runs {running}.");
    let pre = |session: &str| {
        hook_in_env(
            repo,
            cache.path(),
            "pretooluse",
            &[],
            &env,
            &payload_in_session(session, repo, "git commit -am vat"),
        )
    };

    let first = pre("s1");
    assert!(context_of(&first).starts_with(&notice), "{}", first.stdout);

    sh(repo, &[], "git commit -am vat");
    let post = hook_in_env(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &env,
        &in_session(
            "s1",
            &payload_for("PostToolUse", repo, "git commit -am vat"),
        ),
    );
    let review = context_of(&post);
    assert!(!review.contains(&notice), "once per session: {review}");
    assert!(review.contains("shop/checkout.py::charge"), "{review}");

    assert!(
        context_of(&pre("s2")).starts_with(&notice),
        "a new session hears it"
    );

    let same = TempDir::new().unwrap();
    let current = same.path().join(running);
    std::fs::create_dir_all(&current).unwrap();
    let quiet = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &[],
        &[("CLAUDE_PLUGIN_ROOT", current.as_path())],
        &payload_in_session("s3", repo, "git status"),
    );
    assert_eq!(quiet.stdout, "", "nothing newer, nothing said");

    // A build no release pipeline made says so: it shares the release's
    // version, and only the mark tells its runs from the release's (#570).
    let label = diffctx_answer::run_provenance::BUILD_LABEL;
    assert!(label == running || label == format!("{running}+source"));
    let log = hook_log(cache.path());
    assert!(
        log.lines().all(|l| l.split(' ').next_back() == Some(label)),
        "{log}"
    );
}

/// #527: a search later on the line (here over the commit's own log, a
/// file outside git) must not take the answer from what the line recorded.
#[test]
fn a_commit_line_that_then_greps_its_log_is_still_reviewed() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let log = cache.path().join("commit.log");
    let command = format!(
        "git commit -am 'vat' > '{log}' 2>&1; echo \"exit=$?\"; grep -E 'Failed|modified' '{log}' | head; git log --oneline -1",
        log = log.display()
    );
    let h = run_line(repo, cache.path(), &command);
    assert_eq!(h.code, Some(0));
    let context = context_of(&h);
    assert!(
        context.starts_with("diffctx reviewed what this commit recorded."),
        "{context}"
    );
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
}

/// #405: a subshell's parentheses are words of their own, and its `cd`
/// ends with it.
#[test]
fn a_subshell_add_before_a_commit_is_reviewed() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let h = run_line(
        repo,
        cache.path(),
        "(cd shop && git add pricing.py) && git commit -m vat",
    );
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(
        !context.contains("did not analyse"),
        "a directory inside the call's own repository names no other: {context}"
    );
}

/// #405: a comment's apostrophe opens no quote, and an odd `"` inside
/// `-m "$(cat <<'EOF' … EOF)"` closes nothing.
#[test]
fn comments_and_heredoc_messages_keep_their_commit() {
    let answered = |command: &str| {
        let tmp = repo_with_pending_change();
        let cache = TempDir::new().unwrap();
        let h = run_line(tmp.path(), cache.path(), command);
        assert_eq!(h.code, Some(0));
        context_of(&h)
    };
    let commented = answered("# Don't forget the tests\ngit add -A && git commit -m vat");
    assert!(
        commented.contains("shop/checkout.py::charge"),
        "{commented}"
    );
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    // Recorded before it runs. Not run: bash 3.2, macOS's `sh`, cannot parse
    // this line itself.
    let cache = TempDir::new().unwrap();
    let message = "git commit -am \"$(cat <<'EOF'\nSupport 5\" screens (and more)\nEOF\n)\"";
    let h = hook(repo, cache.path(), &payload(repo, message));
    assert_eq!(h.stdout, "");
    let line = last_log_line(cache.path());
    assert!(line.contains(" recorded "), "{line}");
}

#[test]
fn a_plain_commit_reviews_the_index_not_the_working_tree() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    // pricing is staged; inventory is edited but NOT staged.
    git(repo, &["add", "shop/pricing.py"]);
    add_unrelated_edit(repo);
    let context = context_of(&run_line(repo, cache.path(), "git commit -m 'vat'"));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(
        !context.contains("shop/shelf.py"),
        "the unstaged inventory edit is not part of this commit: {context}"
    );

    // `-a` takes the working tree, and the inventory caller with it.
    let context = context_of(&run_line(repo, cache.path(), "git commit -am 'restock'"));
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
}

/// #454: a commit of code this build reads as text is not silence — the
/// hook saying nothing read as "nothing outside the diff is reached".
#[test]
fn a_commit_of_unparsed_code_says_it_was_not_analysed() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "shop/pricing.py"]);
    write(repo, "num/solver.f90", "module solver\nend module solver\n");
    commit_all(repo, "solver");
    write(
        repo,
        "num/solver.f90",
        "module solver\ncontains\n  subroutine step(x)\n    real :: x\n  end subroutine step\nend module solver\n",
    );
    let h = run_line(repo, cache.path(), "git commit -am solver");
    assert_eq!(h.code, Some(0));
    let context = context_of(&h);
    assert!(context.contains("1 not analysed"), "{context}");
    assert!(
        context.contains("fortran (no grammar in this build): num/solver.f90"),
        "{context}"
    );
}

/// #464: an empty answer is one line, so that no block means the hook did
/// not run, never "reviewed, nothing".
#[test]
fn a_change_nothing_depends_on_says_so_in_one_line() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "shop/pricing.py"]);
    write(repo, "README.md", "# shop\n\nVAT included.\n");
    let h = run_line(
        repo,
        cache.path(),
        "git add README.md && git commit -qm docs",
    );
    assert_eq!(h.code, Some(0));
    let context = context_of(&h);
    assert!(
        context.contains("reaches nothing outside the diff"),
        "{context}"
    );
    assert_eq!(context.lines().count(), 1, "{context}");
    assert!(!h.stdout.contains("permissionDecision"), "{}", h.stdout);
    assert!(last_log_line(cache.path()).contains(" empty "));
}

#[test]
fn a_push_names_the_range_since_upstream() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let remote = TempDir::new().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "."]);
    git(
        repo,
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    git(repo, &["push", "-q", "-u", "origin", "HEAD"]);
    commit_all(repo, "vat");
    let h = run_line(repo, cache.path(), "git push");
    assert_eq!(h.code, Some(0));
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
}

/// A branch the remote does not have yet sends what it holds past the
/// remote's default branch.
#[test]
fn a_push_of_a_new_branch_is_measured_from_the_remote_default() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let remote = TempDir::new().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "."]);
    git(
        repo,
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    git(repo, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
    // No tracking branch, and no origin/HEAD after a plain `remote add`.
    git(repo, &["checkout", "-q", "-b", "topic"]);
    commit_all(repo, "vat");
    let h = run_line(repo, cache.path(), "git push origin HEAD");
    assert_eq!(h.code, Some(0));
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
}

#[test]
fn a_push_with_no_remote_at_all_is_silence() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    commit_all(repo, "vat");
    let h = run_line(repo, cache.path(), "git push origin main");
    assert_eq!(h.code, Some(0));
    assert_eq!(h.stdout, "");
}

/// On `main`: `origin` has the first commit as `release` and `old`, and
/// `restock` (called by `shelf.refill`) as `main`. Local `feature` adds
/// `total` (called by `checkout.charge`), local `main` adds `rate` (called
/// by `invoice.bill`); neither is pushed.
fn repo_with_branches_beside_origin() -> (TempDir, TempDir) {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let vat = std::fs::read_to_string(repo.join("shop/pricing.py")).unwrap();
    git(repo, &["checkout", "-q", "--", "shop/pricing.py"]);
    write(repo, "shop/tax.py", "def rate(country):\n    return 0.19\n");
    write(
        repo,
        "shop/invoice.py",
        "from shop.tax import rate\n\n\ndef bill(order):\n    return order.amount * (1 + rate(order.country))\n",
    );
    commit_all(repo, "tax");
    git(repo, &["branch", "-M", "main"]);
    let remote = TempDir::new().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "."]);
    git(
        repo,
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    git(
        repo,
        &[
            "push",
            "-q",
            "origin",
            "HEAD:refs/heads/release",
            "HEAD:refs/heads/old",
        ],
    );
    add_unrelated_edit(repo);
    commit_all(repo, "restock");
    git(repo, &["push", "-q", "-u", "origin", "main"]);
    git(repo, &["remote", "set-head", "origin", "main"]);
    git(repo, &["checkout", "-q", "-b", "feature"]);
    write(repo, "shop/pricing.py", &vat);
    commit_all(repo, "total");
    git(repo, &["checkout", "-q", "main"]);
    write(
        repo,
        "shop/tax.py",
        "def rate(country):\n    return 0.07 if country == 'reduced' else 0.19\n",
    );
    commit_all(repo, "rate");
    (tmp, remote)
}

/// #416: a push reviews the ref it moved. From `main`, `git push origin
/// feature` reviewed `main`'s own unpushed commit, or logged "clean" once
/// `main` had none, and never the feature commit it sends.
#[test]
fn a_push_reviews_the_ref_it_names_not_the_current_branch() {
    // A branch `origin` does not have yet, and one it has, forced.
    for command in [
        "git push origin feature",
        "git push -u origin +feature:main",
    ] {
        let (tmp, _remote) = repo_with_branches_beside_origin();
        let cache = TempDir::new().unwrap();
        let context = context_of(&run_line(tmp.path(), cache.path(), command));
        assert!(
            context.contains("shop/checkout.py::charge"),
            "{command}: {context}"
        );
        assert!(
            !context.contains("shop/invoice.py"),
            "{command}: main's own commit is not what it sends: {context}"
        );
    }
    // Pushed again, a branch sends only what it gained since.
    let (tmp, _remote) = repo_with_branches_beside_origin();
    let repo = tmp.path();
    git(repo, &["push", "-q", "origin", "feature"]);
    git(repo, &["checkout", "-q", "feature"]);
    write(
        repo,
        "shop/inventory.py",
        "def restock(item):\n    return item.count + 3\n",
    );
    commit_all(repo, "restock on feature");
    git(repo, &["checkout", "-q", "main"]);
    let cache = TempDir::new().unwrap();
    let context = context_of(&run_line(repo, cache.path(), "git push origin feature"));
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
    assert!(!context.contains("shop/checkout.py::charge"), "{context}");
}

/// One push of several refs reviews the first it moved and counts the
/// rest, never the current branch in their place (#416).
#[test]
fn a_push_of_several_refs_reviews_one_and_counts_the_rest() {
    for command in ["git push origin feature main", "git push --all origin"] {
        let (tmp, _remote) = repo_with_branches_beside_origin();
        let cache = TempDir::new().unwrap();
        let context = context_of(&run_line(tmp.path(), cache.path(), command));
        assert!(
            context.contains("1 other pushed ref(s) are not analysed"),
            "{command}: {context}"
        );
        assert!(
            context.contains("shop/checkout.py::charge"),
            "{command}: {context}"
        );
    }
}

#[test]
fn a_push_that_only_deletes_is_silence() {
    for command in [
        "git push origin :old",
        "git push origin +:old",
        "git push origin --delete old",
        "git push -fd origin old",
    ] {
        let (tmp, _remote) = repo_with_branches_beside_origin();
        let cache = TempDir::new().unwrap();
        let h = run_line(tmp.path(), cache.path(), command);
        assert_eq!(h.code, Some(0), "{command}");
        assert_eq!(h.stdout, "", "{command}: {}", last_log_line(cache.path()));
    }
}

/// #416: `gh pr create --base release` opens the PR against `release`,
/// which lacks `restock` too; `--head` names the branch it is opened from.
#[test]
fn a_pull_request_reviews_the_branches_it_names() {
    let (tmp, _remote) = repo_with_branches_beside_origin();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "feature"]);
    let cache = TempDir::new().unwrap();
    let h = hook(
        repo,
        cache.path(),
        &payload(repo, "gh pr create --base release --fill"),
    );
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
    git(repo, &["checkout", "-q", "main"]);
    let cache = TempDir::new().unwrap();
    let h = hook(
        repo,
        cache.path(),
        &payload(repo, "gh pr create -B main --head feature --fill"),
    );
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("shop/invoice.py"), "{context}");
}

/// #416: a ref only the shell can name, or one the repository does not
/// have, moves nothing and is answered with nothing, never with the current
/// branch; a PR base nothing resolves is logged unresolved.
#[test]
fn a_ref_the_line_does_not_resolve_is_logged_not_replaced() {
    let (tmp, _remote) = repo_with_branches_beside_origin();
    let repo = tmp.path();
    for command in [
        "git push origin \"$BRANCH\"",
        "git push origin nope",
        "git push origin feature:",
    ] {
        let cache = TempDir::new().unwrap();
        let h = run_line(repo, cache.path(), command);
        assert_eq!(h.code, Some(0), "{command}");
        assert_eq!(h.stdout, "", "{command}");
    }
    let cache = TempDir::new().unwrap();
    let h = hook(
        repo,
        cache.path(),
        &payload(repo, "gh pr create --base nope --fill"),
    );
    assert_eq!(h.stdout, "");
    let line = last_log_line(cache.path());
    assert!(line.contains(" unresolved-ref "), "{line}");
}

/// A PR base nothing resolves is "unresolved-ref" by git's exit status, not by
/// the English of its refusal: the same log line when git speaks German.
#[cfg(unix)]
#[test]
fn an_unresolved_pr_base_is_logged_unresolved_in_any_language() {
    let (tmp, _remote) = repo_with_branches_beside_origin();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let path = support::path_with_translated_git(tools.path());
    let env = [("PATH", Path::new(&path))];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &[],
        &env,
        &payload(repo, "gh pr create --base nope --fill"),
    );
    assert_eq!(h.stdout, "");
    let line = last_log_line(cache.path());
    assert!(line.contains(" unresolved-ref "), "{line}");
}

/// A directory that is no repository is "not-git" by what the file system and
/// git's exit status say, not by git's words.
#[cfg(unix)]
#[test]
fn a_directory_that_is_no_repository_is_not_git_in_any_language() {
    let plain = TempDir::new().unwrap();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let path = support::path_with_translated_git(tools.path());
    let env = [("PATH", Path::new(&path))];
    let h = hook_in_env(
        plain.path(),
        cache.path(),
        "pretooluse",
        &[],
        &env,
        &payload(plain.path(), "gh pr create --fill"),
    );
    assert_eq!(h.stdout, "");
    let line = last_log_line(cache.path());
    assert!(line.contains(" not-git "), "{line}");
}

/// A `.git` directory with no part of a repository in it is one git walks past:
/// a place under it is no repository. One that lost a part is git's refusal.
#[test]
fn a_git_directory_with_nothing_of_a_repository_in_it_is_no_repository() {
    for (left, outcome) in [("ci-changed", " not-git "), ("HEAD", " error:git ")] {
        let plain = TempDir::new().unwrap();
        let cache = TempDir::new().unwrap();
        write(
            plain.path(),
            &format!(".git/{left}"),
            "ref: refs/heads/main\n",
        );
        write(
            plain.path(),
            "shop/checkout.py",
            "def total():\n    return 1\n",
        );
        let search = search_payload(&plain.path().join("shop"), "Grep", "total");
        hook_with(plain.path(), cache.path(), "posttooluse", &[], &search);
        let line = last_log_line(cache.path());
        assert!(line.contains(outcome), "{left}: {line}");
    }
}

/// One command line's `PreToolUse` and `PostToolUse` in `session`, with what
/// the line does in between.
fn hook_pair(session: &str, repo: &Path, cache: &Path, command: &str, runs: impl FnOnce()) -> Hook {
    hook(repo, cache, &payload_in_session(session, repo, command));
    runs();
    let after = in_session(session, &payload_for("PostToolUse", repo, command));
    hook_with(repo, cache, "posttooluse", &[], &after)
}

/// #406: after a `git commit` that landed nothing, a commit another session
/// made seconds earlier is no "commit that just landed"; nor is one that
/// replaced `HEAD` while the line ran.
#[test]
fn a_commit_that_landed_nothing_is_not_answered_with_another_sessions_commit() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    // Session `a` commits.
    commit_all(repo, "vat");
    // Nothing staged: git prints "nothing to commit" and HEAD stays.
    let h = hook_pair(
        "b",
        repo,
        cache.path(),
        "git commit -m y; git status",
        || {},
    );
    assert_eq!(h.stdout, "", "{}", last_log_line(cache.path()));
    let h = hook_pair("b", repo, cache.path(), "git commit -qam z", || {
        git(repo, &["reset", "-q", "--hard", "HEAD~1"]);
        add_unrelated_edit(repo);
        commit_all(repo, "restock elsewhere");
    });
    assert_eq!(h.stdout, "", "{}", last_log_line(cache.path()));
}

/// fj#537: whose a commit is takes the calls' own records, not every marker
/// the cache keeps, and whether the cache can be written is asked once.
#[test]
fn whose_a_commit_is_reads_only_the_calls_records() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let seen = cache.path().join("diffctx").join("seen");
    std::fs::create_dir_all(&seen).unwrap();
    for n in 0..300 {
        std::fs::write(seen.join(format!("id-{n}")), "shown").unwrap();
    }
    let payload = |event: &str| payload_for(event, repo, "./land.sh");
    hook_with(
        repo,
        cache.path(),
        "pretooluse",
        &[],
        &payload("PreToolUse"),
    );
    commit_all(repo, "vat");
    let profile = cache.path().join("run.jsonl");
    let h = hook_in_env(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &[("DIFFCTX_PROFILE", profile.as_path())],
        &payload("PostToolUse"),
    );
    assert!(
        h.stdout.contains("shop/checkout.py::charge"),
        "{}",
        h.stdout
    );
    let run = std::fs::read_to_string(&profile).unwrap();
    let count = |name: &str| {
        let doc: serde_json::Value = serde_json::from_str(run.lines().last().unwrap()).unwrap();
        doc["counts"][name].as_u64().unwrap_or(0)
    };
    assert_eq!(count("hook.cache.probed"), 1, "{run}");
    assert!((1..20).contains(&count("hook.markers.read")), "{run}");
}

/// gh#894: a line that cannot record anything is never answered, whatever
/// moved in the checkout while it ran; the commit a peer made meanwhile is not
/// lost, the push that would publish it names it as one this session did not
/// make.
#[test]
fn a_peer_commit_during_a_read_only_line_is_no_notice_and_a_push_names_it() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let command = "git rev-parse HEAD; jq -r '.commit.timestamp' meta.json";
    let h = hook_pair("b", repo, cache.path(), command, || {
        commit_all(repo, "held back by a peer");
    });
    assert_eq!(h.stdout, "", "{}", last_log_line(cache.path()));
    let pushed = line_in("b", repo, cache.path(), &[], "git push -q origin HEAD:main");
    let context = context_of(&pushed);
    assert!(context.contains("did not make"), "{context}");
    assert!(context.contains("held back by a peer"), "{context}");
}

/// An amend replaces `HEAD` on its parent: what it records is measured from
/// that parent, the earlier commit's change included, whatever staged it.
#[test]
fn an_amend_is_reviewed_onto_the_parent() {
    for (command, takes_inventory) in [
        (
            "git add docs/NOTES.md && git commit -q --amend --no-edit",
            false,
        ),
        ("git commit -qa --amend --no-edit", true),
    ] {
        let tmp = repo_with_pending_change();
        let cache = TempDir::new().unwrap();
        let repo = tmp.path();
        commit_all(repo, "vat");
        write(repo, "docs/NOTES.md", "fixup\n");
        add_unrelated_edit(repo);
        let context = context_of(&run_line(repo, cache.path(), command));
        assert!(
            context.contains("shop/checkout.py::charge"),
            "{command}: {context}"
        );
        assert_eq!(
            context.contains("shop/shelf.py::refill"),
            takes_inventory,
            "{command}: {context}"
        );
    }
}

/// A commit made after an amend on the same line grows from the amended
/// commit, which is not a descendant of where the line started: the review
/// runs from the amend's parent to the later commit.
#[test]
fn a_commit_after_an_amend_on_one_line_is_reviewed_with_it() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    commit_all(repo, "vat");
    write(repo, "docs/NOTES.md", "fixup\n");
    add_unrelated_edit(repo);
    let command = "git add docs/NOTES.md && git commit -q --amend --no-edit && git add -A && git commit -qm second";
    let context = context_of(&run_line(repo, cache.path(), command));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
}

/// A Claude Code transcript at `dir/b.jsonl` whose session edited `edited`;
/// `by_subagent` was edited by a subagent of it, whose transcript sits in
/// `dir/b/subagents/`.
fn transcript(
    dir: &Path,
    edited: &[std::path::PathBuf],
    by_subagent: &[std::path::PathBuf],
) -> std::path::PathBuf {
    let calls = |tool: &str, paths: &[std::path::PathBuf]| -> String {
        let mut lines = vec![
            serde_json::json!({"type": "user", "sessionId": "b", "message": {"role": "user", "content": "what changed?"}})
                .to_string(),
        ];
        lines.extend(paths.iter().map(|p| {
            serde_json::json!({"type": "assistant", "sessionId": "b", "message": {"role": "assistant", "content": [
                {"type": "tool_use", "id": "t1", "name": tool, "input": {"file_path": p, "content": "x"}}
            ]}})
            .to_string()
        }));
        lines.join("\n") + "\n"
    };
    let main = dir.join("b.jsonl");
    std::fs::write(&main, calls("Edit", edited)).unwrap();
    let subagents = dir.join("b").join("subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    std::fs::write(subagents.join("agent-1.jsonl"), calls("Write", by_subagent)).unwrap();
    main
}

fn inspect_with_transcript(repo: &Path, command: &str, transcript: Option<&Path>) -> Hook {
    let mut doc: serde_json::Value =
        serde_json::from_str(&payload_for("PostToolUse", repo, command)).unwrap();
    if let Some(t) = transcript {
        doc["transcript_path"] = serde_json::Value::String(t.to_string_lossy().to_string());
    }
    let cache = TempDir::new().unwrap();
    hook_with(repo, cache.path(), "posttooluse", &[], &doc.to_string())
}

/// #404: in a checkout another session shares, an inspection reviews the
/// files this session's own transcript edited and only counts the rest;
/// without a transcript to tell, it says so.
#[test]
fn an_inspection_reviews_only_what_this_session_edited() {
    // `pricing.total` is another session's uncommitted edit.
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let dir = TempDir::new().unwrap();
    let nothing = transcript(dir.path(), &[], &[]);
    let h = inspect_with_transcript(repo, "git status", Some(&nothing));
    assert_eq!(h.stdout, "", "this session edited nothing");

    add_unrelated_edit(repo);
    let inventory = repo.join("shop/inventory.py");
    for (edited, by_subagent) in [(vec![inventory.clone()], vec![]), (vec![], vec![inventory])] {
        let dir = TempDir::new().unwrap();
        let own = transcript(dir.path(), &edited, &by_subagent);
        let h = inspect_with_transcript(repo, "git diff", Some(&own));
        assert!(h.stdout.contains("shop/shelf.py::refill"), "{}", h.stdout);
        assert!(
            !h.stdout.contains("shop/checkout.py::charge"),
            "{}",
            h.stdout
        );
        assert!(
            h.stdout.contains(
                "1 other changed file(s) show no write by this session or its subagents and are read as committed: shop/pricing.py."
            ),
            "{}",
            h.stdout
        );
    }

    let missing = dir.path().join("gone.jsonl");
    for transcript in [None, Some(missing.as_path())] {
        let h = inspect_with_transcript(repo, "git diff", transcript);
        assert!(
            h.stdout.contains("shop/checkout.py::charge"),
            "{}",
            h.stdout
        );
        assert!(
            h.stdout.contains("cannot tell this session's edits"),
            "{}",
            h.stdout
        );
    }
}

/// A merge reviews what it brings in, not our own commits; `--squash`
/// records nothing, and the commit that follows it is what is reviewed.
#[test]
fn a_merge_reviews_the_branch_not_our_own_commits() {
    let diverged = || {
        let tmp = repo_with_pending_change();
        let repo = tmp.path();
        git(repo, &["checkout", "-q", "-b", "topic"]);
        commit_all(repo, "vat on topic");
        git(repo, &["checkout", "-q", "-"]);
        // Diverge: main edits inventory, which topic never touched.
        add_unrelated_edit(repo);
        commit_all(repo, "restock more");
        tmp
    };
    let tmp = diverged();
    let cache = TempDir::new().unwrap();
    let context = context_of(&run_line(tmp.path(), cache.path(), "git merge topic"));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(
        !context.contains("shop/shelf.py"),
        "our own inventory commit is not what the merge brings in: {context}"
    );

    let tmp = diverged();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    let squash = run_line(repo, cache.path(), "git merge --squash topic");
    assert_eq!(squash.stdout, "", "{}", last_log_line(cache.path()));
    let context = context_of(&run_line(repo, cache.path(), "git commit -m squashed"));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
}

/// A pick reviews the commits it picked, all of them, a Latin-1 file among
/// them included.
#[test]
fn a_cherry_pick_reviews_the_picked_commits() {
    let topic = || {
        let tmp = repo_with_pending_change();
        let repo = tmp.path();
        git(repo, &["stash", "-q"]);
        std::fs::write(repo.join("shop/names.py"), b"NAME = '\xe9t\xe9'\n").unwrap();
        commit_all(repo, "names");
        git(repo, &["checkout", "-q", "-b", "topic"]);
        std::fs::write(repo.join("shop/names.py"), b"NAME = '\xe9t\xe9 2'\n").unwrap();
        commit_all(repo, "names on topic");
        git(repo, &["stash", "pop", "-q"]);
        commit_all(repo, "vat on topic");
        add_unrelated_edit(repo);
        commit_all(repo, "restock on topic");
        git(repo, &["checkout", "-q", "-"]);
        tmp
    };
    for (command, takes_restock) in [
        ("git cherry-pick topic~1", false),
        ("git cherry-pick -x topic~2 topic~1 topic", true),
    ] {
        let tmp = topic();
        let cache = TempDir::new().unwrap();
        let context = context_of(&run_line(tmp.path(), cache.path(), command));
        assert!(
            context.contains("shop/checkout.py::charge"),
            "{command}: {context}"
        );
        assert_eq!(
            context.contains("shop/shelf.py::refill"),
            takes_restock,
            "{command}: {context}"
        );
    }
}

#[test]
fn a_diff_after_a_cd_to_where_the_call_already_is_is_an_inspection() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    // A shell drops the backslashes of an unquoted Windows path.
    let spelled = |dir: &Path| dir.display().to_string().replace('\\', "/");
    let here = spelled(repo);
    let elsewhere = repo_with_pending_change();
    for (line, own) in [
        (format!("cd {here} && git diff"), true),
        (format!("git -C {here}/ diff"), true),
        (
            format!("cd {} && git diff", spelled(elsewhere.path())),
            false,
        ),
        ("cd shop && git diff".to_string(), false),
    ] {
        let cache = TempDir::new().unwrap();
        assert_eq!(answered(&inspect(repo, cache.path(), &line)), own, "{line}");
    }
}

#[test]
fn a_git_diff_the_agent_ran_gets_the_impact_after_it() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, "git diff"),
    );
    assert_eq!(h.code, Some(0));
    let out = output_of(&h, "PostToolUse");
    let context = out["additionalContext"].as_str().unwrap();
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(out.get("permissionDecision").is_none());

    // The commit that follows is the same content: a reminder, not a repeat.
    let again = run_line(repo, cache.path(), "git commit -am vat");
    assert_reminder(&again);

    // A historical diff is not the pending change — with a real HEAD~1 and
    // a fresh pending edit, so the silence comes from the verb, not from an
    // unresolvable revision.
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.2, 2)\n",
    );
    let cache2 = TempDir::new().unwrap();
    let h = hook_with(
        repo,
        cache2.path(),
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, "git diff HEAD~1..HEAD"),
    );
    assert_eq!(h.stdout, "");
    let h = hook_with(
        repo,
        cache2.path(),
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, "git diff"),
    );
    assert!(
        h.stdout.contains("shop/checkout.py::charge"),
        "{}",
        h.stdout
    );
}

#[test]
fn one_change_through_status_diff_add_and_commit_is_shown_once() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    // Untracked files make the worktree diff and the index diff different
    // patches; the answer for the reader is the same.
    write(repo, "NOTES.txt", "scratch\n");
    let shown = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, "git status"),
    );
    assert!(
        shown.stdout.contains("shop/checkout.py::charge"),
        "{}",
        shown.stdout
    );
    git(repo, &["add", "-A"]);
    for command in ["git diff --cached", "git status"] {
        let again = hook_with(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &payload_for("PostToolUse", repo, command),
        );
        assert_eq!(again.stdout, "", "{command} repeated the same answer");
    }
    let commit = run_line(repo, cache.path(), "git commit -m vat");
    assert_reminder(&commit);
}

#[test]
fn the_strict_gate_denies_once_with_the_impact_attached() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let gated = |cache: &Path, command: &str| {
        hook_with(
            repo,
            cache,
            "pretooluse",
            &["--gate"],
            &payload(repo, command),
        )
    };
    // A line that stages for itself is asked to stage first: the gate never
    // predicts what a command will stage (#508).
    for command in [
        "git commit -am vat",
        "git add -A && git commit -m vat",
        "git commit --pathspec-from-file=paths.txt -m vat",
    ] {
        let out = output_of(&gated(cache.path(), command), "PreToolUse");
        assert_eq!(out["permissionDecision"], "deny", "{command}");
        let reason = out["permissionDecisionReason"].as_str().unwrap();
        assert!(reason.contains("as its own command"), "{command}: {reason}");
        assert!(!reason.contains("again to proceed"), "{command}: {reason}");
    }
    git(repo, &["add", "-A"]);
    let out = output_of(&gated(cache.path(), "git commit -m vat"), "PreToolUse");
    assert_eq!(out["permissionDecision"], "deny");
    for field in ["additionalContext", "permissionDecisionReason"] {
        assert!(
            out[field]
                .as_str()
                .unwrap()
                .contains("shop/checkout.py::charge"),
            "{field}: {out}"
        );
    }
    let retry = gated(cache.path(), "git commit -m vat");
    assert_eq!(retry.stdout, "", "reviewed once: the retry passes");
    sh(repo, &[], "git commit -m vat");
    let landed = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, "git commit -m vat"),
    );
    assert_reminder(&landed);

    // Nothing to review, nothing to gate.
    let cache2 = TempDir::new().unwrap();
    write(repo, "README.md", "# shop\n\nVAT.\n");
    git(repo, &["add", "README.md"]);
    let docs = gated(cache2.path(), "git commit -m docs");
    assert!(
        !docs.stdout.contains("permissionDecision"),
        "{}",
        docs.stdout
    );
    assert!(docs.stdout.contains("reaches nothing"), "{}", docs.stdout);
}

/// fj#181, a named limit (docs/limits.md): the default `PreToolUse` says nothing
/// before a staged commit runs, so the review arrives only after it.
#[test]
fn without_the_gate_the_commit_is_reviewed_only_after_it_ran() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["add", "-A"]);
    let before = hook(repo, cache.path(), &payload(repo, "git commit -m vat"));
    assert_eq!((before.code, before.stdout.as_str()), (Some(0), ""));
    sh(repo, &[], "git commit -m vat");
    let after = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, "git commit -m vat"),
    );
    assert!(context_of(&after).contains("shop/checkout.py::charge"));
}

#[test]
fn everything_else_is_silence_with_exit_zero() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    for stdin in [
        "",
        "not json",
        "{}",
        &payload(repo, "git status"),
        &payload(repo, "git merge --abort"),
        &payload(repo, "git commit --amend --no-edit"),
        &payload(repo, "cargo test"),
    ] {
        let h = hook(repo, cache.path(), stdin);
        assert_eq!(h.code, Some(0), "{stdin}");
        assert_eq!(h.stdout, "", "{stdin}");
    }
    let outside = TempDir::new().unwrap();
    let h = hook(
        outside.path(),
        cache.path(),
        &payload(outside.path(), "git commit -am x"),
    );
    assert_eq!(h.code, Some(0));
    assert_eq!(h.stdout, "", "not a repository");
}

/// What a call did is git's record of every repository its line names with a
/// recording verb (`cd`, `-C`, a variable set on the line) beside the one it
/// started in (gh#1049). A directory only the shell could name (a loop's
/// variable) says so in one line (fj#127). A git hidden in a quoted script
/// names no place, and stays silent.
#[test]
fn a_repository_the_call_does_not_start_in_is_reviewed_where_it_is_named() {
    for template in [
        "git -C '{dir}' commit -qam vat",
        "L='{dir}'; cd \"$L\" && git commit -qam vat",
        "cd ~/{name} && git commit -qam vat",
        "for d in '{dir}'; do ( cd \"$d\" && git commit -qam vat ); done",
        "sh -c \"cd '{dir}' && git commit -qam vat\"",
    ] {
        let tmp = repo_with_pending_change();
        let repo = tmp.path();
        let name = repo.file_name().unwrap().to_string_lossy();
        let command = template
            .replace("{dir}", &repo.to_string_lossy())
            .replace("{name}", &name);
        let elsewhere = TempDir::new().unwrap();
        let cache = TempDir::new().unwrap();
        let home = repo.parent().unwrap();
        let h = line_in(
            "s1",
            elsewhere.path(),
            cache.path(),
            &[("HOME", home)],
            &command,
        );
        assert_eq!(h.code, Some(0), "{command}");
        if template.starts_with("sh -c") {
            assert_eq!(h.stdout, "", "{command}");
            continue;
        }
        let context = context_of(&h);
        if template.starts_with("for d") {
            assert!(
                context.contains("did not analyse this command"),
                "{command}: {context}"
            );
            assert!(
                !context.contains("diffctx reviewed"),
                "{command}: {context}"
            );
        } else {
            assert!(
                context.contains("shop/checkout.py::charge"),
                "{command}: {context}"
            );
            assert!(!context.contains("did not analyse"), "{command}: {context}");
        }
    }
}

/// The note that a repository only the shell could name was not analysed is
/// for a line that writes history: a loop's `git add` or `git status` leaves
/// nothing there to review, and the note on every such line taught the agent
/// to ignore it. On the base `add`, `restore`, `rm` and `update-index` said
/// it, and a loop's `git reset` did not, though it moves the branch.
#[test]
fn the_unread_repository_note_is_for_history_writing_verbs_only() {
    let elsewhere = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let said = |session: &str, verb: &str| {
        let command = format!("for d in a b; do ( cd \"$d\" && git {verb} ); done");
        let after = in_session(
            session,
            &payload_for("PostToolUse", elsewhere.path(), &command),
        );
        let h = hook_in_env(
            elsewhere.path(),
            cache.path(),
            "posttooluse",
            &[],
            &[],
            &after,
        );
        assert_eq!(h.code, Some(0), "{command}");
        !h.stdout.trim().is_empty() && context_of(&h).contains("did not analyse this command")
    };
    for (n, verb) in ["add -A", "restore .", "rm -q f", "update-index --refresh"]
        .into_iter()
        .enumerate()
    {
        assert!(
            !said(&format!("quiet{n}"), verb),
            "git {verb} writes no history"
        );
    }
    for (n, verb) in [
        "commit -qm x",
        "merge main",
        "rebase main",
        "push",
        "cherry-pick abc",
        "am p.patch",
        "reset --hard",
        "pull",
        "revert HEAD",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(said(&format!("loud{n}"), verb), "git {verb} writes history");
    }
}

fn search_payload(repo: &Path, tool: &str, query: &str) -> String {
    let tool_input = if tool == "Grep" {
        serde_json::json!({"pattern": query})
    } else {
        serde_json::json!({"command": query})
    };
    serde_json::json!({
        "session_id": "s1",
        "hook_event_name": "PostToolUse",
        "tool_name": tool,
        "cwd": repo.to_string_lossy(),
        "tool_input": tool_input
    })
    .to_string()
}

#[test]
fn a_search_for_a_changed_name_is_answered_with_its_callers() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let search = |tool: &str, query: &str| {
        hook_with(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &search_payload(repo, tool, query),
        )
    };
    let h = search("Bash", r"rg -n 'def total\(' shop/");
    assert_eq!(h.code, Some(0));
    let context = output_of(&h, "PostToolUse")["additionalContext"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(context.contains("`total`"), "{context}");
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("Contracts"), "{context}");
    assert_eq!(search("Grep", "total").stdout, "", "once per name");
    // A name the change does not edit is answered as `--symbol` would (#628).
    let unedited = context_of(&search("Bash", "grep -rn restock ."));
    assert!(unedited.contains("shop/shelf.py::refill"), "{unedited}");

    // The search answer does not stand in for the commit's review.
    let commit = run_line(repo, cache.path(), "git commit -am vat");
    assert!(context_of(&commit).contains("shop/checkout.py::charge"));

    let log = hook_log(cache.path());
    let outcomes: Vec<&str> = log.lines().map(outcome_of).collect();
    assert_eq!(
        outcomes,
        ["shown", "seen", "shown", "recorded", "shown"],
        "{log}"
    );
    let last = log.lines().last().unwrap();
    assert!(
        last.contains(" commit ") && last.contains(" shown "),
        "{log}"
    );
    assert!(
        !last.contains(" HEAD "),
        "`-a` is read off what the commit recorded, not the working tree: {log}"
    );
}

/// #628: most lookups come on a clean tree, where the hook said nothing.
/// A search for a defined name gets where it is defined, its callers and
/// their tests, once per name in a session; a name nothing here defines or
/// calls, or a filter over another command's output, gets silence.
#[test]
fn a_search_on_a_clean_tree_is_answered_as_symbol_would() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    commit_all(repo, "vat");
    let search = |query: &str| {
        hook_with(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &search_payload(repo, "Bash", query),
        )
    };
    let context = context_of(&search("grep -rn 'total(' shop/"));
    assert!(context.contains("--symbol total"), "{context}");
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(context.contains("tests/test_checkout.py"), "{context}");
    assert_eq!(search("grep -rn total .").stdout, "", "once per name");
    assert_eq!(search("grep -rn no_such_name_here .").stdout, "");
    // `refill` is defined and nothing here calls it: no zero is asserted,
    // since a caller in a file no model reads would read as none.
    assert_eq!(search("grep -rn refill .").stdout, "");
    assert_eq!(search("git log --oneline | grep restock").stdout, "");
}

/// gh#1250: past two lookups of one user a search ends at once, named in the log, and
/// leaves the name for a later one. A commit's review takes no place and waits for none.
#[cfg(unix)]
#[test]
fn a_search_that_finds_no_place_is_busy_and_answered_later() {
    use std::os::fd::AsRawFd;
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let ask = |event: &str, payload: &str| hook_with(repo, cache.path(), event, &[], payload);
    let edited = search_payload(repo, "Bash", "grep -rn 'total(' shop/");
    let places = cache.path().join("diffctx/lookups");
    std::fs::create_dir_all(&places).unwrap();
    let held: Vec<std::fs::File> = ["0", "1"]
        .iter()
        .map(|place| {
            let file = std::fs::File::create(places.join(place)).unwrap();
            #[expect(unsafe_code)]
            let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            assert_eq!(locked, 0);
            file
        })
        .collect();
    assert_eq!(ask("posttooluse", &edited).stdout, "");
    let log = std::fs::read_to_string(cache.path().join("diffctx/hook-runs.log")).unwrap();
    assert!(log.contains(" busy "), "{log}");
    drop(held);
    assert!(context_of(&ask("posttooluse", &edited)).contains("charge"));
}

/// Forgejo #113: a search whose analysis the hook's ceiling cuts says so, by
/// name, and does not use the name up: silence read as a quiet analysis, and
/// the next search of the name never tried again. The ceiling is spent before
/// the analysis starts, as when an engine does not return in time.
#[test]
fn a_search_the_ceiling_cuts_is_said_by_name_and_tried_again() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let cut = [("DIFFCTX_TEST_HOOK_CEILING_EXPIRED", Path::new("1"))];
    let search = |env: &[(&str, &Path)], query: &str| {
        hook_in_env(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            env,
            &search_payload(repo, "Bash", query),
        )
    };
    // A name the pending change edits.
    let edited = context_of(&search(&cut, r"rg -n 'def total\(' shop/"));
    assert!(
        edited.contains("`total`") && edited.contains("ran past the hook's deadline"),
        "{edited}"
    );
    assert!(edited.contains("--symbol total"), "{edited}");
    let answered = context_of(&search(&[], r"rg -n 'def total\(' shop/"));
    assert!(answered.contains("shop/checkout.py::charge"), "{answered}");
    // A name it does not.
    let other = context_of(&search(&cut, "grep -rn restock ."));
    assert!(
        other.contains("lookup of `restock`") && other.contains("ran past the hook's deadline"),
        "{other}"
    );
    let answered = context_of(&search(&[], "grep -rn restock ."));
    assert!(answered.contains("shop/shelf.py::refill"), "{answered}");
    let log = hook_log(cache.path());
    let outcomes: Vec<&str> = log.lines().map(outcome_of).collect();
    assert_eq!(outcomes, ["timeout", "shown", "timeout", "shown"], "{log}");
    // A commit's review the ceiling cuts names what it changes.
    let commit = context_of(&line_in(
        "s2",
        repo,
        cache.path(),
        &cut,
        "git commit -qam vat",
    ));
    assert!(
        commit.contains("ran past the hook's deadline") && commit.contains("shop/pricing.py"),
        "{commit}"
    );
}

/// A repository git refuses to read is an error the log names, not a path
/// that is no repository: "not-git" would send the reader after the wrong
/// problem, and the hook would stay silent about it.
#[test]
fn a_repository_git_cannot_read_is_an_error_not_a_non_repository() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let config = repo.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[core\n");
    std::fs::write(&config, text).unwrap();
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(repo, "Bash", "grep -rn total ."),
    );
    assert_eq!(h.stdout, "");
    assert!(
        last_log_line(cache.path()).contains(" error:git "),
        "{}",
        last_log_line(cache.path())
    );
}

/// R2, Forgejo #114: a lookup of a name no file defines but a config and a
/// script spell gets one line saying so, once per name; a name nothing spells
/// stays silent (the grep that led here printed the lines already).
#[test]
fn a_search_for_a_name_only_text_spells_gets_one_line() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    write(
        repo,
        "rules/backup.yaml",
        "groups:\n  - expr: time() - restic_last_success_seconds > 86400\n",
    );
    write(
        repo,
        "scripts/backup.sh",
        "#!/bin/sh\necho restic_last_success_seconds\n",
    );
    write(
        repo,
        "docs/notes.md",
        "Watch restic_last_success_seconds.\n",
    );
    commit_all(repo, "backup rules");
    let search = |query: &str| {
        hook_with(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &search_payload(repo, "Bash", query),
        )
    };
    let metric = "restic_last_success_seconds";
    let line = context_of(&search(&format!("grep -rn {metric} .")));
    assert_eq!(
        line,
        format!(
            "`{metric}`: no definition; named textually in 2 file(s), no binding \u{2014} `diffctx . --symbol {metric} -f md` lists them"
        )
    );
    assert_eq!(
        search(&format!("grep -rn {metric} .")).stdout,
        "",
        "once per name"
    );
    assert_eq!(search("grep -rn no_such_name_here .").stdout, "");

    // Only a lookup gets the line: an alternation (`SHA|TODO`) and a bare
    // common word that files spell are searches for text, not for a symbol.
    write(
        repo,
        "rules/prune.yaml",
        "expr: restic_prune_seconds\nsteps: pytest\n",
    );
    write(
        repo,
        "scripts/prune.sh",
        "#!/bin/sh\necho restic_prune_seconds\npytest -q\n",
    );
    commit_all(repo, "prune rules");
    let silent = |query: &str| {
        let out = search(query);
        assert_eq!(out.stdout, "", "{query}: {}", last_log_line(cache.path()));
    };
    silent("grep -rnE 'restic_prune_seconds|TODO' .");
    silent("grep -rn pytest .");
    // A silenced shape does not burn the name: the lookup that follows is
    // answered.
    let line = context_of(&search("grep -rn restic_prune_seconds ."));
    assert!(
        line.starts_with("`restic_prune_seconds`: no definition; named textually in 2 file(s)"),
        "{line}"
    );
}

/// A search the hook cannot place, and a name defined all over, get no
/// answer: a grep of `$OUT/notes.tsv` read as a search of the cwd's
/// repository, and `main` with 44 definitions printed the first two.
#[test]
fn a_search_it_cannot_place_or_an_ambiguous_name_is_silence() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    for n in 0..4 {
        write(
            repo,
            &format!("jobs/job{n}.py"),
            "def handle(event):\n    return event\n",
        );
    }
    write(
        repo,
        "jobs/run.py",
        "from jobs.job0 import handle\n\n\ndef run(e):\n    return handle(e)\n",
    );
    commit_all(repo, "vat");
    let outside = TempDir::new().unwrap();
    let search = |query: &str| {
        hook_with(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &search_payload(repo, "Bash", query),
        )
    };
    let scratch = format!(
        "OUT='{}'; grep -n total $OUT/notes.tsv",
        outside.path().display()
    );
    assert_eq!(
        search(&scratch).stdout,
        "",
        "{}",
        last_log_line(cache.path())
    );
    assert_eq!(search("grep -rn handle jobs/").stdout, "");
    assert!(
        last_log_line(cache.path()).contains(" ambiguous "),
        "{}",
        last_log_line(cache.path())
    );
    // A name defined once is still answered.
    assert!(context_of(&search("grep -rn 'total(' shop/")).contains("shop/checkout.py::charge"));
}

/// A search is answered for what it searches and where it found it: every
/// name it is a search for (#634), never a word inside a line of code or a
/// file name (#643, #646), only the definitions in the files its result
/// names or called from them (fj#95), and never for an inverted search, a
/// search of another revision or one that found nothing. The payload
/// carries the command's real output, as Claude Code sends it.
#[test]
fn a_search_is_answered_for_each_name_it_seeks_where_it_looked() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    write(
        repo,
        "legacy/stock.py",
        "def restock(n):\n    return n\n\n\ndef rerun(n):\n    return restock(n)\n",
    );
    write(repo, "AGENTS.md", "# shop\n");
    write(
        repo,
        "scripts/report.mjs",
        "export function md(s) {\n  return s;\n}\nconsole.log(md(\"x\"));\n",
    );
    write(
        repo,
        "shop/cart.py",
        "def models():\n    return []\n\n\ndef lines():\n    return models()\n",
    );
    write(repo, "docs/stock.md", "Call restock() nightly.\n");
    write(repo, "pyproject.toml", "[restock]\nnightly = true\n");
    commit_all(repo, "vat");
    let mut n = 0;
    let mut search = |query: &str| {
        n += 1;
        let ran = scrubbed_sh(repo, query).output().unwrap();
        let mut payload: serde_json::Value = serde_json::from_str(&in_session(
            &format!("s{n}"),
            &search_payload(repo, "Bash", query),
        ))
        .unwrap();
        payload["tool_response"] =
            serde_json::json!({"stdout": String::from_utf8_lossy(&ran.stdout), "stderr": ""});
        hook_with(repo, cache.path(), "posttooluse", &[], &payload.to_string())
    };
    let both = context_of(&search(r#"grep -rn "def total\|def restock" shop tests"#));
    assert!(
        both.contains("`total`") && both.contains("shop/checkout.py::charge"),
        "{both}"
    );
    assert!(
        both.contains("`restock`") && both.contains("shop/shelf.py::refill"),
        "{both}"
    );
    assert!(!both.contains("legacy/stock.py"), "{both}");
    let flags = context_of(&search("grep -rn -e 'def total' -e 'def restock' shop"));
    assert!(
        flags.contains("`total`") && flags.contains("`restock`"),
        "{flags}"
    );
    let uncalled = context_of(&search(r#"grep -rn "def total\|def refill" shop"#));
    assert!(
        uncalled.contains("diffctx on `refill`: defined, no caller resolved"),
        "{uncalled}"
    );
    assert_eq!(search("grep -rn 'def refill' shop").stdout, "");
    let scoped = context_of(&search("grep -n restock legacy/stock.py"));
    assert!(scoped.contains("legacy/stock.py::rerun"), "{scoped}");
    assert!(!scoped.contains("shop/shelf.py"), "{scoped}");
    // A glob path searches the directory it starts in.
    let globbed = context_of(&search("grep -n 'def restock' shop/*.py"));
    assert!(globbed.contains("shop/shelf.py::refill"), "{globbed}");
    let docs = context_of(&search("grep -rn 'def restock' ."));
    assert!(docs.contains("shop/shelf.py::refill"), "{docs}");
    for query in [
        "git grep -n 'AGENTS.md'",
        "grep -rn '^from models import' shop",
        "grep -rn 'lines.models' shop",
        "grep -rn --include='*.md' restock .",
        "grep -n '^\\[restock' pyproject.toml",
        "grep -rLn restock shop",
        "git grep -n refill HEAD~1",
        "grep -rn no_such_name_here .",
    ] {
        assert_eq!(search(query).stdout, "", "{query}");
    }
}

fn inspect(repo: &Path, cache: &Path, command: &str) -> Hook {
    hook_with(
        repo,
        cache,
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, command),
    )
}

fn answered(h: &Hook) -> bool {
    h.stdout.contains("shop/checkout.py::charge")
}

#[test]
fn an_unchanged_inspection_is_answered_once_and_any_new_byte_answers_again() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    assert!(answered(&inspect(repo, cache.path(), "git diff")));
    assert_eq!(
        inspect(repo, cache.path(), "git diff").stdout,
        "",
        "unchanged identity"
    );
    // Same file, new content, seconds later: a new identity, answered now —
    // no ten-minute window hides it.
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.21, 2)\n",
    );
    assert!(answered(&inspect(repo, cache.path(), "git diff")));
    // A change to a caller's file is a change to the answer's input too.
    write(
        repo,
        "shop/checkout.py",
        "from shop.pricing import total\n\n\ndef charge(cart):\n    return cart.pay(total(cart.items) + 0)\n",
    );
    let h = inspect(repo, cache.path(), "git diff");
    assert!(
        h.stdout.contains("diffctx"),
        "the caller's edit is a new identity: {}",
        h.stdout
    );
}

/// A path `git hash-object` refuses — an untracked nested repository —
/// used to fail the whole identity, logged as "clean", and the hook went
/// quiet on the real change beside it.
#[test]
fn a_nested_repository_in_the_working_tree_does_not_silence_the_answer() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let nested = repo.join("vendor/dep");
    std::fs::create_dir_all(&nested).unwrap();
    git(&nested, &["init", "-q", "."]);
    git(&nested, &["config", "user.email", "test@example.com"]);
    git(&nested, &["config", "user.name", "diffctx tests"]);
    write(&nested, "lib.py", "X = 1\n");
    commit_all(&nested, "dep");
    let h = inspect(repo, cache.path(), "git diff");
    assert!(answered(&h), "{}", h.stdout);
}

#[test]
fn a_view_the_agent_does_not_read_whole_is_no_inspection() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    for (command, expected) in [
        ("git diff | grep total", false),
        ("git diff |& head -5", false),
        ("git status | head", false),
        ("git diff --stat", false),
        ("git diff --name-only", false),
        ("git diff --quiet", false),
        ("git diff --stat --patch", true),
        ("git diff --exit-code", true),
        ("git diff || true", true),
        ("echo start | true && git diff", true),
        ("git diff -- shop 'shop|other'", true),
        // A pathspec that shows no change shows nothing to review (gh#508).
        ("git diff -- 'shop|other'", false),
        ("git diff 2>&1", true),
    ] {
        let cache = TempDir::new().unwrap();
        let h = inspect(repo, cache.path(), command);
        assert_eq!(answered(&h), expected, "{command}: {}", h.stdout);
        assert_eq!(h.code, Some(0), "{command}");
    }
}

#[test]
fn a_reminder_needs_the_same_snapshot_and_a_different_one_is_answered() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    // Inspected: the working tree, with an unstaged edit to a second file.
    write(
        repo,
        "shop/inventory.py",
        "def restock(item):\n    return item.count + 2\n",
    );
    assert!(answered(&inspect(repo, cache.path(), "git diff")));
    // Committed: the index, which holds only pricing.py — not what was shown.
    git(repo, &["add", "shop/pricing.py"]);
    let commit = run_line(repo, cache.path(), "git commit -m vat");
    let context = context_of(&commit);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("shown earlier"), "{context}");
}

#[test]
fn another_session_or_worktree_gets_its_own_answer() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    assert!(answered(&inspect(repo, cache.path(), "git diff")));
    let mut other: serde_json::Value =
        serde_json::from_str(&payload_for("PostToolUse", repo, "git diff")).unwrap();
    other["session_id"] = serde_json::Value::String("s2".to_string());
    let h = hook_with(repo, cache.path(), "posttooluse", &[], &other.to_string());
    assert!(answered(&h), "{}", h.stdout);
    let wt_parent = TempDir::new().unwrap();
    let wt = wt_parent.path().join("wt");
    git(repo, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    write(
        &wt,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.19, 2)\n",
    );
    let h = inspect(&wt, cache.path(), "git diff");
    assert!(answered(&h), "a worktree is another checkout: {}", h.stdout);
}

#[test]
fn concurrent_hooks_leave_one_answer_and_whole_markers() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let (repo, cache) = (repo.clone(), cache.path().to_path_buf());
            std::thread::spawn(move || inspect(&repo, &cache, "git diff"))
        })
        .collect();
    let results: Vec<Hook> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert!(results.iter().all(|h| h.code == Some(0)));
    assert!(results.iter().any(answered));
    assert_eq!(
        inspect(&repo, cache.path(), "git diff").stdout,
        "",
        "delivered once"
    );
    for entry in std::fs::read_dir(cache.path().join("diffctx").join("seen")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().to_string();
        assert!(
            !name.contains(".tmp"),
            "a half-written marker survived: {name}"
        );
    }
}

#[test]
fn a_partial_answer_is_retried_a_bounded_number_of_times() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let run = || {
        let mut child = diffctx()
            .current_dir(repo)
            .env("DIFFCTX_CACHE_DIR", cache.path())
            .env("DIFFCTX_TEST_DEADLINE_EXPIRED", "1")
            .args(["hook", "posttooluse"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload_for("PostToolUse", repo, "git diff").as_bytes())
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    let printed: Vec<String> = (0..4).map(|_| run()).collect();
    let partial: Vec<bool> = printed.iter().map(|p| p.contains("partial")).collect();
    assert_eq!(
        partial,
        vec![true, true, true, false],
        "partial, retried once, then said once and left alone"
    );
    assert!(
        printed[2].contains("not retried") && printed[2].contains("The last answer, partial:"),
        "{}",
        printed[2]
    );
    assert_eq!(printed[3], "");
    // The log says which answers were partial and why they stopped.
    let log = hook_log(cache.path());
    let lines: Vec<Vec<&str>> = log.lines().map(|l| l.split(' ').collect()).collect();
    let outcomes: Vec<&str> = log.lines().map(outcome_of).collect();
    assert_eq!(
        &outcomes[..3],
        ["partial", "partial", "retry-exhausted"],
        "{log}"
    );
    for line in &lines[..3] {
        assert!(line.contains(&"review=1"), "{log}");
    }
    assert!(lines[0].contains(&"stop=deadline"), "{log}");
    assert!(lines[2].contains(&"stop=limit"), "{log}");
}

/// A change whose inspections each delivered a partial answer has been
/// reviewed: its commit points at that answer, never "did not review"
/// (gh#1039).
#[test]
fn a_commit_after_partial_reviews_points_at_them() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let deadline: [(&str, &std::path::Path); 1] =
        [("DIFFCTX_TEST_DEADLINE_EXPIRED", std::path::Path::new("1"))];
    let event = |kind: &str, command: &str| {
        let payload = payload_for(kind, repo, command);
        hook_in_env(
            repo,
            cache.path(),
            &kind.to_lowercase(),
            &[],
            &deadline,
            &payload,
        )
    };
    for _ in 0..2 {
        assert!(event("PostToolUse", "git diff").stdout.contains("partial"));
    }
    event("PreToolUse", "git commit -am vat");
    sh(repo, &[], "git commit -qam vat");
    let landed = context_of(&event("PostToolUse", "git commit -am vat"));
    assert!(!landed.contains("did not review"), "{landed}");
    assert!(landed.contains("shown earlier in this session"), "{landed}");
}

/// A wide change in one commit, the shape of Forgejo #113: `n` modules each
/// edited, each called from a module of its own.
fn repo_with_wide_change(n: usize) -> TempDir {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "."]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
    for i in 0..n {
        write(
            repo,
            &format!("pkg/m{i:02}.py"),
            &format!("def f{i:02}(x):\n    return x + 1\n"),
        );
        write(
            repo,
            &format!("app/use{i:02}.py"),
            &format!(
                "from pkg.m{i:02} import f{i:02}\n\n\ndef run{i:02}(x):\n    return f{i:02}(x)\n"
            ),
        );
    }
    commit_all(repo, "initial");
    for i in 0..n {
        write(
            repo,
            &format!("pkg/m{i:02}.py"),
            &format!("def f{i:02}(x):\n    return x + 2\n"),
        );
    }
    tmp
}

/// Forgejo #113: a review of a wide change that the deadline cuts is a
/// partial answer that says how many of the range's files list no caller and
/// which, and the command that finishes it. The run's deadline fires at its
/// 20th poll, whatever the clock says; 50 changed definitions poll far more
/// often than that, so the cut always falls inside the run. Before, the
/// partial note named only the reason.
#[test]
fn a_commit_review_the_deadline_cut_names_the_files_it_did_not_reach() {
    let tmp = repo_with_wide_change(50);
    let cache = TempDir::new().unwrap();
    let env = [("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", Path::new("20"))];
    let h = line_in("s1", tmp.path(), cache.path(), &env, "git commit -qam wide");
    let context = context_of(&h);
    assert!(context.contains("partial"), "{context}");
    assert!(
        context.contains("diffctx stopped at the hook's budget before it finished"),
        "{context}"
    );
    assert!(
        context.contains(" of the 50 changed file(s) list no caller above"),
        "{context}"
    );
    assert!(context.contains("pkg/m"), "{context}");
    assert!(
        context.contains("--mode impact` runs the review to the end"),
        "{context}"
    );
}

/// gh#1264: the strict gate reviews a commit wherever the line puts it, and says
/// so when only the shell could name the place.
#[test]
fn the_strict_gate_follows_a_commit_to_the_directory_it_names() {
    let elsewhere = TempDir::new().unwrap();
    let ask = |cache: &TempDir, command: &str| {
        let here = elsewhere.path();
        let line = payload(here, command);
        hook_with(here, cache.path(), "pretooluse", &["--gate"], &line)
    };
    let spelled = |repo: &Path| repo.to_string_lossy().replace('\\', "/");
    for shape in [
        "cd REPO && git commit -m vat",
        "git -C REPO commit -m vat",
        "cd REPO/shop && git commit -m vat -- pricing.py",
        "cd REPO && git mux commit -m vat -- shop/pricing.py",
        "git -C REPO mux commit -m vat -- shop/pricing.py",
        "R=REPO; git -C $R commit -m vat",
    ] {
        let tmp = repo_with_pending_change();
        git(tmp.path(), &["add", "-A"]);
        let cache = TempDir::new().unwrap();
        let command = shape.replace("REPO", &spelled(tmp.path()));
        let out = output_of(&ask(&cache, &command), "PreToolUse");
        assert_eq!(out["permissionDecision"], "deny", "{command}");
        let reason = out["permissionDecisionReason"].as_str().unwrap();
        assert!(
            reason.contains("shop/checkout.py::charge"),
            "{command}: {reason}"
        );
        assert_eq!(ask(&cache, &command).stdout, "", "{command}: the retry");
    }
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let staging = format!("cd {} && git commit -am vat", spelled(tmp.path()));
    let out = output_of(&ask(&cache, &staging), "PreToolUse");
    assert_eq!(out["permissionDecision"], "deny", "{staging}");
    let lost = ask(&cache, "cd \"$(cat where)\" && git commit -m vat").stdout;
    assert!(
        lost.contains("only the shell could name") && !lost.contains("permissionDecision"),
        "{lost}"
    );
}

/// gh#1249: a commit that names its paths takes them from the working tree over
/// `HEAD`. The gate reviews that content, unstaged and without the rest of the
/// checkout, and lets the same line pass once it did.
#[test]
fn the_strict_gate_reviews_the_paths_a_commit_names() {
    for command in [
        "git mux commit -m vat -- shop/pricing.py",
        "git-mux commit -m vat -- shop/pricing.py",
        "git commit -m vat -- shop/pricing.py",
    ] {
        let tmp = repo_with_pending_change();
        let cache = TempDir::new().unwrap();
        let repo = tmp.path();
        std::fs::write(repo.join("shop/stray.py"), "def stray():\n    return 1\n").unwrap();
        let ask = || {
            let line = payload(repo, command);
            hook_with(repo, cache.path(), "pretooluse", &["--gate"], &line)
        };
        let out = output_of(&ask(), "PreToolUse");
        assert_eq!(out["permissionDecision"], "deny", "{command}");
        let reason = out["permissionDecisionReason"].as_str().unwrap();
        assert!(
            reason.contains("shop/checkout.py::charge"),
            "{command}: {reason}"
        );
        assert!(!reason.contains("stray"), "{command}: {reason}");
        assert_eq!(ask().stdout, "", "{command}: the retry passes");
    }
}

/// The strict gate's commit gets the same partial answer, before it runs: it
/// never denies on a partial review, and says what it did not reach.
#[test]
fn the_strict_gate_gets_a_partial_answer_naming_what_it_did_not_reach() {
    let tmp = repo_with_wide_change(50);
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["add", "-A"]);
    let env = [("DIFFCTX_TEST_DEADLINE_EXPIRED", Path::new("1"))];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &env,
        &payload(repo, "git commit -m wide"),
    );
    let out = output_of(&h, "PreToolUse");
    assert!(out.get("permissionDecision").is_none(), "{out}");
    let context = out["additionalContext"].as_str().unwrap();
    assert!(context.contains("partial"), "{context}");
    assert!(
        context.contains(" of the 50 changed file(s) list no caller above"),
        "{context}"
    );
}

/// A commit or pull request the hook was asked to review before it ran, and
/// could not, says so and names what it changes: silence there read as a
/// clean review. The strict run refuses the undeclared setting, so the
/// pipeline fails.
#[test]
fn a_gated_commit_whose_review_failed_names_the_files_it_did_not_review() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["add", "-A"]);
    let env = [
        ("DIFFCTX_EVAL_STRICT", Path::new("1")),
        ("DIFFCTX_NOT_A_SETTING", Path::new("1")),
    ];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &env,
        &payload(repo, "git commit -m vat"),
    );
    let context = context_of(&h);
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(
        context.contains("It changes 1 file(s), none of them reviewed: shop/pricing.py"),
        "{context}"
    );
    assert!(context.contains("--mode impact"), "{context}");
}

/// The pending edit of `repo_with_pending_change` plus two files the engine
/// withholds, both committed before and both changed now: a private key by its
/// name, and a note a `.diffctx/ignore` declares private. `git add -A` stages
/// all three.
fn staged_change_with_withheld_files() -> TempDir {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    write(repo, "deploy/server.key", "key v1\n");
    write(repo, "private/notes.md", "# notes v1\n");
    write(repo, ".diffctx/ignore", "private/\n");
    git(repo, &["add", "deploy", "private", ".diffctx"]);
    git(repo, &["commit", "-q", "-m", "seed"]);
    write(repo, "deploy/server.key", "key v2\n");
    write(repo, "private/notes.md", "# notes v2\n");
    git(repo, &["add", "-A"]);
    tmp
}

fn assert_withheld_counted_never_named(context: &str) {
    assert!(!context.contains("server.key"), "{context}");
    assert!(!context.contains("notes.md"), "{context}");
    assert!(!context.contains("private/"), "{context}");
    assert!(
        context.contains("2 more changed file(s) are withheld by the ignore rules and not named."),
        "{context}"
    );
}

/// #188, fj#194: the note a cut-short review adds lists the range's changed
/// files, and a file admission withholds is counted there, never named.
#[test]
fn a_review_the_deadline_cut_counts_a_withheld_file_and_never_names_it() {
    let tmp = staged_change_with_withheld_files();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let env = [("DIFFCTX_TEST_DEADLINE_EXPIRED", Path::new("1"))];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &env,
        &payload(repo, "git commit -m vat"),
    );
    let out = output_of(&h, "PreToolUse");
    let context = out["additionalContext"].as_str().unwrap();
    assert!(context.contains("partial"), "{context}");
    assert!(
        context.contains(" of the 1 changed file(s) list no caller above"),
        "{context}"
    );
    assert!(context.contains("shop/pricing.py"), "{context}");
    assert_withheld_counted_never_named(context);
}

/// The same for a review that failed outright: "It changes N file(s), none of
/// them reviewed" names the files a reader may name.
#[test]
fn a_review_that_failed_counts_a_withheld_file_and_never_names_it() {
    let tmp = staged_change_with_withheld_files();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let env = [
        ("DIFFCTX_EVAL_STRICT", Path::new("1")),
        ("DIFFCTX_NOT_A_SETTING", Path::new("1")),
    ];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &env,
        &payload(repo, "git commit -m vat"),
    );
    let context = context_of(&h);
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(
        context.contains("It changes 1 file(s), none of them reviewed: shop/pricing.py."),
        "{context}"
    );
    assert_withheld_counted_never_named(&context);
}

/// An inspection names the changed files no write of the session explains;
/// a withheld one (an untracked private key) is neither named in the lead nor
/// counted among them.
#[test]
fn an_inspection_names_no_withheld_file_among_the_other_changed_files() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    write(repo, "deploy/server.key", "key v1\n");
    add_unrelated_edit(repo);
    let inventory = repo.join("shop/inventory.py");
    let dir = TempDir::new().unwrap();
    let own = transcript(dir.path(), &[inventory], &[]);
    let h = inspect_with_transcript(repo, "git diff", Some(&own));
    assert!(
        h.stdout.contains(
            "1 other changed file(s) show no write by this session or its subagents and are read as committed: shop/pricing.py."
        ),
        "{}",
        h.stdout
    );
    assert!(!h.stdout.contains("server.key"), "{}", h.stdout);
}

/// The same where a `.diffctx/ignore` declares the file private: the working
/// tree is judged by the rules in it, which need the reader.
#[test]
fn an_inspection_names_no_file_a_declared_policy_withholds() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    write(repo, "private/notes.md", "# notes v1\n");
    write(repo, ".diffctx/ignore", "private/\n");
    git(repo, &["add", "private", ".diffctx"]);
    git(repo, &["commit", "-q", "-m", "seed"]);
    write(repo, "private/notes.md", "# notes v2\n");
    add_unrelated_edit(repo);
    let inventory = repo.join("shop/inventory.py");
    let dir = TempDir::new().unwrap();
    let own = transcript(dir.path(), &[inventory], &[]);
    let h = inspect_with_transcript(repo, "git diff", Some(&own));
    assert!(
        h.stdout.contains(
            "1 other changed file(s) show no write by this session or its subagents and are read as committed: shop/pricing.py."
        ),
        "{}",
        h.stdout
    );
    assert!(!h.stdout.contains("notes.md"), "{}", h.stdout);
}

/// fj#170, fj#194: a commit's review reads a committed range, which has no
/// untracked files in its diff, so it never lists the checkout's untracked
/// files, however many there are.
#[test]
fn a_commit_review_lists_no_untracked_file_of_a_large_checkout() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let bulk = repo.join("bulk");
    std::fs::create_dir(&bulk).unwrap();
    for n in 0..20_000 {
        std::fs::write(bulk.join(format!("f{n}.txt")), "x\n").unwrap();
    }
    git(repo, &["add", "shop/pricing.py"]);
    let trace = repo.join(".git").join("trace.log");
    let env = [("GIT_TRACE", trace.as_path())];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &env,
        &payload(repo, "git commit -m vat"),
    );
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("bulk/"), "{context}");
    let calls = std::fs::read_to_string(&trace).expect("git wrote its trace");
    assert!(
        calls.contains("ls-tree"),
        "the trace sees git calls: {calls}"
    );
    let listings: Vec<&str> = calls.lines().filter(|l| l.contains("--others")).collect();
    assert!(listings.is_empty(), "{listings:#?}");
}

/// #612, #613: a commit whose review failed is said to be unreviewed, with
/// the range to run by hand; silence there read as a clean review.
#[test]
fn a_landed_commit_whose_review_failed_says_it_was_not_reviewed() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    // A strict run refuses an undeclared override: the pipeline fails.
    let env = [
        ("DIFFCTX_EVAL_STRICT", Path::new("1")),
        ("DIFFCTX_NOT_A_SETTING", Path::new("1")),
    ];
    let h = line_in("s1", repo, cache.path(), &env, "git commit -qam vat");
    let context = context_of(&h);
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(context.contains("--mode impact"), "{context}");
    let line = last_log_line(cache.path());
    assert!(line.contains(" error:pipeline "), "{line}");
}

/// #508: what a line recorded is read off git's reflog, whatever spelled
/// it: `git am` (#607), an alias, a git only the shell runs (#407).
#[test]
fn a_commit_is_reviewed_whatever_verb_or_shell_records_it() {
    for command in [
        "git am",
        "git ci -qam vat",
        "sh -c 'git commit -qam vat'",
        "bash -c \"git commit -qam vat\"",
        "echo $(git -C . commit -qam vat)",
    ] {
        let tmp = repo_with_pending_change();
        let repo = tmp.path();
        git(repo, &["config", "alias.ci", "commit"]);
        let patches = TempDir::new().unwrap();
        let command = if command == "git am" {
            commit_all(repo, "vat");
            let out = patches.path().to_string_lossy();
            git(repo, &["format-patch", "-q", "-1", "-o", &out, "HEAD"]);
            git(repo, &["reset", "-q", "--hard", "HEAD~1"]);
            format!("git am -q '{out}/0001-vat.patch'")
        } else {
            command.to_string()
        };
        let cache = TempDir::new().unwrap();
        let context = context_of(&run_line(repo, cache.path(), &command));
        assert!(
            context.contains("shop/checkout.py::charge"),
            "{command}: {context}"
        );
    }
}

/// What landed is every entry git wrote while the line ran, not its last
/// one: a reset, switch, stash or rebase after the commit on the same line
/// hid it (#508, a commit then `fetch && rebase` in the field).
#[test]
fn a_commit_a_later_move_on_the_line_hides_is_still_reviewed() {
    for then in [
        "git reset -q --hard HEAD~1",
        "git switch -q -c side",
        "echo x >> README.md && git stash -q",
        "git rebase -q --force-rebase HEAD~1",
    ] {
        let tmp = repo_with_pending_change();
        let cache = TempDir::new().unwrap();
        let command = format!("git commit -qam vat && {then}");
        let context = context_of(&run_line(tmp.path(), cache.path(), &command));
        assert!(
            context.contains("shop/checkout.py::charge"),
            "{command}: {context}"
        );
    }
}

/// #642: a push from a work tree the same line then removes is reviewed:
/// the repository's git directory still holds the refs the push moved.
#[test]
fn a_push_from_a_work_tree_the_line_removes_is_reviewed() {
    let (tmp, _remote) = repo_with_branches_beside_origin();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    let parent = TempDir::new().unwrap();
    let wt = parent.path().join("wt");
    let wt_arg = wt.to_string_lossy().to_string();
    git(
        repo,
        &["worktree", "add", "-q", "--detach", &wt_arg, "origin/main"],
    );
    write(&wt, "shop/tax.py", "def rate(country):\n    return 0.2\n");
    commit_all(&wt, "rate");
    let command =
        format!("git -C '{wt_arg}' push -q origin HEAD:main && git worktree remove '{wt_arg}'");
    let context = context_of(&run_line(repo, cache.path(), &command));
    assert!(context.contains("shop/invoice.py::bill"), "{context}");
}

/// A line that commits in two repositories is reviewed in both, under one
/// budget: the first in full, the other as the line naming it (#741, gh#1049).
#[test]
fn a_line_in_two_repositories_is_reviewed_in_both_under_one_budget() {
    let a = repo_with_pending_change();
    let b = repo_with_pending_change();
    git(b.path(), &["checkout", "-q", "--", "shop/pricing.py"]);
    add_unrelated_edit(b.path());
    let cache = TempDir::new().unwrap();
    let command = format!(
        "git commit -qam vat; cd '{}' && git commit -qam restock",
        b.path().display()
    );
    let context = context_of(&run_line(a.path(), cache.path(), &command));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("shop/shelf.py::refill"), "{context}");
    assert!(
        context.contains("also reviewed 1 other range(s)"),
        "{context}"
    );
    assert!(!context.contains("did not analyse"), "{context}");
}

/// fj#605: a run that showed one repository's review is logged as shown,
/// whichever repository the line committed in first, and not by the word of
/// the one whose change reaches nothing.
#[test]
fn a_line_that_showed_one_of_two_repositories_is_logged_as_shown() {
    for shown_first in [true, false] {
        let a = repo_with_pending_change();
        let b = repo_with_pending_change();
        git(b.path(), &["checkout", "-q", "--", "shop/pricing.py"]);
        write(b.path(), "README.md", "# shop\n\nnotes\n");
        let (first, second) = if shown_first { (&a, &b) } else { (&b, &a) };
        let cache = TempDir::new().unwrap();
        let command = format!(
            "git commit -qam one; cd '{}' && git commit -qam two",
            second.path().display()
        );
        let context = context_of(&run_line(first.path(), cache.path(), &command));
        assert!(context.contains("shop/checkout.py::charge"), "{context}");
        let quiet = context.lines().find(|l| l.contains("reaches nothing"));
        assert!(
            quiet.is_some_and(|l| l.matches("..").count() == 1),
            "only the range that reaches nothing is said to: {context}"
        );
        let row = last_log_line(cache.path());
        assert_eq!(outcome_of(&row), "shown", "{row}");
    }
}

/// #608: one commit pushed to two remotes moved one range: one review, and
/// no "other pushed ref(s)" left unanalysed.
#[test]
fn a_push_of_one_range_to_two_remotes_is_one_review() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let remotes = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    for (name, remote) in ["origin", "mirror"].iter().zip(&remotes) {
        git(remote.path(), &["init", "-q", "--bare", "."]);
        git(
            repo,
            &["remote", "add", name, &remote.path().to_string_lossy()],
        );
        git(repo, &["push", "-q", name, "HEAD:refs/heads/main"]);
    }
    commit_all(repo, "vat");
    let cache = TempDir::new().unwrap();
    let command = "for r in origin mirror; do git push -q \"$r\" HEAD:refs/heads/main; done";
    let context = context_of(&run_line(repo, cache.path(), command));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("not analysed"), "{context}");
    assert_eq!(
        context.matches("diffctx impact for").count(),
        1,
        "{context}"
    );
}

/// #617: a line run in the background has its `PostToolUse` at launch,
/// before git records anything. What it records is reviewed at the
/// session's next hook event, once.
#[test]
fn a_background_commit_is_reviewed_at_the_next_event() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let command = "git commit -qam vat > commit.log 2>&1";
    let pre = hook(repo, cache.path(), &payload_in_session("s1", repo, command));
    assert_eq!(pre.stdout, "");
    let mut launched: serde_json::Value =
        serde_json::from_str(&payload_in_session("s1", repo, command)).unwrap();
    launched["hook_event_name"] = "PostToolUse".into();
    launched["tool_response"] = serde_json::json!({"backgroundTaskId": "b1", "stdout": ""});
    let at_launch = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &launched.to_string(),
    );
    assert_eq!(at_launch.stdout, "", "{}", last_log_line(cache.path()));
    assert!(
        last_log_line(cache.path()).contains(" pending "),
        "{}",
        last_log_line(cache.path())
    );
    sh(repo, &[], command);
    let next = payload_in_session("s1", repo, "git log --oneline -1");
    let context = context_of(&hook(repo, cache.path(), &next));
    assert!(context.contains("background"), "{context}");
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert_eq!(hook(repo, cache.path(), &next).stdout, "");
}

/// #618: a push another checkout made while this line committed is not
/// this line's push; the line's own commit is what gets reviewed.
#[test]
fn another_checkouts_push_during_a_commit_is_not_this_lines() {
    let (tmp, _remote) = repo_with_branches_beside_origin();
    let repo = tmp.path();
    let other = TempDir::new().unwrap();
    let other_wt = other.path().join("wt");
    git(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            &other_wt.to_string_lossy(),
            "feature",
        ],
    );
    write(
        repo,
        "shop/tax.py",
        "def rate(country):\n    return 0.0 if country == 'exempt' else 0.19\n",
    );
    let cache = TempDir::new().unwrap();
    let command = "git commit -qam exempt";
    let h = hook_pair("s1", repo, cache.path(), command, || {
        sh(repo, &[], command);
        git(&other_wt, &["push", "-q", "origin", "feature"]);
    });
    let context = context_of(&h);
    assert!(context.contains("what this commit recorded"), "{context}");
    assert!(context.contains("shop/invoice.py::bill"), "{context}");
    assert!(!context.contains("shop/checkout.py::charge"), "{context}");
}

/// #556: what moved in the cwd's repository during the call is reviewed and
/// says it covers the call, not the line's own commit; the commit the line
/// made in the repository it names is reviewed beside it (gh#1049).
#[test]
fn a_commit_in_another_repository_is_reviewed_beside_the_cwds_changes() {
    let cwd = repo_with_pending_change();
    let there = repo_with_pending_change();
    git(there.path(), &["checkout", "-q", "--", "shop/pricing.py"]);
    add_unrelated_edit(there.path());
    let cache = TempDir::new().unwrap();
    let command = format!("cd '{}' && git commit -qam restock", there.path().display());
    let h = hook_pair("s1", cwd.path(), cache.path(), &command, || {
        sh(cwd.path(), &[], &command);
        commit_all(cwd.path(), "another session's vat");
    });
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(context.contains("during this call"), "{context}");
    assert!(!context.contains("shop/shelf.py::refill"), "{context}");
    assert!(
        context.contains("also reviewed 1 other range(s)"),
        "{context}"
    );
    assert!(!context.contains("did not analyse"), "{context}");
}

/// R1: a word match is listed as text and never asks for a check; a resolved
/// caller no test reaches still does.
#[test]
fn a_word_match_asks_for_no_check_a_resolved_caller_does() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    commit_all(repo, "vat");
    let rates = |n: u32| {
        format!(
            "class Rates {{\n    public static int Rate() {{\n        return {n};\n    }}\n}}\n"
        )
    };
    write(repo, "src/Rates.cs", &rates(1));
    write(
        repo,
        "src/Invoice.cs",
        "class Invoice {\n    int Total() {\n        return Rates.Rate() * 3;\n    }\n}\n",
    );
    commit_all(repo, "rates");
    write(repo, "src/Rates.cs", &rates(2));
    let text = run_line(repo, cache.path(), "git commit -am 'rate'");
    let context = context_of(&text);
    assert!(
        context
            .contains("Named in code outside the diff (a textual match, not a resolved binding):"),
        "{context}"
    );
    assert!(context.contains("src/Invoice.cs:"), "{context}");
    assert!(!context.contains("called from src/Invoice.cs"), "{context}");
    assert!(!context.contains("before going on"), "{context}");

    write(
        repo,
        "shop/inventory.py",
        "def restock(item):\n    return item.count + 2\n",
    );
    let resolved = run_line(repo, cache.path(), "git commit -am 'restock'");
    let context = context_of(&resolved);
    assert!(
        context.contains("called from shop/shelf.py::refill"),
        "{context}"
    );
    assert!(
        context.contains("Check the 1 caller(s) no static test link reaches before going on"),
        "{context}"
    );
}

#[test]
fn the_automatic_answer_fits_its_token_cap() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    for i in 0..40 {
        write(
            repo,
            &format!("shop/user_{i}.py"),
            &format!(
                "from shop.pricing import total\n\n\ndef use_{i}(cart):\n    return total(cart.items) + {i}\n"
            ),
        );
    }
    commit_all(repo, "users");
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.3, 2)\n",
    );
    let h = inspect(repo, cache.path(), "git diff");
    let out = output_of(&h, "PostToolUse");
    let context = out["additionalContext"].as_str().unwrap();
    let body = context
        .split_once("What it reaches outside the diff:\n")
        .map(|(_, b)| b)
        .unwrap()
        .rsplit_once("\nCheck the ")
        .map(|(b, _)| b)
        .unwrap();
    let words = body.split_whitespace().count();
    assert!(words < 600, "the automatic answer is {words} words: {body}");
    assert!(body.contains("omitted to stay under 600 tokens"), "{body}");
}

fn hook_log(cache: &Path) -> String {
    std::fs::read_to_string(cache.join("diffctx").join("hook-runs.log")).unwrap()
}

/// What a row of the hook's log says came of the event.
fn outcome_of(row: &str) -> &str {
    row.split(' ').nth(5).unwrap()
}

fn last_log_line(cache: &Path) -> String {
    hook_log(cache).lines().last().unwrap().to_string()
}

/// An unrelated edit beside the pending one, the shape of a worktree another
/// session shares: `inventory.restock` changes, `shelf.refill` calls it.
fn add_unrelated_edit(repo: &Path) {
    write(
        repo,
        "shop/inventory.py",
        "def restock(item):\n    return item.count + 10\n",
    );
}

#[test]
fn an_add_and_commit_on_one_line_reviews_only_what_the_add_stages() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    add_unrelated_edit(repo);
    let command = "git add shop/pricing.py && git commit -q -F - <<'EOF'\nvat: don't round twice; keep cents | all of them\n\nbody `x` & more\nEOF";
    let h = run_line(repo, cache.path(), command);
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(
        !context.contains("shop/shelf.py"),
        "the unstaged inventory edit is not in this commit: {context}"
    );
    assert!(!context.contains("uncommitted changes"), "{context}");
    let line = last_log_line(cache.path());
    assert!(!line.contains(" HEAD "), "{line}");
}

#[test]
fn a_pathspec_commit_reviews_only_its_paths() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    add_unrelated_edit(repo);
    let context = context_of(&run_line(
        repo,
        cache.path(),
        "git commit -m vat -- shop/pricing.py",
    ));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("shop/shelf.py"), "{context}");
    assert!(!context.contains("uncommitted changes"), "{context}");

    // `-i` adds the paths to what is already staged.
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    add_unrelated_edit(repo);
    git(repo, &["add", "shop/inventory.py"]);
    write(repo, "README.md", "# shop, again\n");
    let cache = TempDir::new().unwrap();
    let context = context_of(&run_line(
        repo,
        cache.path(),
        "git commit -m vat -i shop/pricing.py",
    ));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
}

/// #508: paths read from a file the line never shows: the planner reviewed
/// another session's staged file with them; the commit's record holds only
/// what it took.
#[test]
fn a_commit_of_paths_from_a_file_reviews_only_those_paths() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    add_unrelated_edit(repo);
    git(repo, &["add", "shop/inventory.py"]);
    write(repo, "paths.txt", "shop/pricing.py\n");
    let context = context_of(&run_line(
        repo,
        cache.path(),
        "git commit -q --pathspec-from-file=paths.txt -m vat",
    ));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("shop/shelf.py"), "{context}");
}

#[test]
fn a_commit_in_a_linked_worktree_is_read_on_its_own_branch() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["stash", "-q"]);
    let wt_parent = TempDir::new().unwrap();
    let wt = wt_parent.path().join("wt");
    git(
        repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "side"],
    );
    write(
        &wt,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.19, 2)\n",
    );
    add_unrelated_edit(&wt);
    let h = run_line(
        &wt,
        cache.path(),
        "git add shop/pricing.py && git commit -m vat",
    );
    let context = context_of(&h);
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("shop/shelf.py"), "{context}");
}

#[test]
fn the_first_commit_of_a_repository_is_read_from_the_empty_tree() {
    let tmp = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "."]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
    write(repo, "a.py", "def f():\n    return 1\n");
    let h = run_line(repo, cache.path(), "git add -A && git commit -qm init");
    assert_eq!(h.code, Some(0));
    let line = last_log_line(cache.path());
    assert!(
        line.contains(" commit ") && line.contains(" empty "),
        "{line}"
    );
    assert!(
        h.stdout.contains("reaches nothing outside the diff"),
        "{}",
        h.stdout
    );
}

/// Whatever stages the change — a patch, a loop, `xargs`, an option git
/// takes before its verb, a message with escaped quotes (#436) — the commit's
/// record is what is reviewed, and only what it took (#508).
#[test]
fn staging_by_any_means_is_read_off_the_commit() {
    for command in [
        "git apply --cached vat.patch && git commit -m vat",
        "for f in shop/pricing.py; do git add \"$f\"; done && git commit -m vat",
        "echo shop/pricing.py | xargs git add && git commit -m vat",
        "git --git-dir .git --work-tree . add shop/pricing.py && git --git-dir .git commit -m vat",
        "git add shop/pricing.py && git commit -m \"vat \\\"incl\\\" tax\"",
    ] {
        let tmp = repo_with_pending_change();
        let repo = tmp.path();
        let diff = git_command(repo).args(["diff"]).output().unwrap();
        std::fs::write(repo.join("vat.patch"), diff.stdout).unwrap();
        add_unrelated_edit(repo);
        let cache = TempDir::new().unwrap();
        let h = run_line(repo, cache.path(), command);
        assert!(
            h.stdout.contains("shop/checkout.py::charge"),
            "{command}: {}",
            last_log_line(cache.path())
        );
        assert!(
            !h.stdout.contains("shop/shelf.py"),
            "{command}: {}",
            h.stdout
        );
    }
}

#[test]
fn a_step_in_another_repository_stages_nothing_here() {
    let tmp = repo_with_pending_change();
    let other = TempDir::new().unwrap();
    git(other.path(), &["init", "-q", "."]);
    write(other.path(), "lib.py", "def helper():\n    return 1\n");
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["add", "shop/pricing.py"]);
    // Quoted as a shell carries it: a Windows path's backslashes are not escapes.
    let command = format!(
        "git -C '{}' add -A && git commit -m vat",
        other.path().display()
    );
    let h = run_line(repo, cache.path(), &command);
    assert!(
        h.stdout.contains("shop/checkout.py::charge"),
        "{}",
        last_log_line(cache.path())
    );
}

/// The gate reads a copy of the index: another process holding the index
/// lock neither blocks it nor is disturbed by it, and it leaves nothing
/// behind.
#[test]
fn the_gate_never_touches_the_index_it_reads() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    git(repo, &["add", "shop/pricing.py"]);
    let git_dir = repo.join(".git");
    let listing = || {
        let mut names: Vec<String> = std::fs::read_dir(&git_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    };
    let index = std::fs::read(git_dir.join("index")).unwrap();
    std::fs::write(git_dir.join("index.lock"), b"").unwrap();
    let before = listing();
    let cache = TempDir::new().unwrap();
    let h = hook_with(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &payload(repo, "git commit -m vat"),
    );
    assert!(
        h.stdout.contains("shop/checkout.py::charge"),
        "{}",
        last_log_line(cache.path())
    );
    assert_eq!(listing(), before);
    assert_eq!(std::fs::read(git_dir.join("index")).unwrap(), index);
}

#[test]
fn a_manual_run_that_found_nothing_leaves_no_reminder() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "shop/pricing.py"]);
    write(repo, "README.md", "# shop\n\nVAT included.\n");
    let status = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache.path())
        .args(["--mode", "impact", "-q"])
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let h = run_line(repo, cache.path(), "git commit -am docs");
    assert!(
        h.stdout.contains("reaches nothing outside the diff"),
        "{}",
        h.stdout
    );
    assert!(!h.stdout.contains("earlier"), "{}", h.stdout);
}

/// Catching up with the branch's own upstream brings in commits that
/// already landed there; merging another branch is still reviewed.
#[test]
fn a_fast_forward_to_the_upstream_is_silence() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let remote = TempDir::new().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "."]);
    git(
        repo,
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    git(repo, &["push", "-q", "-u", "origin", "HEAD"]);
    let branch = String::from_utf8(
        git_command(repo)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    git(repo, &["checkout", "-q", "-b", "topic"]);
    commit_all(repo, "vat");
    git(repo, &["push", "-q", "origin", &format!("topic:{branch}")]);
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.2, 2)\n",
    );
    commit_all(repo, "more vat");
    git(repo, &["checkout", "-q", &branch]);
    git(repo, &["fetch", "-q", "origin"]);
    let cache = TempDir::new().unwrap();
    let h = run_line(
        repo,
        cache.path(),
        &format!("git merge --ff-only origin/{branch}"),
    );
    assert_eq!(h.stdout, "", "{}", last_log_line(cache.path()));
    let cache = TempDir::new().unwrap();
    let h = run_line(repo, cache.path(), "git merge topic");
    assert!(
        h.stdout.contains("shop/checkout.py::charge"),
        "{}",
        last_log_line(cache.path())
    );
}

/// #407: a cache the hook cannot write used to disable the dedupe without a
/// word, so every commit reran the pipeline; the temporary directory stands
/// in, for the dedupe and for the record a commit leaves its own answer.
#[cfg(unix)]
#[test]
fn an_unwritable_cache_still_reviews_a_change_once() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let scratch = TempDir::new().unwrap();
    // A file where the directory would be: no permission lets even root write under it.
    let locked = scratch.path().join("cache");
    std::fs::write(&locked, "").unwrap();
    let env = [("TMPDIR", scratch.path())];
    let diff = || {
        hook_in_env(
            repo,
            &locked,
            "posttooluse",
            &[],
            &env,
            &payload_for("PostToolUse", repo, "git diff"),
        )
    };
    let first = diff();
    assert!(
        first.stdout.contains("shop/checkout.py::charge"),
        "{}",
        first.stdout
    );
    assert_eq!(diff().stdout, "", "reviewed once");
    let landed = line_in("s1", repo, &locked, &env, "git commit -am vat");
    assert_reminder(&landed);
}

/// #462: `git pull --rebase && git push` on one line. The pull moves the
/// remote-tracking ref first; what the push sent is measured from where the
/// push found it, not from where the line did, or another session's pushed
/// commit reads as this one's.
#[test]
fn a_push_after_a_pull_on_the_same_line_reviews_only_what_it_sent() {
    // The reopened shape lists the fetched commits first, then rebases.
    for line in [
        "git pull -q --rebase origin main && git push -q origin HEAD:main",
        "git fetch -q origin && git log --oneline HEAD..origin/main && git rebase -q origin/main && git push -q origin HEAD:main",
    ] {
        let tmp = repo_with_pending_change();
        let repo = tmp.path();
        let remote = TempDir::new().unwrap();
        git(remote.path(), &["init", "-q", "--bare", "."]);
        git(
            repo,
            &["remote", "add", "origin", &remote.path().to_string_lossy()],
        );
        git(repo, &["stash", "-q"]);
        git(repo, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
        git(repo, &["fetch", "-q", "origin"]);
        // Another session pushes a restock change.
        let other = TempDir::new().unwrap();
        git(
            other.path(),
            &[
                "clone",
                "-q",
                "-b",
                "main",
                &remote.path().to_string_lossy(),
                ".",
            ],
        );
        git(other.path(), &["config", "user.email", "test@example.com"]);
        git(other.path(), &["config", "user.name", "diffctx tests"]);
        add_unrelated_edit(other.path());
        commit_all(other.path(), "restock elsewhere");
        git(other.path(), &["push", "-q", "origin", "HEAD:main"]);
        // This session commits its own change, then lands it.
        git(repo, &["stash", "pop", "-q"]);
        commit_all(repo, "vat");
        let cache = TempDir::new().unwrap();
        let context = context_of(&run_line(repo, cache.path(), line));
        assert!(
            context.contains("shop/checkout.py::charge"),
            "{line}: {context}"
        );
        assert!(
            !context.contains("shop/shelf.py"),
            "{line}: the other session's restock was fetched, not pushed: {context}"
        );
    }
}

/// `command` run through `sh` in `cwd`, and what it printed: git's own report
/// of a push, which the hook's payload carries as `tool_response`. A push
/// that fails still reports.
fn sh_printed(cwd: &Path, command: &str) -> String {
    let out = scrubbed_sh(cwd, command).output().expect("run sh");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A repository whose `main` is on `origin` (a bare remote) with the pending
/// change stashed: `commit_vat` commits it as this session's own change.
fn repo_beside_a_bare_remote() -> (TempDir, TempDir) {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let remote = TempDir::new().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "-b", "main", "."]);
    git(
        repo,
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    git(repo, &["stash", "-q"]);
    git(repo, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
    git(repo, &["fetch", "-q", "origin"]);
    git(repo, &["stash", "pop", "-q"]);
    (tmp, remote)
}

fn after_with_output(session: &str, repo: &Path, command: &str, printed: &str) -> String {
    let mut doc: serde_json::Value =
        serde_json::from_str(&payload_in_session(session, repo, command)).unwrap();
    doc["hook_event_name"] = "PostToolUse".into();
    doc["tool_response"] = serde_json::json!({"stdout": "", "stderr": printed});
    doc.to_string()
}

/// Forgejo #121, the #618 shape: a peer sharing the repository pushes while
/// this line's `PostToolUse` has not run yet, and the remote-tracking ref
/// they moved is the one this push moved. The review covers the `old..new`
/// git printed for this push, whatever the ref reads by then.
#[test]
fn a_push_reviews_the_range_git_printed_not_a_peers_that_landed_meanwhile() {
    for printed in [true, false] {
        let (tmp, _remote) = repo_beside_a_bare_remote();
        let repo = tmp.path();
        commit_all(repo, "vat");
        let cache = TempDir::new().unwrap();
        let command = "git push origin HEAD:main";
        let pre = hook(repo, cache.path(), &payload_in_session("s1", repo, command));
        assert_eq!(pre.stdout, "");
        let output = sh_printed(repo, command);
        // A peer's worktree of the same repository pushes on top.
        let peer = TempDir::new().unwrap();
        let wt = peer.path().join("wt");
        git(
            repo,
            &["worktree", "add", "-q", "--detach", &wt.to_string_lossy()],
        );
        add_unrelated_edit(&wt);
        commit_all(&wt, "restock elsewhere");
        git(&wt, &["push", "-q", "origin", "HEAD:main"]);
        let after = if printed {
            after_with_output("s1", repo, command, &output)
        } else {
            in_session("s1", &payload_for("PostToolUse", repo, command))
        };
        let context = context_of(&hook_with(repo, cache.path(), "posttooluse", &[], &after));
        assert!(
            context.contains("shop/checkout.py::charge"),
            "printed={printed}: {context}"
        );
        assert!(
            !context.contains("shop/shelf.py"),
            "printed={printed}: the peer's push is not this line's: {context}"
        );
    }
}

/// Forgejo #121: a branch the push created prints no range, and a push git
/// rejected prints none either; the first is reviewed from where it left the
/// remote's default, the second reviews nothing, whatever a peer pushed.
#[test]
fn a_new_branch_is_reviewed_and_a_rejected_push_is_not() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "-b", "topic"]);
    commit_all(repo, "vat");
    let cache = TempDir::new().unwrap();
    let command = "git push origin HEAD";
    let pre = hook(repo, cache.path(), &payload_in_session("s1", repo, command));
    assert_eq!(pre.stdout, "");
    let output = sh_printed(repo, command);
    assert!(output.contains("[new branch]"), "{output}");
    let after = after_with_output("s1", repo, command, &output);
    let context = context_of(&hook_with(repo, cache.path(), "posttooluse", &[], &after));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");

    // A peer's worktree pushes `main` first, so this line's push is rejected.
    git(repo, &["checkout", "-q", "main"]);
    git(repo, &["reset", "-q", "--hard", "origin/main"]);
    add_unrelated_edit(repo);
    commit_all(repo, "restock");
    let peer = TempDir::new().unwrap();
    let wt = peer.path().join("wt");
    git(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &wt.to_string_lossy(),
            "origin/main",
        ],
    );
    write(&wt, "shop/tax.py", "def rate(country):\n    return 0.19\n");
    commit_all(&wt, "tax");
    let command = "git push origin HEAD:main";
    let pre = hook(repo, cache.path(), &payload_in_session("s2", repo, command));
    assert_eq!(pre.stdout, "");
    git(&wt, &["push", "-q", "origin", "HEAD:main"]);
    let output = sh_printed(repo, command);
    assert!(output.contains("[rejected]"), "{output}");
    let after = after_with_output("s2", repo, command, &output);
    let h = hook_with(repo, cache.path(), "posttooluse", &[], &after);
    assert_eq!(h.stdout, "", "{}", last_log_line(cache.path()));
}

/// `commit_all` with the dates named, so the order git lists commits in does
/// not depend on how fast the test ran.
fn commit_all_on(repo: &Path, message: &str, date: &str) {
    git(repo, &["add", "-A"]);
    let out = git_command(repo)
        .args(["commit", "-q", "-m", message])
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .expect("run git commit");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A new branch is reviewed from the remote's commit nearest its tip, however
/// old the oldest commit the push sends: `topic` grows from the remote's `stage`
/// and merges the local `main`, whose commit is older than `topic`'s own. The
/// remote holds `stage`'s restock already, so the push did not send it.
#[test]
fn a_new_branch_is_reviewed_from_the_remote_commit_nearest_it() {
    let (_seed, remote) = repo_beside_a_bare_remote();
    let work = TempDir::new().unwrap();
    let repo = work.path();
    git(
        repo,
        &[
            "clone",
            "-q",
            "-b",
            "main",
            &remote.path().to_string_lossy(),
            ".",
        ],
    );
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
    git(repo, &["checkout", "-q", "-b", "stage"]);
    add_unrelated_edit(repo);
    commit_all_on(repo, "restock", "2020-01-01T00:00:00Z");
    git(repo, &["push", "-q", "origin", "stage"]);
    git(repo, &["checkout", "-q", "main"]);
    write(
        repo,
        "shop/labels.py",
        "def label(item):\n    return item.name\n",
    );
    commit_all_on(repo, "label", "2020-01-02T00:00:00Z");
    git(repo, &["checkout", "-q", "-b", "topic", "stage"]);
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.19, 2)\n",
    );
    commit_all_on(repo, "vat", "2020-01-03T00:00:00Z");
    git(repo, &["merge", "-q", "--no-edit", "main"]);
    git(repo, &["checkout", "-q", "main"]);
    let tip = |rev: &str| {
        let out = git_command(repo).args(["rev-parse", rev]).output().unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let (stage, topic) = (tip("stage"), tip("topic"));
    let cache = TempDir::new().unwrap();
    let command = "git push origin topic";
    let pre = hook(repo, cache.path(), &payload_in_session("s1", repo, command));
    assert_eq!(pre.stdout, "");
    let output = sh_printed(repo, command);
    assert!(output.contains("[new branch]"), "{output}");
    let after = after_with_output("s1", repo, command, &output);
    let context = context_of(&hook_with(repo, cache.path(), "posttooluse", &[], &after));
    assert!(
        context.contains(&format!("{stage}..{topic}")),
        "the remote held everything up to {stage}: {context}"
    );
}

/// Forgejo #121, the #462 shape: a push through a second remote alias, whose
/// tracking ref was left behind, is the range git printed, not everything
/// since the stale ref.
#[test]
fn a_push_through_a_stale_alias_reviews_what_git_printed() {
    let (tmp, remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    git(
        repo,
        &["remote", "add", "forgejo", &remote.path().to_string_lossy()],
    );
    git(repo, &["fetch", "-q", "forgejo"]);
    // Pushed through `origin` since: `forgejo/main` is behind.
    git(repo, &["stash", "-q"]);
    add_unrelated_edit(repo);
    commit_all(repo, "restock");
    git(repo, &["push", "-q", "origin", "HEAD:main"]);
    git(repo, &["stash", "pop", "-q"]);
    commit_all(repo, "vat");
    let cache = TempDir::new().unwrap();
    let command = "git push forgejo HEAD:main";
    let pre = hook(repo, cache.path(), &payload_in_session("s1", repo, command));
    assert_eq!(pre.stdout, "");
    let output = sh_printed(repo, command);
    let after = after_with_output("s1", repo, command, &output);
    let context = context_of(&hook_with(repo, cache.path(), "posttooluse", &[], &after));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    assert!(
        !context.contains("shop/shelf.py"),
        "the restock was on the remote already: {context}"
    );
}

/// Forgejo #97: a commit another session's hook has already taken is not a
/// background line's; one no hook saw is read as changed since the call
/// began, because git cannot say whose it was. A line whose text records
/// nothing says first that it may be another session's (gh#1266).
#[test]
fn a_commit_a_peer_lands_is_not_a_background_lines() {
    for (background, peer_has_hook, records) in [
        (
            "git fetch -q origin && git merge -q --ff-only origin/main",
            false,
            true,
        ),
        (
            "sh -c 'git fetch -q origin; git merge -q --ff-only origin/main'",
            true,
            true,
        ),
        ("./watch-ci.sh", false, false),
    ] {
        let (tmp, _remote) = repo_beside_a_bare_remote();
        let repo = tmp.path();
        git(repo, &["stash", "-q"]);
        let cache = TempDir::new().unwrap();
        let mut launched: serde_json::Value =
            serde_json::from_str(&payload_in_session("a", repo, background)).unwrap();
        launched["tool_input"]["run_in_background"] = true.into();
        let pre = hook(repo, cache.path(), &launched.to_string());
        assert_eq!(pre.stdout, "");
        launched["hook_event_name"] = "PostToolUse".into();
        launched["tool_response"] = serde_json::json!({"backgroundTaskId": "b1", "stdout": ""});
        hook_with(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &launched.to_string(),
        );
        // Another session commits in the same checkout.
        add_unrelated_edit(repo);
        let command = "git commit -qam restock";
        if peer_has_hook {
            let h = line_in("b", repo, cache.path(), &[], command);
            assert!(h.stdout.contains("shop/shelf.py::refill"), "{}", h.stdout);
        } else {
            sh(repo, &[], command);
        }
        let next = payload_in_session("a", repo, "git log --oneline -1");
        let h = hook(repo, cache.path(), &next);
        if peer_has_hook {
            assert_eq!(
                h.stdout,
                "",
                "{background}: {}",
                last_log_line(cache.path())
            );
        } else {
            // No hook saw the commit made: git cannot say whose it was, and
            // the review says it covers what changed since the call began.
            let context = context_of(&h);
            assert!(context.contains("since that call began"), "{context}");
            assert_eq!(
                context.contains("may be another session's"),
                !records,
                "{background}: {context}"
            );
        }
    }
}

/// #448: a name defined only in an untracked file is the pending change's
/// as much as an edited one: a search for it is answered with its callers.
#[test]
fn a_search_for_a_name_defined_in_an_untracked_file_is_answered() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "."]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
    write(
        repo,
        "main.py",
        "from tools import convert\n\n\ndef run(x):\n    return convert(x)\n",
    );
    commit_all(repo, "main");
    write(repo, "tools.py", "def convert(x):\n    return int(x)\n");
    let cache = TempDir::new().unwrap();
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(repo, "Grep", "def convert"),
    );
    let context = context_of(&h);
    assert!(context.contains("`convert`"), "{context}");
    assert!(context.contains("main.py::run"), "{context}");
}

/// #486: `git grep PATTERN REV -- PATH` names a revision before `--`; it is
/// no directory, and the search is answered like any other.
#[test]
fn a_git_grep_over_a_revision_is_answered() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(repo, "Bash", r"git grep -n 'def total(' HEAD -- shop/"),
    );
    assert_eq!(h.code, Some(0));
    let context = output_of(&h, "PostToolUse")["additionalContext"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    let log = hook_log(cache.path());
    assert!(!log.contains("not-git"), "{log}");
}

/// A path a search names that is not there (a misspelled file) or that git
/// leaves out (`:!dir`) is no directory to ask git about: read as one, the
/// lookup went unanswered as `error:git`.
#[test]
fn a_search_naming_a_missing_or_excluded_path_is_answered() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    commit_all(repo, "vat");
    for query in [
        "grep -rn 'total(' shop/no_such.py shop/",
        "git grep -n 'total(' -- ':!tests'",
    ] {
        let cache = TempDir::new().unwrap();
        let h = hook_with(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &search_payload(repo, "Bash", query),
        );
        let log = hook_log(cache.path());
        assert!(!log.contains("error:git"), "{query}: {log}");
        assert!(
            context_of(&h).contains("shop/checkout.py::charge"),
            "{query}: {log}"
        );
    }
}

/// #402: a qualified chain in a search pattern searches for its last name;
/// `total.rate` is no search for the edited `total`, while an alternation
/// branch that names it still is.
#[test]
fn a_qualified_search_word_is_not_the_name_it_qualifies() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let answer = |query: &str| {
        let cache = TempDir::new().unwrap();
        let h = hook_with(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &search_payload(repo, "Bash", query),
        );
        assert_eq!(h.code, Some(0));
        h.stdout
    };
    assert_eq!(answer(r"grep -rn 'total\.rate' shop/"), "");
    assert_eq!(answer("grep -rn 'total.rate' shop/"), "");
    assert_eq!(
        answer("grep -rn 'for (cart, total) in rows' shop/"),
        "",
        "a line of code names several identifiers, not one"
    );
    assert!(
        answer(r"grep -rn 'cart.rate\|def total' shop/").contains("shop/checkout.py::charge"),
        "an alternation branch naming `total` is a search for it"
    );
}

/// The sweep does not wait for the log to rotate, which takes tens of
/// thousands of runs. It runs once a day on its own stamp, not on every hook
/// run, and honours the 30-day retention of `upgrade-*` notices alongside the
/// daily TTL of review markers.
#[test]
fn the_marker_sweep_runs_daily_without_a_rotation() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let seen = cache.path().join("diffctx").join("seen");
    std::fs::create_dir_all(&seen).unwrap();
    let backdate = |name: &str, secs: u64| {
        let path = seen.join(name);
        std::fs::write(&path, "").unwrap();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(then)
            .unwrap();
        path
    };
    let stale = backdate("id-0123.s1", 2 * 86_400);
    let fresh = backdate("id-live.s1", 120);
    let old_notice = backdate("upgrade-1.0.0.s1", 45 * 86_400);
    let recent_notice = backdate("upgrade-1.1.0.s1", 5 * 86_400);
    run_line(tmp.path(), cache.path(), "git status");
    assert!(
        !cache.path().join("diffctx/hook-runs.log.1").exists(),
        "no rotation"
    );
    assert!(!stale.exists(), "swept without a rotation");
    assert!(!old_notice.exists(), "expired upgrade notice pruned");
    assert!(recent_notice.is_file(), "active upgrade notice retained");
    assert!(fresh.is_file(), "recent review marker retained");

    let later = backdate("id-89ab.s1", 2 * 86_400);
    run_line(tmp.path(), cache.path(), "git status");
    assert!(later.exists(), "one sweep a day, not one per run");
}

/// #534: every line is recorded before it runs, whatever its text says —
/// Markdown code spans in a here-document, a `$(…)` quoted in an issue body,
/// a `-c` script — and git's record answers once it ran.
#[test]
fn quoted_text_naming_git_hides_no_git() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    for command in [
        "cat > notes.md <<'X'\nRun `git commit -qam change` then `git push`, or $(git push origin main).\nX",
        "cat > notes.md <<\"X\"\nRun `git commit -qam change`.\nX",
        "cat > notes.md <<\\X\nRun `git commit -qam change`.\nX",
        "cat > notes.md <<-'X'\n\tRun `git push`.\n\tX",
        "gh issue create --title t --body \"$(cat <<'EOF'\nrepro: `git commit -qam change` (then push)\nEOF\n)\"",
        "gh issue create --title t --body 'Run `git commit -am x` first'",
        "git status # never `git push` from here",
        "for f in a b; do\n  n=$(jq -r .x \"$f\" | grep -c \"git commit\")\n  echo \"$f $n\"\ndone",
    ] {
        let cache = TempDir::new().unwrap();
        let h = hook(repo, cache.path(), &payload(repo, command));
        assert_eq!((h.code, h.stdout.as_str()), (Some(0), ""), "{command}");
    }
    // The same for what the shell does run: an unquoted here-document
    // expands its body, and a `-c` or `eval` script is code.
    for command in [
        "cat > notes.md <<X\n$(git commit -qam change)\nX",
        "cat <<X\n`git push`\nX",
        "sh -c 'git commit -am x'",
        "eval 'git push'",
    ] {
        let cache = TempDir::new().unwrap();
        let h = hook(repo, cache.path(), &payload(repo, command));
        assert_eq!(h.stdout, "", "{command}");
        let line = last_log_line(cache.path());
        assert!(line.contains(" recorded "), "{command}: {line}");
    }
    // A commit after the here-document's opening line is still reviewed.
    let cache = TempDir::new().unwrap();
    let h = run_line(
        repo,
        cache.path(),
        "cat > msg.txt <<'EOF' && git commit -qam vat\nbody `git push` $(git push)\nEOF",
    );
    let context = context_of(&h);
    assert!(
        context.starts_with("diffctx reviewed what this commit recorded."),
        "{context}"
    );
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    // So is the usual message form, whose text names a push.
    write(repo, "shop/pricing.py", "def total(items):\n    return 0\n");
    let h = run_line(
        repo,
        cache.path(),
        "git commit -qam \"$(cat <<'EOF'\nvat: `git push` follows\nEOF\n)\"",
    );
    assert!(
        context_of(&h).starts_with("diffctx reviewed what this commit recorded."),
        "{}",
        h.stdout
    );
}

/// #556: from a session whose cwd is the main checkout, a commit made with
/// `cd <linked worktree> && git commit` is the worktree's, and a change
/// whose only reach is a config naming it by path says so, never that it
/// reaches nothing.
#[test]
fn a_commit_in_a_linked_worktree_entered_with_cd_names_what_names_it() {
    let tmp = TempDir::new().unwrap();
    let main = tmp.path().join("main");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q", "."]);
    git(&main, &["config", "user.email", "test@example.com"]);
    git(&main, &["config", "user.name", "diffctx tests"]);
    write(&main, "deploy/values.yaml", "a: 1\n");
    write(&main, "refs.yaml", "values: deploy/values.yaml\n");
    commit_all(&main, "initial");
    let wt = tmp.path().join("wt");
    git(
        &main,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "side"],
    );
    write(&wt, "deploy/values.yaml", "a: 2\n");
    git(&wt, &["add", "deploy/values.yaml"]);
    let cache = TempDir::new().unwrap();
    let command = format!(
        "cd '{}' && git commit -q -F - <<'EOF' > '{}' 2>&1\nvalues: a 2\nEOF\ngit log --oneline -1",
        wt.display(),
        cache.path().join("commit.log").display()
    );
    let h = run_line(&main, cache.path(), &command);
    let context = context_of(&h);
    assert!(
        context.starts_with("diffctx reviewed what this commit recorded."),
        "{context}"
    );
    assert!(
        context.contains("refs.yaml:1 names deploy/values.yaml"),
        "{context}"
    );
}

/// A transcript timestamp as Claude Code writes it: UTC, milliseconds.
fn iso(t: std::time::SystemTime) -> String {
    let ms = i64::try_from(t.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis()).unwrap();
    let (days, of_day) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // H. Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1000 % 60,
        of_day % 1000
    )
}

/// The transcript lines of one Bash call: its `tool_use` at `from` and,
/// once it returned, its `tool_result` at `to`.
fn bash_call(id: &str, from: std::time::SystemTime, to: Option<std::time::SystemTime>) -> String {
    let mut lines = vec![serde_json::json!({"type": "assistant", "timestamp": iso(from), "message": {"role": "assistant", "content": [
        {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": "python3 - <<'EOF'\n...\nEOF"}}
    ]}})
    .to_string()];
    if let Some(to) = to {
        lines.push(
            serde_json::json!({"type": "user", "timestamp": iso(to), "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": id, "content": "ok"}
            ]}})
            .to_string(),
        );
    }
    lines.join("\n") + "\n"
}

/// #453, #404: what a Bash call the hook never bracketed may have written is
/// not guessed from a transcript's times. With no edit tool's write to tell
/// the session's files from a peer's, an inspection says it did not review
/// them; with one, the other changed files are read as committed and the
/// answer counts the calls it could not bracket.
#[test]
fn a_file_only_an_unbracketed_call_could_have_written_is_named_not_reviewed() {
    use std::time::{Duration, SystemTime};
    // `pricing.total` is another session's edit; `inventory.restock` and the
    // deleted README are changes of the session's shell, which nothing
    // bracketed.
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    add_unrelated_edit(repo);
    std::fs::remove_file(repo.join("README.md")).unwrap();
    let now = SystemTime::now();
    let dir = TempDir::new().unwrap();
    let main = dir.path().join("b.jsonl");
    let shell = [
        bash_call(
            "t1",
            now - Duration::from_secs(20),
            Some(now - Duration::from_secs(10)),
        ),
        bash_call("t2", now - Duration::from_secs(5), None),
    ]
    .concat();
    std::fs::write(&main, &shell).unwrap();
    let h = inspect_with_transcript(repo, "git diff", Some(&main));
    assert!(
        h.stdout
            .contains("did not review the pending change you just inspected"),
        "{}",
        h.stdout
    );
    assert!(h.stdout.contains("could not be bracketed"), "{}", h.stdout);
    // The same look at the same files is answered once, and again once one of them moved (fj#577).
    let cache = TempDir::new().unwrap();
    let mut doc: serde_json::Value =
        serde_json::from_str(&payload_for("PostToolUse", repo, "git diff")).unwrap();
    doc["transcript_path"] = main.to_string_lossy().into();
    let look = || hook_with(repo, cache.path(), "posttooluse", &[], &doc.to_string()).stdout;
    assert!(look().contains("did not review the pending change"));
    assert_eq!((look(), look()), (String::new(), String::new()));
    let pricing = std::fs::read(repo.join("shop/pricing.py")).unwrap();
    std::fs::write(repo.join("shop/pricing.py"), "RATE = 7\n").unwrap();
    assert!(look().contains("did not review the pending change"));
    std::fs::write(repo.join("shop/pricing.py"), pricing).unwrap();
    assert!(
        !h.stdout.contains("shop/shelf.py::refill") && !h.stdout.contains("shop/checkout.py"),
        "{}",
        h.stdout
    );

    // An edit tool wrote the README's neighbour; the shell's files are read as
    // committed, and two calls are named as unbracketed.
    let edited = transcript(dir.path(), &[repo.join("shop/inventory.py")], &[]);
    let mut text = std::fs::read_to_string(&edited).unwrap();
    text.push_str(&shell);
    std::fs::write(&edited, text).unwrap();
    let h = inspect_with_transcript(repo, "git diff", Some(&edited));
    assert!(h.stdout.contains("shop/shelf.py::refill"), "{}", h.stdout);
    assert!(
        h.stdout.contains(
            "2 other changed file(s) show no write by this session or its subagents and are read as committed: README.md, shop/pricing.py."
        ),
        "{}",
        h.stdout
    );
    assert!(
        h.stdout
            .contains("2 Bash call(s) of this session could not be bracketed"),
        "{}",
        h.stdout
    );
}

/// One Bash call as the plugin sees it: the `PreToolUse` that brackets it,
/// what it does to the checkout, and the `PostToolUse` whose answer is
/// returned. The payloads carry the call's id and the session's transcript.
fn bracketed_call(
    session: &str,
    id: &str,
    repo: &Path,
    cache: &Path,
    transcript: &Path,
    command: &str,
    effect: impl FnOnce(),
) -> Hook {
    let payload = |event: &str| {
        let mut doc: serde_json::Value =
            serde_json::from_str(&payload_for(event, repo, command)).unwrap();
        doc["session_id"] = session.into();
        doc["tool_use_id"] = id.into();
        doc["transcript_path"] = transcript.to_string_lossy().to_string().into();
        doc.to_string()
    };
    let pre = hook_with(repo, cache, "pretooluse", &[], &payload("PreToolUse"));
    assert_eq!(pre.stdout, "", "{command}: nothing to say before it runs");
    effect();
    hook_with(repo, cache, "posttooluse", &[], &payload("PostToolUse"))
}

/// What a session's own files are named in an answer: `inventory.restock`
/// (its edit) is reviewed, `pricing.total` (another session's) is counted.
fn assert_inventory_only(h: &Hook) {
    assert!(h.stdout.contains("shop/shelf.py::refill"), "{}", h.stdout);
    assert!(
        !h.stdout.contains("shop/checkout.py::charge"),
        "{}",
        h.stdout
    );
    assert!(
        h.stdout.contains(
            "1 other changed file(s) show no write by this session or its subagents and are read as committed: shop/pricing.py."
        ),
        "{}",
        h.stdout
    );
}

/// #662, Forgejo #93: a command that rewrites a file and inspects it in one
/// line has no result in the transcript when its own `PostToolUse` runs; what
/// it wrote is still the session's.
#[test]
fn a_file_the_inspecting_call_itself_rewrote_is_its_own() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let dir = TempDir::new().unwrap();
    let main = dir.path().join("b.jsonl");
    std::fs::write(&main, bash_call("c1", std::time::SystemTime::now(), None)).unwrap();
    let cache = TempDir::new().unwrap();
    let h = bracketed_call(
        "b",
        "c1",
        repo,
        cache.path(),
        &main,
        "sed -i s/1/10/ shop/inventory.py && git diff",
        || add_unrelated_edit(repo),
    );
    assert_inventory_only(&h);
}

/// #674: another process rewriting a file the session wrote (a stash and
/// restore by a peer's pre-commit, a formatter) moves its time out of the
/// call's span; the write stays the session's.
#[test]
fn a_file_another_process_rewrites_later_is_still_its_own() {
    use std::time::{Duration, SystemTime};
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let dir = TempDir::new().unwrap();
    let main = dir.path().join("b.jsonl");
    let cache = TempDir::new().unwrap();
    let from = SystemTime::now();
    std::fs::write(&main, bash_call("c1", from, None)).unwrap();
    let appended = bracketed_call(
        "b",
        "c1",
        repo,
        cache.path(),
        &main,
        "printf '    # more\\n' >> shop/inventory.py",
        || add_unrelated_edit(repo),
    );
    assert_eq!(appended.stdout, "", "no inspection yet");
    let to = SystemTime::now();
    // The same bytes again, an hour on.
    let inventory = std::fs::OpenOptions::new()
        .write(true)
        .open(repo.join("shop/inventory.py"))
        .unwrap();
    inventory
        .set_modified(to + Duration::from_secs(3600))
        .unwrap();
    drop(inventory);
    std::fs::write(
        &main,
        [bash_call("c1", from, Some(to)), bash_call("c2", to, None)].concat(),
    )
    .unwrap();
    let h = bracketed_call("b", "c2", repo, cache.path(), &main, "git diff", || {});
    assert_inventory_only(&h);
}

/// Forgejo #117: a peer's file written while this session's call was still
/// waiting to run (approval, the hooks before it) falls inside the call's
/// transcript span, but not inside the call.
#[test]
fn a_file_written_before_the_call_ran_is_not_its_own() {
    use std::time::{Duration, SystemTime};
    // `pricing.total` is a peer's edit, just made.
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let dir = TempDir::new().unwrap();
    let main = dir.path().join("b.jsonl");
    let now = SystemTime::now();
    std::fs::write(
        &main,
        bash_call(
            "c1",
            now - Duration::from_secs(30),
            Some(now + Duration::from_secs(30)),
        ),
    )
    .unwrap();
    let cache = TempDir::new().unwrap();
    let h = bracketed_call(
        "b",
        "c1",
        repo,
        cache.path(),
        &main,
        "sed -i s/1/10/ shop/inventory.py && git diff",
        || add_unrelated_edit(repo),
    );
    assert_inventory_only(&h);
}

/// A call that rewrites a file somebody already modified is told apart from
/// one that creates the change: git's record holds no earlier copy, so the
/// review covers the file's whole difference from `HEAD` and says that the
/// file was already modified before the call changed it. The rewrite has
/// another size, so no clock decides it.
#[test]
fn a_file_already_modified_before_the_call_is_named_so() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let dir = TempDir::new().unwrap();
    let main = dir.path().join("b.jsonl");
    std::fs::write(&main, bash_call("c1", std::time::SystemTime::now(), None)).unwrap();
    let cache = TempDir::new().unwrap();
    let h = bracketed_call(
        "b",
        "c1",
        repo,
        cache.path(),
        &main,
        "sed -i s/1.19/1.2/ shop/pricing.py && git diff",
        || {
            write(
                repo,
                "shop/pricing.py",
                "def total(items):\n    return round(sum(i.price for i in items) * 1.2, 2)\n",
            );
        },
    );
    assert!(
        h.stdout.contains("shop/checkout.py::charge"),
        "{}",
        h.stdout
    );
    assert!(
        h.stdout
            .contains("already modified before this call changed them: shop/pricing.py"),
        "{}",
        h.stdout
    );
}

/// A file a call adds to a directory git lists whole (nothing of it is
/// tracked) is the call's, whichever file of the directory the inspection
/// names.
#[test]
fn a_file_the_call_adds_to_an_untracked_directory_is_its_own() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let dir = TempDir::new().unwrap();
    let main = dir.path().join("b.jsonl");
    std::fs::write(&main, bash_call("c1", std::time::SystemTime::now(), None)).unwrap();
    let cache = TempDir::new().unwrap();
    let h = bracketed_call(
        "b",
        "c1",
        repo,
        cache.path(),
        &main,
        "sed -i s/1/10/ shop/inventory.py && echo notes > shop/extra/notes.txt && git diff",
        || {
            add_unrelated_edit(repo);
            write(repo, "shop/extra/notes.txt", "notes\n");
        },
    );
    assert_inventory_only(&h);
}

/// #668: the old paths of a renamed directory are as much the session's
/// write as the new ones. A byte-for-byte rename changes no contract
/// (gh#593), so what the inspection says is the reader still naming an old
/// path.
#[test]
fn the_old_paths_of_a_renamed_directory_are_its_own() {
    use std::time::{Duration, SystemTime};
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    support::init_repo(repo);
    write(repo, "a/t/x.yaml", "k: 1\n");
    write(repo, "a/y.yaml", "k: 2\n");
    write(repo, "deploy.sh", "kubectl apply -f a/t/x.yaml\n");
    commit_all(repo, "init");
    let dir = TempDir::new().unwrap();
    let main = dir.path().join("b.jsonl");
    let from = SystemTime::now();
    std::fs::write(&main, bash_call("c1", from, None)).unwrap();
    let cache = TempDir::new().unwrap();
    let moved = bracketed_call(
        "b",
        "c1",
        repo,
        cache.path(),
        &main,
        "git mv a/y.yaml a/z.yaml && git mv a/t b",
        || {
            git(repo, &["mv", "a/y.yaml", "a/z.yaml"]);
            git(repo, &["mv", "a/t", "b"]);
        },
    );
    assert_eq!(moved.stdout, "", "no inspection yet");
    let to = SystemTime::now() + Duration::from_millis(1);
    std::fs::write(
        &main,
        [bash_call("c1", from, Some(to)), bash_call("c2", to, None)].concat(),
    )
    .unwrap();
    let h = bracketed_call(
        "b",
        "c2",
        repo,
        cache.path(),
        &main,
        "git diff --cached",
        || {},
    );
    assert!(
        !h.stdout.contains("show no write by this session"),
        "{}",
        h.stdout
    );
    assert!(h.stdout.contains("2 changed file(s)"), "{}", h.stdout);
    assert!(
        h.stdout.contains("deploy.sh:1 names a/t/x.yaml"),
        "{}",
        h.stdout
    );
}

/// fj#628: the old path of a `git mv` is in neither the tree nor the index, and
/// another session's edit beside it is set aside.
#[test]
fn a_file_moved_beside_anothers_edit_is_reviewed() {
    use std::time::{Duration, SystemTime};
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    support::init_repo(repo);
    write(repo, "a/old.sh", "echo 1\n");
    write(repo, "a/gone.sh", "echo 2\n");
    write(repo, "theirs.txt", "one\n");
    write(repo, "deploy.sh", "sh a/old.sh\n");
    commit_all(repo, "init");
    write(repo, "theirs.txt", "two\n");
    let dir = TempDir::new().unwrap();
    let main = dir.path().join("b.jsonl");
    let from = SystemTime::now();
    std::fs::write(&main, bash_call("c1", from, None)).unwrap();
    let cache = TempDir::new().unwrap();
    let line = "git mv a/old.sh a/new.sh && rm a/gone.sh";
    bracketed_call("b", "c1", repo, cache.path(), &main, line, || {
        git(repo, &["mv", "a/old.sh", "a/new.sh"]);
        std::fs::remove_file(repo.join("a/gone.sh")).unwrap();
    });
    let to = SystemTime::now() + Duration::from_millis(1);
    std::fs::write(
        &main,
        [bash_call("c1", from, Some(to)), bash_call("c2", to, None)].concat(),
    )
    .unwrap();
    let h = bracketed_call("b", "c2", repo, cache.path(), &main, "git diff HEAD", || {});
    for said in [
        "read as committed: theirs.txt",
        "2 changed file(s) (1 deleted)",
        "deploy.sh:1 names a/old.sh",
    ] {
        assert!(h.stdout.contains(said), "{said}: {}", h.stdout);
    }
}

/// #453: a definition the session added, called from the pending text of a
/// changed file it shows no write of: that file is read as committed, so
/// the answer says the definition's callers may be missing rather than that
/// nothing calls it.
#[test]
fn a_caller_in_a_file_read_as_committed_is_named_as_an_unknown() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    write(
        repo,
        "shop/discount.py",
        "def discount(amount):\n    return amount * 0.9\n",
    );
    write(
        repo,
        "shop/pricing.py",
        "from shop.discount import discount\n\n\ndef total(items):\n    return discount(sum(i.price for i in items))\n",
    );
    // Names only a longer word.
    write(
        repo,
        "shop/inventory.py",
        "def restock(item):\n    # discounts apply later\n    return item.count + 1\n",
    );
    let dir = TempDir::new().unwrap();
    let own = transcript(dir.path(), &[repo.join("shop/discount.py")], &[]);
    let h = inspect_with_transcript(repo, "git diff", Some(&own));
    assert!(
        h.stdout.contains("2 other changed file(s) show no write by this session or its subagents and are read as committed: shop/inventory.py, shop/pricing.py."),
        "{}",
        h.stdout
    );
    assert!(
        h.stdout.contains(
            "(callers may be missing: discount named in 1 changed file(s) read as committed: shop/pricing.py)"
        ),
        "{}",
        h.stdout
    );
}

/// #549: the header names what the snapshot holds — the index for a staged
/// inspection, this session's edits for a scoped one — not a bare tree id.
#[test]
fn the_header_names_what_the_snapshot_holds() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let fresh = |command: &str| {
        let cache = TempDir::new().unwrap();
        context_of(&inspect(repo, cache.path(), command))
    };
    let all = fresh("git diff");
    assert!(
        all.contains("diffctx impact for uncommitted changes:"),
        "{all}"
    );
    git(repo, &["add", "shop/pricing.py"]);
    let staged = fresh("git diff --cached");
    assert!(
        staged.contains("diffctx impact for staged changes (index tree "),
        "{staged}"
    );
    add_unrelated_edit(repo);
    let dir = TempDir::new().unwrap();
    let own = transcript(dir.path(), &[repo.join("shop/inventory.py")], &[]);
    let scoped = inspect_with_transcript(repo, "git diff", Some(&own));
    assert!(
        scoped
            .stdout
            .contains("diffctx impact for this session's edits (snapshot tree "),
        "{}",
        scoped.stdout
    );
}

/// #555: a pin at or below 1.18.4 cuts `hook.log` at 256 KiB, each time
/// overwriting what it rotated before; the runs this binary logged survive.
#[test]
fn an_older_pins_log_rotation_keeps_this_binarys_history() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let h = hook(
        repo,
        cache.path(),
        &payload_in_session("kept-1", repo, "ls"),
    );
    assert_eq!(h.code, Some(0));
    let dir = cache.path().join("diffctx");
    for _ in 0..2 {
        let old = dir.join("hook.log");
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&old)
            .and_then(|mut f| f.write_all(&vec![b'x'; 256 * 1024 + 1]))
            .unwrap();
        std::fs::rename(&old, dir.join("hook.log.1")).unwrap();
    }
    let kept: String = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| std::fs::read_to_string(e.ok()?.path()).ok())
        .collect();
    assert!(
        kept.lines().any(|l| l.split(' ').nth(1) == Some("kept-1")),
        "the run's line is gone"
    );
}

/// #508: a rebase replays commits onto another base; it is read off the
/// reflog as one review of what was replayed, from the commit it replays onto.
#[test]
fn a_rebase_is_reviewed_from_where_it_replays_onto() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "shop/pricing.py"]);
    git(repo, &["branch", "-M", "main"]);
    git(repo, &["checkout", "-q", "-b", "topic"]);
    add_unrelated_edit(repo);
    commit_all(repo, "restock");
    git(repo, &["checkout", "-q", "main"]);
    write(repo, "README.md", "# shop\n\nmore\n");
    commit_all(repo, "docs");
    let cache = TempDir::new().unwrap();
    let h = run_line(repo, cache.path(), "git rebase -q main topic");
    let context = context_of(&h);
    assert!(context.contains("what this rebase recorded"), "{context}");
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
}

/// An empty commit changes no file: one line says so, never silence.
#[test]
fn an_empty_commit_is_said_to_change_no_file() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "shop/pricing.py"]);
    let cache = TempDir::new().unwrap();
    let h = run_line(repo, cache.path(), "git commit -q --allow-empty -m empty");
    let context = context_of(&h);
    assert!(context.contains("changes no file"), "{context}");
}

/// #508: a repository named by `--git-dir` and `--work-tree`, or by `GIT_DIR`
/// and `GIT_WORK_TREE`, is reviewed from the directory the call starts in or
/// from another one (gh#1049).
#[test]
fn a_commit_through_git_dir_is_reviewed_from_any_directory() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let elsewhere = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let dir = repo.display();
    let command = format!("git --git-dir='{dir}/.git' --work-tree='{dir}' commit -qam vat");
    let context = context_of(&line_in("s1", repo, cache.path(), &[], &command));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
    let env =
        format!("GIT_DIR='{dir}/.git' GIT_WORK_TREE='{dir}' git commit -q --allow-empty -m e");
    let context = context_of(&line_in("s2", repo, cache.path(), &[], &env));
    assert!(context.contains("changes no file"), "{context}");
    let from_elsewhere =
        format!("git --git-dir='{dir}/.git' --work-tree='{dir}' commit -q --allow-empty -m n");
    let h = line_in("s3", elsewhere.path(), cache.path(), &[], &from_elsewhere);
    assert!(
        context_of(&h).contains("changes no file"),
        "{from_elsewhere}: {}",
        h.stdout
    );
}

/// fj#127: a script that commits shows no git on its line; the repository the
/// call starts in is watched, and git's record of it is reviewed.
#[test]
fn a_commit_inside_a_script_is_reviewed() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let scripts = TempDir::new().unwrap();
    let script = scripts.path().join("release.sh");
    std::fs::write(&script, "#!/bin/sh\ncd \"$1\" && git commit -qam vat\n").unwrap();
    let command = format!("sh '{}' '{}'", script.display(), repo.display());
    let cache = TempDir::new().unwrap();
    let context = context_of(&run_line(repo, cache.path(), &command));
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
}

/// gh#596: a force-push that replaces a tip reviews what changed between the
/// two tips, and says the ref was rewritten; not the whole rewritten commit.
#[test]
fn a_force_push_reviews_the_delta_between_the_tips() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    commit_all(repo, "vat");
    git(repo, &["push", "-q", "origin", "HEAD:main"]);
    add_unrelated_edit(repo);
    let cache = TempDir::new().unwrap();
    let h = run_line(
        repo,
        cache.path(),
        "git commit -qa --amend --no-edit && git push -qf origin HEAD:main",
    );
    let context = context_of(&h);
    assert!(context.contains("was rewritten"), "{context}");
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
    assert!(
        !context.contains("shop/checkout.py::charge"),
        "the pricing change was on both tips: {context}"
    );
}

/// A branch that shares no commit with the remote starts from a root: the
/// push is reviewed from the empty tree, as a range with nothing to descend
/// from, never refused.
#[test]
fn a_push_of_an_unrelated_branch_is_reviewed_from_the_empty_tree() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--orphan", "fresh"]);
    git(repo, &["rm", "-rfq", "."]);
    write(repo, "lone/solo.py", "def solo():\n    return 1\n");
    commit_all(repo, "fresh");
    let cache = TempDir::new().unwrap();
    let h = run_line(repo, cache.path(), "git push -q origin HEAD");
    let context = context_of(&h);
    assert!(
        context.contains("reaches nothing outside the diff"),
        "{context}"
    );
    assert!(!context.contains("did not review"), "{context}");
}

/// gh#669: a push that publishes a commit no call of this session made says so.
#[test]
fn a_push_names_the_commits_this_session_did_not_make() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    commit_all(repo, "held back by a peer");
    add_unrelated_edit(repo);
    let cache = TempDir::new().unwrap();
    let h = run_line(
        repo,
        cache.path(),
        "git commit -qam restock && git push -q origin HEAD:main",
    );
    let context = context_of(&h);
    assert!(context.contains("did not make"), "{context}");
    assert!(context.contains("held back by a peer"), "{context}");
    assert!(!context.contains("'restock'"), "{context}");
}

/// The answer that a push reaches nothing still names the commit it publishes
/// that the session did not make.
#[test]
fn a_push_that_reaches_nothing_names_the_foreign_commit() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "shop/pricing.py"]);
    write(repo, "README.md", "# shop\n\nnotes\n");
    commit_all(repo, "held back by a peer");
    let cache = TempDir::new().unwrap();
    let line = "git push -q origin HEAD:main";
    let context = context_of(&run_line(repo, cache.path(), line));
    assert!(context.contains("reaches nothing"), "{context}");
    assert!(context.contains("held back by a peer"), "{context}");
}

/// The next push does not read the commits an earlier call of the session
/// made as foreign.
#[test]
fn a_push_of_this_sessions_earlier_commit_names_nothing() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    let committed = run_line(repo, cache.path(), "git commit -qam vat");
    assert!(context_of(&committed).contains("what this commit recorded"));
    let pushed = run_line(repo, cache.path(), "git push -q origin HEAD:main");
    let context = pushed.stdout;
    assert!(!context.contains("did not make"), "{context}");
}

/// A `git-mux` ahead of the real git on `PATH` that commits the way git-mux
/// does — `update-ref -m git-mux`, never `git commit` — and pushes with git.
#[cfg(unix)]
fn path_with_git_mux(dir: &Path) -> std::ffi::OsString {
    let shim = dir.join("git-mux");
    support::fake_git::install(
        &shim,
        "#!/bin/sh\nset -e\nverb=$1; shift\nif [ \"$verb\" = push ]; then exec git push -q origin HEAD:main; fi\nmsg=\nwhile [ $# -gt 0 ]; do case $1 in -m) msg=$2; shift 2;; --) shift; break;; *) shift;; esac; done\ngit add -- \"$@\"\nparent=$(git rev-parse HEAD)\nc=$(git commit-tree \"$(git write-tree)\" -p \"$parent\" -m \"$msg\")\ngit update-ref -m git-mux \"$(git symbolic-ref HEAD)\" \"$c\" \"$parent\"\n",
    );
    let mut paths = vec![dir.to_path_buf()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(paths).unwrap()
}

/// gh#1029: `git mux commit` is a commit of this session's, reviewed when it
/// lands, and the `git mux push` after it names none of it as foreign.
#[cfg(unix)]
#[test]
fn a_git_mux_commit_is_this_sessions_own() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    let tools = TempDir::new().unwrap();
    let path = path_with_git_mux(tools.path());
    let env = [("PATH", Path::new(&path))];
    let cache = TempDir::new().unwrap();
    let committed = line_in(
        "s1",
        repo,
        cache.path(),
        &env,
        "git mux commit -m vat -- . | grep -c vat",
    );
    let context = context_of(&committed);
    assert!(context.contains("what this commit recorded"), "{context}");
    let pushed = line_in("s1", repo, cache.path(), &env, "git mux push");
    let context = context_of(&pushed);
    assert!(context.contains("none of it is new to review"), "{context}");
    assert!(!context.contains("did not make"), "{context}");
}

/// In a shared checkout another session's `git mux sync` replays the branch while this
/// line runs: the commit it lands then grows from the replayed tip, not from where
/// the line started, and its review does not take in what the sync brought.
#[test]
fn a_commit_landed_after_anothers_sync_is_reviewed() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    git(repo, &["stash", "-q"]);
    write(repo, "peer.txt", "a peer's commit\n");
    commit_all(repo, "peer");
    git(repo, &["stash", "pop", "-q"]);
    let command = "\
        up=$(git commit-tree origin/main^{tree} -p origin/main -m upstream) && \
        git update-ref refs/remotes/origin/main $up && \
        tip=$(git commit-tree HEAD^{tree} -p $up -m peer) && \
        git update-ref -m 'git-mux sync' refs/heads/main $tip && \
        git commit -qam vat";
    let context = context_of(&run_line(repo, cache.path(), command));
    assert!(context.contains("what this commit recorded"), "{context}");
    assert!(context.contains("shop/pricing.py"), "{context}");
    let parent = git_command(repo)
        .args(["rev-parse", "HEAD~1"])
        .output()
        .unwrap();
    let from = String::from_utf8(parent.stdout).unwrap();
    let logged = last_log_line(cache.path());
    assert!(logged.contains(&format!("{}..", from.trim())), "{logged}");
}

/// The same for a commit another session amended while this line ran.
#[test]
fn a_commit_landed_after_anothers_amend_is_reviewed() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    git(repo, &["stash", "-q"]);
    write(repo, "peer.txt", "a peer's commit\n");
    commit_all(repo, "peer");
    git(repo, &["stash", "pop", "-q"]);
    let command = "git commit -qam vat";
    let before = payload_in_session("s1", repo, command);
    hook_in_env(repo, cache.path(), "pretooluse", &[], &[], &before);
    let amend = "git commit -q --amend -m 'peer, reworded'";
    line_in("s2", repo, cache.path(), &[], amend);
    sh(repo, &[], command);
    let after = in_session("s1", &payload_for("PostToolUse", repo, command));
    let context = context_of(&hook_in_env(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &[],
        &after,
    ));
    assert!(context.contains("what this commit recorded"), "{context}");
    assert!(context.contains("shop/pricing.py"), "{context}");
}

/// #640: a push of commits this session's calls made and had reviewed when
/// they landed says so in one line, and does not list their callers again
/// under "check these callers" - the one that reached nothing included.
#[test]
fn a_push_of_commits_already_reviewed_says_so_and_lists_no_callers() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    let first = run_line(repo, cache.path(), "git commit -qam vat");
    assert!(context_of(&first).contains("shop/checkout.py::charge"));
    write(repo, "README.md", "# shop\n\nnotes\n");
    let second = run_line(repo, cache.path(), "git commit -qam readme");
    assert!(
        context_of(&second).contains("reaches nothing"),
        "{}",
        second.stdout
    );
    let pushed = run_line(repo, cache.path(), "git push -q origin HEAD:main");
    let context = context_of(&pushed);
    assert!(context.contains("none of it is new to review"), "{context}");
    assert!(!context.contains("shop/checkout.py::charge"), "{context}");
    assert!(!context.contains("Check the"), "{context}");
}

/// fj#605: a push of a commit this session had reviewed and one it had not
/// reviews the one, and says how many it left out.
#[test]
fn a_push_of_one_new_commit_over_a_reviewed_one_reviews_the_new_one() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    let first = run_line(repo, cache.path(), "git commit -qam vat");
    assert!(context_of(&first).contains("shop/checkout.py::charge"));
    add_unrelated_edit(repo);
    let line = "git commit -qam restock && git push -q origin HEAD:main";
    let context = context_of(&run_line(repo, cache.path(), line));
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
    assert!(
        context.contains("1 older commit(s) of this push were reviewed"),
        "{context}"
    );
    assert!(!context.contains("shop/checkout.py::charge"), "{context}");
}

/// A rebase reviews the commits it replayed when it lands; the push of that
/// same range, in the same session, points at that review and prints no
/// second block of the same callers (the commit/push hook re-reviewed reviewed
/// commits: the same block after `git rebase` and again after `git push`).
#[test]
fn a_push_of_what_a_rebase_replayed_and_had_reviewed_is_not_reviewed_again() {
    let (tmp, _remote) = repo_beside_a_bare_remote();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "shop/pricing.py"]);
    git(repo, &["branch", "-M", "main"]);
    git(repo, &["checkout", "-q", "-b", "topic"]);
    add_unrelated_edit(repo);
    commit_all(repo, "restock");
    git(repo, &["checkout", "-q", "main"]);
    write(repo, "README.md", "# shop\n\nmore\n");
    commit_all(repo, "docs");
    git(repo, &["push", "-q", "origin", "main"]);
    let cache = TempDir::new().unwrap();
    let rebased = run_line(repo, cache.path(), "git rebase -q main topic");
    let context = context_of(&rebased);
    assert!(context.contains("what this rebase recorded"), "{context}");
    assert!(context.contains("shop/shelf.py::refill"), "{context}");
    let pushed = run_line(repo, cache.path(), "git push -q origin topic:main");
    let context = context_of(&pushed);
    assert!(context.contains("none of it is new to review"), "{context}");
    assert!(!context.contains("shop/shelf.py::refill"), "{context}");
    assert!(!context.contains("Check the"), "{context}");
}

/// The hook answers a search for a name only when the search path lies inside
/// the repository the session is in. A Grep of the repository's parent is
/// silent and says why in the log (`outside-repo`; the base logged `not-git`,
/// as if the session had no repository); a path inside, however spelled,
/// answers. An inspection whose tool response is empty is the inspection of
/// the working tree all the same: the answer never reads the response.
#[test]
fn a_search_outside_the_repository_is_silent_and_logged_as_such() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let cache = TempDir::new().unwrap();
    let grep_at = |session: &str, path: Option<&Path>| {
        let mut payload: serde_json::Value =
            serde_json::from_str(&in_session(session, &search_payload(repo, "Grep", "total")))
                .unwrap();
        if let Some(path) = path {
            payload["tool_input"]["path"] = path.to_string_lossy().into_owned().into();
        }
        hook_with(repo, cache.path(), "posttooluse", &[], &payload.to_string())
    };
    let outside = grep_at("s1", Some(repo.parent().unwrap()));
    assert_eq!((outside.code, outside.stdout.as_str()), (Some(0), ""));
    assert!(
        last_log_line(cache.path()).contains(" outside-repo "),
        "{}",
        last_log_line(cache.path())
    );
    for (n, path) in [None, Some(repo), Some(&repo.join("shop"))]
        .into_iter()
        .enumerate()
    {
        let inside = grep_at(&format!("in{n}"), path);
        assert!(
            context_of(&inside).contains("shop/checkout.py::charge"),
            "{path:?}: {}",
            inside.stdout
        );
    }
    let mut diff: serde_json::Value = serde_json::from_str(&in_session(
        "diff",
        &payload_for("PostToolUse", repo, "git diff"),
    ))
    .unwrap();
    diff["tool_response"] = serde_json::json!({"stdout": "", "stderr": ""});
    let diff_cache = TempDir::new().unwrap();
    let shown = hook_with(
        repo,
        diff_cache.path(),
        "posttooluse",
        &[],
        &diff.to_string(),
    );
    assert!(
        context_of(&shown).contains("shop/checkout.py::charge"),
        "{}",
        shown.stdout
    );
}

/// #667: a search whose matched files neither define the name nor use it (it
/// is spelled in a comment) is settled from the files' own syntax, before any
/// symbol is built; one that matches a use still builds the answer.
#[test]
fn a_search_matching_no_definition_or_use_builds_no_answer() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    write(repo, "notes/tasks.py", "# restock the shelf nightly\n");
    commit_all(repo, "notes");
    let profiles = TempDir::new().unwrap();
    let mut n = 0;
    let mut search = |query: &str| {
        n += 1;
        let ran = scrubbed_sh(repo, query).output().unwrap();
        let mut payload: serde_json::Value = serde_json::from_str(&in_session(
            &format!("s{n}"),
            &search_payload(repo, "Bash", query),
        ))
        .unwrap();
        payload["tool_response"] =
            serde_json::json!({"stdout": String::from_utf8_lossy(&ran.stdout), "stderr": ""});
        let profile = profiles.path().join(format!("run{n}.jsonl"));
        let h = hook_in_env(
            repo,
            cache.path(),
            "posttooluse",
            &[],
            &[("DIFFCTX_PROFILE", profile.as_path())],
            &payload.to_string(),
        );
        let phases = std::fs::read_to_string(&profile).unwrap_or_default();
        (h, phases)
    };
    let (comment, phases) = search("grep -n restock notes/tasks.py");
    assert_eq!(comment.stdout, "");
    assert!(
        last_log_line(cache.path()).contains(" out-of-scope "),
        "{}",
        last_log_line(cache.path())
    );
    assert!(
        !phases.contains("impact.setup"),
        "no symbol was built for a comment: {phases}"
    );
    let (used, phases) = search("grep -n restock shop/shelf.py");
    assert!(
        context_of(&used).contains("shop/shelf.py::refill"),
        "{}",
        used.stdout
    );
    assert!(phases.contains("impact.setup"), "{phases}");
    // The parts of a phase are reported beside it, outside its sum: which
    // resolver the setup opened, and the work of the callers' loop.
    assert!(phases.contains("resolver.open.head:Python"), "{phases}");
    assert!(phases.contains("impact.setup.cells"), "{phases}");
}

/// #676: a newline ends a statement as `;` does, so a grep on a later line of
/// a multi-line command is looked up like one that starts it.
#[test]
fn a_grep_on_a_later_line_of_a_command_is_answered() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    commit_all(repo, "vat");
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(repo, "Bash", "true\ngrep -rn 'total(' shop/"),
    );
    assert!(
        context_of(&h).contains("shop/checkout.py::charge"),
        "{}",
        h.stdout
    );
}

/// AC8: what the hook says for one searched name on a clean tree is at most
/// 150 tokens, the lead line included, however many callers the name has.
#[test]
fn a_clean_tree_search_answer_fits_one_hundred_and_fifty_tokens() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    for i in 0..40 {
        write(
            repo,
            &format!("shop/user_{i}.py"),
            &format!(
                "from shop.pricing import total\n\n\ndef use_{i}(cart):\n    return total(cart.items) + {i}\n"
            ),
        );
    }
    commit_all(repo, "users");
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(repo, "Bash", "grep -rn 'total(' shop/"),
    );
    let context = context_of(&h);
    assert!(context.contains("--symbol total"), "{context}");
    assert!(
        context.contains("shop/pricing.py::total"),
        "the definition is named: {context}"
    );
    assert!(
        context.contains("called from shop/"),
        "with a caller: {context}"
    );
    let tokens = diffctx_base::tokenizer::count_tokens(&context);
    assert!(tokens <= 150, "{tokens} tokens: {context}");
}

/// The cap never sheds the last definition a lookup names: one whose path
/// and caller leave no room under 150 tokens is still named with its
/// strongest caller, where it used to become a line naming only the budget
/// that would show it (gh#1040).
#[test]
fn a_lookup_names_its_definition_even_past_the_cap() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let deep = "services/billing_reconciliation/adapters/settlement_providers";
    write(
        repo,
        &format!("{deep}/quarterly_settlement_reconciliation.py"),
        "def reconcile_quarterly_settlement_statement(statement):\n    return statement\n",
    );
    write(repo, &format!("{deep}/__init__.py"), "");
    for i in 0..6 {
        write(
            repo,
            &format!("{deep}/settlement_statement_consumer_number_{i}.py"),
            &format!(
                "from services.billing_reconciliation.adapters.settlement_providers.quarterly_settlement_reconciliation import reconcile_quarterly_settlement_statement\n\n\ndef consume_settlement_statement_{i}(s):\n    return reconcile_quarterly_settlement_statement(s)\n"
            ),
        );
    }
    commit_all(repo, "settlement");
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(
            repo,
            "Bash",
            "grep -rn 'reconcile_quarterly_settlement_statement(' services/",
        ),
    );
    let context = context_of(&h);
    assert!(
        context.contains(
            "quarterly_settlement_reconciliation.py::reconcile_quarterly_settlement_statement"
        ),
        "{context}"
    );
    assert!(context.contains("called from "), "{context}");
    assert!(!context.contains("omitted: the answer cap"), "{context}");
}

/// M1: a log line names the tool call it belongs to, which joins a call's
/// lines with the transcript, and every repository something landed in.
#[test]
fn a_log_line_names_the_call_and_the_repositories_that_landed() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let command = "git commit -qam vat";
    let with_call = |doc: String| {
        let mut doc: serde_json::Value = serde_json::from_str(&doc).unwrap();
        doc["tool_use_id"] = "toolu_log_1".into();
        doc.to_string()
    };
    let pre = hook(
        repo,
        cache.path(),
        &with_call(payload_in_session("s1", repo, command)),
    );
    assert_eq!(pre.stdout, "");
    sh(repo, &[], command);
    let after = with_call(in_session("s1", &payload_for("PostToolUse", repo, command)));
    hook_with(repo, cache.path(), "posttooluse", &[], &after);
    let log = hook_log(cache.path());
    let lines: Vec<&str> = log.lines().collect();
    assert!(lines[0].contains(" call=toolu_log_1 roots=- "), "{log}");
    let name = repo.file_name().unwrap().to_string_lossy().to_string();
    let landed = lines[1];
    assert!(landed.contains(" call=toolu_log_1 roots="), "{log}");
    assert!(
        landed
            .split(' ')
            .any(|f| f.starts_with("roots=") && f.contains(&name)),
        "{log}"
    );
    assert!(
        landed.split(' ').next_back() == Some(diffctx_answer::run_provenance::BUILD_LABEL),
        "the version stays last: {log}"
    );
}

/// A `git` ahead of the real one on `PATH` that refuses every call spelling
/// `arg` as an argument and runs the rest: one read of git's fails while
/// the repository stays whole. Returns the `PATH` to run the hook with.
#[cfg(unix)]
fn path_refusing(dir: &Path, arg: &str) -> std::ffi::OsString {
    let real = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("locate git");
    let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
    let bin = dir.join("refusing-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let shim = bin.join("git");
    support::fake_git::install(
        &shim,
        &format!(
            "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = '{arg}' ]; then echo 'fatal: simulated refusal' >&2; exit 128; fi\ndone\nexec '{real}' \"$@\"\n"
        ),
    );
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(paths).unwrap()
}

/// A `git diff --raw` that fails says nothing about which files changed:
/// the commit it was asked to review is said to be unread, never "changes
/// no file". On the base the failed read was `None`, which `prepared` took
/// for "nothing changed" and printed as an empty commit.
#[cfg(unix)]
#[test]
fn a_commit_whose_raw_diff_git_refused_is_not_called_empty() {
    let tmp = repo_with_pending_change();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let path = path_refusing(tools.path(), "--raw");
    let env = [("PATH", Path::new(&path))];
    let h = line_in("s1", repo, cache.path(), &env, "git commit -qam vat");
    let context = context_of(&h);
    assert!(
        context.contains("did not analyse this command"),
        "{context}"
    );
    assert!(context.contains("git refused a read"), "{context}");
    assert!(!context.contains("changes no file"), "{context}");
}

/// The gate's `PreToolUse` on a commit whose diff git refused answers that
/// the change was not reviewed, instead of the silence that lets it run as
/// if it were clean (the base returned `Err("clean")`, an empty stdout).
#[cfg(unix)]
#[test]
fn a_gated_commit_whose_raw_diff_git_refused_is_not_reviewed() {
    let tmp = repo_with_pending_change();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["add", "-A"]);
    let path = path_refusing(tools.path(), "--raw");
    let env = [("PATH", Path::new(&path))];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &env,
        &payload(repo, "git commit -m vat"),
    );
    let context = context_of(&h);
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(context.contains("git refused a read"), "{context}");
}

/// An inspection whose list of changed paths git refused has no changed
/// file to look at: it is said to be unreviewed, not "clean" (on the base
/// the failed listing was an empty one, and the run ended in silence).
#[cfg(unix)]
#[test]
fn an_inspection_whose_path_listing_git_refused_is_not_reviewed() {
    let tmp = repo_with_pending_change();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let path = path_refusing(tools.path(), "--name-only");
    let env = [("PATH", Path::new(&path))];
    let diff = in_session("s1", &payload_for("PostToolUse", repo, "git diff"));
    let h = hook_in_env(repo, cache.path(), "posttooluse", &[], &env, &diff);
    let context = context_of(&h);
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(context.contains("git refused a read"), "{context}");
    assert!(context.contains(" --diff HEAD --mode"), "{context}");
}

/// A review that failed names the files it changes; when git refused that
/// listing too it says the files could not be listed, never an empty list
/// (the base left the sentence out, which read as a change with no file).
#[cfg(unix)]
#[test]
fn a_failed_review_says_when_its_changed_files_could_not_be_listed() {
    let tmp = repo_with_pending_change();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["add", "-A"]);
    let path = path_refusing(tools.path(), "--no-commit-id");
    let env = [
        ("PATH", Path::new(&path)),
        ("DIFFCTX_EVAL_STRICT", Path::new("1")),
        ("DIFFCTX_NOT_A_SETTING", Path::new("1")),
    ];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &env,
        &payload(repo, "git commit -m vat"),
    );
    let context = context_of(&h);
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(
        context.contains("Its changed files could not be listed"),
        "{context}"
    );
    assert!(!context.contains("It changes"), "{context}");
}

/// A search answered while git refused the read of the pending change says
/// so: which names the change edits is unknown (on the base the failed
/// identity was "nothing changed", and the search was answered as if no name
/// were edited).
#[cfg(unix)]
#[test]
fn a_search_whose_pending_change_git_refused_says_it_could_not_read_it() {
    let tmp = repo_with_pending_change();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let path = path_refusing(tools.path(), "--raw");
    let env = [("PATH", Path::new(&path))];
    let h = hook_in_env(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &env,
        &search_payload(repo, "Bash", "grep -rn 'total(' shop/"),
    );
    let context = context_of(&h);
    assert!(
        context.contains("could not read the pending change"),
        "{context}"
    );
}

/// The engine's own probe of the repository (`rev-parse --git-dir`) refused
/// on an inspection: the change is said to be unreviewed. On the base only a
/// commit, push or pull request said so; an inspection whose review failed
/// printed nothing, which reads as a clean one.
#[cfg(unix)]
#[test]
fn an_inspection_whose_engine_read_git_refused_is_not_reviewed() {
    let tmp = repo_with_pending_change();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let path = path_refusing(tools.path(), "--git-dir");
    let env = [("PATH", Path::new(&path))];
    let diff = in_session("s1", &payload_for("PostToolUse", repo, "git diff"));
    let h = hook_in_env(repo, cache.path(), "posttooluse", &[], &env, &diff);
    let context = context_of(&h);
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(context.contains("git refused a read"), "{context}");
}

/// An amend whose `HEAD~1` git refused to resolve is a failed read, not a
/// commit with no parent: said, instead of the silence that means "no
/// range". On the base both answers were `None`.
#[cfg(unix)]
#[test]
fn an_amend_whose_parent_git_refused_to_resolve_is_not_reviewed() {
    let tmp = repo_with_pending_change();
    let tools = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["add", "-A"]);
    let path = path_refusing(tools.path(), "HEAD~1");
    let env = [("PATH", Path::new(&path))];
    let h = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &["--gate"],
        &env,
        &payload(repo, "git commit --amend -m vat"),
    );
    let context = context_of(&h);
    assert!(context.contains("diffctx did not review"), "{context}");
    assert!(context.contains("git refused a read"), "{context}");
}

/// What the hook put between its lead and its notes.
fn hook_block(context: &str) -> &str {
    let (_, after) = context
        .split_once("What it reaches outside the diff:\n")
        .unwrap_or_else(|| panic!("no review block in {context:?}"));
    after.split("\nCheck ").next().unwrap_or(after)
}

/// The answer without its header line, which names what was reviewed: the hook
/// says the snapshot it read, the command line the range it was given.
fn after_header(text: &str) -> String {
    text.trim_end()
        .split_once('\n')
        .map_or("", |(_, rest)| rest)
        .trim_end()
        .to_string()
}

/// The hook's block is the engine's render of the same change, not a text of its
/// own: where the automatic answer cuts nothing, it is what the command line prints.
#[test]
fn the_hooks_block_is_what_the_command_line_prints() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, "git diff"),
    );
    let context = context_of(&h);
    let block = after_header(hook_block(&context));
    assert!(block.contains("shop/checkout.py::charge"), "{context}");

    let cli = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache.path())
        .args([".", "--diff", "HEAD", "--mode", "impact", "-f", "md", "-q"])
        .output()
        .expect("run diffctx");
    assert!(cli.status.success());
    let cli = String::from_utf8(cli.stdout).unwrap();
    assert_eq!(block, after_header(&cli), "hook:\n{context}\ncli:\n{cli}");
}

/// fj#170: a checkout can hold a million untracked files, and listing them
/// one by one took 20 s to 26 s of the hook's 30 s before anything was read.
/// Whether a change is analysable never needs that listing: a collapsed
/// directory entry names the untracked part. The property is the one the
/// slow listing violates and no clock decides: the calls git was asked.
#[cfg(unix)]
mod untracked_listing {
    use super::*;
    use support::fake_git::FAKE_GIT;

    /// Only a withheld Markdown file changes (modified, tracked), beside
    /// untracked directories: nothing in the change is analysable.
    pub(crate) fn repo_with_only_a_withheld_change() -> TempDir {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path();
        git(repo, &["init", "-q", "."]);
        git(repo, &["config", "user.email", "test@example.com"]);
        git(repo, &["config", "user.name", "diffctx tests"]);
        write(repo, ".diffctx/ignore", "notes/\n");
        write(repo, "notes/plan.md", "# plan\n");
        write(
            repo,
            "shop/pricing.py",
            "def total(items):\n    return sum(i.price for i in items)\n",
        );
        commit_all(repo, "initial");
        write(repo, "notes/plan.md", "# plan\n\nmore\n");
        for dir in 0..6 {
            for file in 0..4 {
                write(repo, &format!("bulk/d{dir}/f{file}.txt"), "x\n");
            }
        }
        tmp
    }

    /// The git calls one hook event made, through the logging shim.
    pub(crate) fn calls_of(
        repo: &Path,
        cache: &Path,
        shim: &Path,
        event: &str,
        line: &str,
    ) -> Calls {
        let bin = shim.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake = bin.join("git");
        support::fake_git::install(&fake, FAKE_GIT);
        let real = Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .expect("locate git");
        let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let log = shim.join("calls");
        let env = [
            ("PATH", Path::new(&path)),
            ("REAL_GIT", Path::new(&real)),
            ("FAKE_GIT_CALLS", log.as_path()),
        ];
        let out = hook_in_env(
            repo,
            cache,
            "posttooluse",
            &[],
            &env,
            &payload_for(event, repo, line),
        );
        Calls {
            hook_stdout: out.stdout,
            lines: std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect(),
        }
    }

    pub(crate) struct Calls {
        pub hook_stdout: String,
        pub lines: Vec<String>,
    }

    impl Calls {
        /// Calls that list every untracked file instead of its directory.
        pub(crate) fn per_file_listings(&self) -> Vec<&str> {
            self.lines
                .iter()
                .map(String::as_str)
                .filter(|call| {
                    let words: Vec<&str> = call.split_whitespace().collect();
                    let lists_untracked = words
                        .iter()
                        .any(|w| matches!(*w, "-o" | "--others" | "--untracked-files=all"));
                    lists_untracked && !words.contains(&"--directory")
                })
                .collect()
        }
    }
}

#[cfg(unix)]
#[test]
fn a_pending_change_with_nothing_analysable_lists_no_untracked_file_one_by_one() {
    let tmp = untracked_listing::repo_with_only_a_withheld_change();
    let repo = tmp.path();
    for (n, line) in ["git diff", "grep -rn total shop"].into_iter().enumerate() {
        let cache = TempDir::new().unwrap();
        let shim = TempDir::new().unwrap();
        let calls =
            untracked_listing::calls_of(repo, cache.path(), shim.path(), "PostToolUse", line);
        assert_eq!(
            calls.per_file_listings(),
            Vec::<&str>::new(),
            "entry {n} ({line}) asked git for every untracked file; calls:\n{}",
            calls.lines.join("\n")
        );
        assert!(
            !calls.hook_stdout.contains("partial"),
            "entry {n} ({line}): {}",
            calls.hook_stdout
        );
    }
}

/// The review of a pushed range reads no checkout listing at all; a push is
/// reviewed from its trees, so a large untracked tree costs it nothing.
#[cfg(unix)]
#[test]
fn a_push_review_lists_no_untracked_file_one_by_one() {
    let tmp = untracked_listing::repo_with_only_a_withheld_change();
    let repo = tmp.path();
    let remote = TempDir::new().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "."]);
    git(
        repo,
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    git(repo, &["push", "-q", "-u", "origin", "HEAD"]);
    git(repo, &["add", "notes/plan.md"]);
    git(repo, &["commit", "-q", "-m", "plan", "--", "notes/plan.md"]);
    let cache = TempDir::new().unwrap();
    let shim = TempDir::new().unwrap();
    let pre = hook_with(
        repo,
        cache.path(),
        "pretooluse",
        &[],
        &payload_in_session("s1", repo, "git push"),
    );
    assert_eq!(pre.stdout, "");
    sh(repo, &[], "git push -q");
    let calls =
        untracked_listing::calls_of(repo, cache.path(), shim.path(), "PostToolUse", "git push");
    assert_eq!(
        calls.per_file_listings(),
        Vec::<&str>::new(),
        "calls:\n{}",
        calls.lines.join("\n")
    );
    assert!(
        !calls.hook_stdout.contains("partial"),
        "{}",
        calls.hook_stdout
    );
}

/// fj#170: the untracked part of a pending change is read collapsed, and a
/// directory is expanded for what it holds: a package directory no git
/// listing names file by file is still a change the review reads.
#[test]
fn a_search_for_a_name_defined_in_an_untracked_directory_is_answered() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "."]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
    write(
        repo,
        "main.py",
        "from pkg.tools import convert\n\n\ndef run(x):\n    return convert(x)\n",
    );
    commit_all(repo, "main");
    write(repo, "pkg/tools.py", "def convert(x):\n    return int(x)\n");
    let cache = TempDir::new().unwrap();
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(repo, "Grep", "def convert"),
    );
    let context = context_of(&h);
    assert!(context.contains("`convert`"), "{context}");
    assert!(context.contains("main.py::run"), "{context}");
}

/// A policy file inside an untracked directory the read expanded still
/// withholds what it names, and the file beside it stays reviewed.
#[test]
fn a_policy_in_an_expanded_untracked_directory_withholds_its_files() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "."]);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
    write(
        repo,
        "main.py",
        "from pkg.tools import convert\n\n\ndef run(x):\n    return convert(x)\n",
    );
    commit_all(repo, "main");
    write(repo, "pkg/tools.py", "def convert(x):\n    return int(x)\n");
    write(repo, "private/.diffctx/ignore", "secret.py\n");
    write(
        repo,
        "private/secret.py",
        "def hidden_name(x):\n    return x\n",
    );
    let cache = TempDir::new().unwrap();
    let open = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(repo, "Grep", "def convert"),
    );
    assert!(context_of(&open).contains("`convert`"), "{}", open.stdout);
    let cache = TempDir::new().unwrap();
    let withheld = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &search_payload(repo, "Grep", "def hidden_name"),
    );
    assert!(
        !withheld.stdout.contains("secret.py"),
        "{}",
        withheld.stdout
    );
}

/// An untracked directory whose entries do not fit the budget of the read is
/// left unread, and the review says so by name: a smaller answer is never a
/// clean one. With no session ledger to tell whose change it is, the hook's
/// note names every unread directory. (The budget is 5000 entries below the
/// top level.)
#[test]
fn an_untracked_directory_over_the_budget_is_named_as_unread() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    for n in 0..5_100 {
        write(repo, &format!("bulk/f{n}.txt"), "x\n");
    }
    let cache = TempDir::new().unwrap();
    let h = hook_with(
        repo,
        cache.path(),
        "posttooluse",
        &[],
        &payload_for("PostToolUse", repo, "git diff"),
    );
    let context = context_of(&h);
    assert!(context.contains("1 untracked director"), "{context}");
    assert!(context.contains("bulk"), "{context}");
    assert!(context.contains("shop/checkout.py::charge"), "{context}");
}

/// The hook's own note on an unread untracked directory is about the session's
/// change: a directory this session wrote in is named, one it wrote nothing in
/// is another session's pending work and left to the engine's coverage line.
#[test]
fn the_note_on_an_unread_directory_names_only_the_directories_this_session_wrote_in() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    for n in 0..5_100 {
        write(repo, &format!("bulk/f{n}.txt"), "x\n");
    }
    let dir = TempDir::new().unwrap();
    let pricing = repo.join("shop/pricing.py");

    let elsewhere = transcript(dir.path(), std::slice::from_ref(&pricing), &[]);
    let h = inspect_with_transcript(repo, "git diff", Some(&elsewhere));
    assert!(
        h.stdout.contains("shop/checkout.py::charge"),
        "{}",
        h.stdout
    );
    assert!(
        !h.stdout.contains("diffctx did not read"),
        "a directory this session wrote nothing in is no note of its own: {}",
        h.stdout
    );

    let wrote_in = transcript(dir.path(), &[pricing, repo.join("bulk/f0.txt")], &[]);
    let h = inspect_with_transcript(repo, "git diff", Some(&wrote_in));
    assert!(
        h.stdout
            .contains("diffctx did not read 1 untracked director"),
        "{}",
        h.stdout
    );
    assert!(h.stdout.contains("bulk"), "{}", h.stdout);
}

/// A `git` ahead of the real one on `PATH` that records each call's arguments
/// in the returned log, so a test can say which work a hook did.
#[cfg(unix)]
fn recording_git(dir: &Path) -> (std::ffi::OsString, std::path::PathBuf) {
    let real = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("locate git");
    let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
    let bin = dir.join("recording-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = dir.join("git-calls.log");
    let shim = bin.join("git");
    support::fake_git::install(
        &shim,
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nexec '{real}' \"$@\"\n",
            log.display()
        ),
    );
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    (std::env::join_paths(paths).unwrap(), log)
}

/// What a search hook did: its answer, the work phases it profiled and the
/// git calls it made. The search ran for real, so its output is the one the
/// hook is handed.
#[cfg(unix)]
struct Worked {
    hook: Hook,
    phases: String,
    git_calls: String,
}

#[cfg(unix)]
fn search_worked(repo: &Path, cache: &Path, session: &str, query: &str) -> Worked {
    let tools = TempDir::new().unwrap();
    let (path, log) = recording_git(tools.path());
    let profile = tools.path().join("profile.jsonl");
    let ran = scrubbed_sh(repo, query).output().unwrap();
    let mut payload: serde_json::Value =
        serde_json::from_str(&in_session(session, &search_payload(repo, "Bash", query))).unwrap();
    payload["tool_response"] =
        serde_json::json!({"stdout": String::from_utf8_lossy(&ran.stdout), "stderr": ""});
    let hook = hook_in_env(
        repo,
        cache,
        "posttooluse",
        &[],
        &[
            ("PATH", Path::new(&path)),
            ("DIFFCTX_PROFILE", profile.as_path()),
        ],
        &payload.to_string(),
    );
    Worked {
        hook,
        phases: std::fs::read_to_string(&profile).unwrap_or_default(),
        git_calls: std::fs::read_to_string(&log).unwrap_or_default(),
    }
}

/// `check-ignore` is the snapshot's admission of a whole working tree: a
/// search the hook settles from the names alone never asks for it.
#[cfg(unix)]
fn assert_no_analysis(worked: &Worked) {
    assert!(
        !worked.git_calls.contains("check-ignore")
            && !worked.phases.contains("hook.edited_definitions"),
        "the working tree was analysed:\n{}\n{}",
        worked.phases,
        worked.git_calls
    );
}

/// fj#203, fj#220, #740: a search is settled from the names alone, without
/// analysing the working tree, when no changed file could define what it
/// names, however much is pending: here a code change that never spells the
/// name, and a prose-only repository with a prose edit pending. Each analysis
/// the hook does run is kept for the same change.
#[cfg(unix)]
#[test]
fn a_search_no_pending_file_could_answer_analyses_nothing() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    write(repo, "notes/tasks.py", "# restock the shelf nightly\n");
    git(repo, &["add", "notes"]);
    git(repo, &["commit", "-q", "-m", "notes"]);
    let worked = search_worked(repo, cache.path(), "s1", "grep -n restock notes/tasks.py");
    assert_eq!(worked.hook.stdout, "");
    assert!(
        last_log_line(cache.path()).contains(" out-of-scope "),
        "{}",
        last_log_line(cache.path())
    );
    assert_no_analysis(&worked);

    let prose = TempDir::new().unwrap();
    let notes = prose.path();
    git(notes, &["init", "-q", "."]);
    git(notes, &["config", "user.email", "test@example.com"]);
    git(notes, &["config", "user.name", "diffctx tests"]);
    for n in 0..30 {
        write(notes, &format!("notes/p{n}.md"), "the budget decision\n");
    }
    commit_all(notes, "notes");
    write(
        notes,
        "notes/p3.md",
        "the budget decision\nand a new paragraph about the budget\n",
    );
    let cache = TempDir::new().unwrap();
    let worked = search_worked(notes, cache.path(), "s1", "git grep -n budget -- notes");
    assert_eq!(worked.hook.stdout, "");
    assert!(
        last_log_line(cache.path()).contains(" out-of-scope "),
        "{}",
        last_log_line(cache.path())
    );
    assert_no_analysis(&worked);
}

/// #740: the names a pending change edits are read once per change: a second
/// search of the same pending change, in another session, analyses nothing.
/// The search runs for real, so it is one every runner has (no `rg`).
#[cfg(unix)]
#[test]
fn the_names_a_pending_change_edits_are_read_once_per_change() {
    let tmp = repo_with_pending_change();
    let cache = TempDir::new().unwrap();
    let repo = tmp.path();
    let first = search_worked(repo, cache.path(), "s1", "grep -rn 'def total(' shop/");
    assert!(
        context_of(&first.hook).contains("shop/checkout.py::charge"),
        "{}",
        first.hook.stdout
    );
    assert!(
        first.phases.contains("hook.edited_definitions"),
        "{}",
        first.phases
    );
    let second = search_worked(repo, cache.path(), "s2", "grep -rn 'def total(' shop/");
    assert!(
        context_of(&second.hook).contains("shop/checkout.py::charge"),
        "{}",
        second.hook.stdout
    );
    assert!(
        !second.phases.contains("hook.edited_definitions"),
        "{}",
        second.phases
    );
}

/// #741: the answer cap is one per event. A call that commits in several work
/// trees gets the first range in full and each other as one line naming its
/// work tree, so the output does not grow with the number of work trees.
#[cfg(unix)]
#[test]
fn a_call_committing_in_several_work_trees_shares_one_answer_cap() {
    let tmp = repo_with_wide_change(40);
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "."]);
    let trees = TempDir::new().unwrap();
    let script = trees.path().join("wide.sh");
    std::fs::write(
        &script,
        "cd \"$1\" || exit 1\nfor f in pkg/m*.py; do n=$(basename $f .py | tr -d m)\n  printf \"def f$n(x):\\n    return x + 2\\n\" > $f\ndone\ngit commit -qam wide\n",
    )
    .unwrap();
    let mut command = Vec::new();
    for name in ["wt-one", "wt-two", "wt-three"] {
        git(
            repo,
            &[
                "worktree",
                "add",
                "-q",
                trees.path().join(name).to_str().unwrap(),
                "-b",
                name,
            ],
        );
        command.push(format!(
            "sh '{}' '{}'",
            script.display(),
            trees.path().join(name).display()
        ));
    }
    let output_of_call = |lines: &[String]| {
        let cache = TempDir::new().unwrap();
        context_of(&line_in("s1", repo, cache.path(), &[], &lines.join("; ")))
    };
    let one = output_of_call(&command[..1]);
    git(
        &trees.path().join("wt-one"),
        &["reset", "-q", "--hard", "HEAD~1"],
    );
    let three = output_of_call(&command);
    assert_eq!(
        three
            .matches("diffctx reviewed what this commit recorded")
            .count(),
        1,
        "{three}"
    );
    assert!(
        three.contains("wt-two") && three.contains("wt-three"),
        "{three}"
    );
    assert!(
        three.len() < one.len() + 3 * 400,
        "one tree {} chars, three trees {} chars:\n{three}",
        one.len(),
        three.len()
    );
}

/// fj#170, fj#194: a range of prose, or of files the ignore rules withhold,
/// has nothing for the engine to read: its answer is what the engine says of
/// it at once, and the run's deadline (here cut at its third poll) never
/// reaches it, so nothing is "partial".
#[test]
fn a_range_of_prose_or_withheld_files_is_answered_without_the_engine() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "--", "."]);
    write(repo, "deploy/server.key", "key v1\n");
    write(repo, "private/notes.md", "# notes v1\n");
    write(repo, ".diffctx/ignore", "private/\n");
    git(repo, &["add", "deploy", "private", ".diffctx"]);
    git(repo, &["commit", "-q", "-m", "seed"]);
    let cut = [("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", Path::new("3"))];
    let cache = TempDir::new().unwrap();
    write(repo, "README.md", "# shop\n\nA paragraph.\n");
    let prose = context_of(&line_in(
        "s1",
        repo,
        cache.path(),
        &cut,
        "git commit -qam prose",
    ));
    assert!(
        prose.contains("reaches nothing outside the diff"),
        "{prose}"
    );
    assert!(!prose.contains("partial"), "{prose}");
    write(repo, "private/notes.md", "# notes v2\n");
    let withheld = context_of(&line_in(
        "s1",
        repo,
        cache.path(),
        &cut,
        "git commit -qam private",
    ));
    assert!(
        withheld.contains("not analysed: 1 file(s) withheld by ignore rules"),
        "{withheld}"
    );
    assert!(
        !withheld.contains("partial") && !withheld.contains("notes.md"),
        "{withheld}"
    );
}

/// fj#218: a heading is never left over nothing but "and N more". The cap
/// sheds the files that name a changed script one by one, then the list's
/// count line, and where its fit stops decides what is left of the heading:
/// one caller's name is lengthened a few characters at a time to walk that
/// stop across the whole range, and at no length may the heading stand over
/// an overflow line alone. Some length must leave every item shed and the
/// count in the trailer, a caller listed (fj#342), or the walk proved nothing.
#[test]
fn a_heading_whose_items_the_cap_shed_carries_its_count() {
    let mut counted = 0;
    for pad in (0..48).step_by(4) {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path();
        git(repo, &["init", "-q", "."]);
        git(repo, &["config", "user.email", "test@example.com"]);
        git(repo, &["config", "user.name", "diffctx tests"]);
        for i in 0..12 {
            write(
                repo,
                &format!("pkg/m{i:02}.py"),
                &format!("def f{i:02}(x):\n    return x + 1\n"),
            );
            let long = if i == 0 {
                "q".repeat(pad)
            } else {
                String::new()
            };
            write(
                repo,
                &format!("app/use{i:02}.py"),
                &format!(
                    "from pkg.m{i:02} import f{i:02}\n\n\ndef run{long}{i:02}(x):\n    return f{i:02}(x)\n"
                ),
            );
        }
        write(repo, "scripts/deploy.sh", "#!/bin/sh\necho deploy 1\n");
        for k in 0..14 {
            write(
                repo,
                &format!(".github/workflows/w{k:02}.yml"),
                &format!(
                    "name: w{k}\non: push\njobs:\n  j:\n    runs-on: x\n    steps:\n      - run: sh scripts/deploy.sh\n"
                ),
            );
        }
        commit_all(repo, "initial");
        for i in 0..12 {
            write(
                repo,
                &format!("pkg/m{i:02}.py"),
                &format!("def f{i:02}(x):\n    return x + 2\n"),
            );
        }
        write(repo, "scripts/deploy.sh", "#!/bin/sh\necho deploy 2\n");
        let cache = TempDir::new().unwrap();
        let context = context_of(&run_line(repo, cache.path(), "git commit -qam change"));
        assert!(
            !context.contains(":\n  - and "),
            "pad {pad}: a heading over an overflow line alone\n{context}"
        );
        if context.contains("14 that name a changed path not listed to stay under") {
            counted += 1;
        }
    }
    assert!(counted > 0, "no length left the count in the trailer");
}

/// The hook's one wall-clock ceiling is set by the test, never by the clock:
/// past it (`0`) its git calls run out of time and a review says what it
/// could not do, in words; with a ceiling no run reaches, nothing changes.
#[test]
fn a_hook_past_its_ceiling_says_it_did_not_review() {
    let tmp = repo_with_pending_change();
    let repo = tmp.path();
    let past = [("DIFFCTX_TEST_HOOK_CEILING_SECS", Path::new("0"))];
    let cache = TempDir::new().unwrap();
    let command = "git commit -qam vat";
    let recorded = hook_in_env(
        repo,
        cache.path(),
        "pretooluse",
        &[],
        &[],
        &payload_in_session("s1", repo, command),
    );
    assert_eq!(recorded.stdout, "", "recording is not the call under test");
    sh(repo, &[], command);
    let after = in_session("s1", &payload_for("PostToolUse", repo, command));
    let past_ceiling = hook_in_env(repo, cache.path(), "posttooluse", &[], &past, &after);
    let context = context_of(&past_ceiling);
    assert!(
        context.contains("diffctx did not analyse this command: git did not answer in time"),
        "{context}"
    );
    let other = repo_with_pending_change();
    let repo = other.path();
    let cache = TempDir::new().unwrap();
    let far = [("DIFFCTX_TEST_HOOK_CEILING_SECS", Path::new("86400"))];
    let reviewed = context_of(&line_in(
        "s2",
        repo,
        cache.path(),
        &far,
        "git commit -qam vat",
    ));
    assert!(reviewed.contains("shop/checkout.py::charge"), "{reviewed}");
}

/// A test ceiling that is no number is the run's own error and is logged as
/// one, in silence: it never falls back to the shipped ceiling, and a ceiling
/// the test spent beforehand (`EXPIRED`) does not make it a number.
#[test]
fn a_test_ceiling_that_is_no_number_is_a_logged_error() {
    for (ceiling, spent) in [("soon", None), ("", None), ("soon", Some("1"))] {
        let tmp = repo_with_pending_change();
        let repo = tmp.path();
        let cache = TempDir::new().unwrap();
        let command = "git commit -qam vat";
        let first = hook_in_env(
            repo,
            cache.path(),
            "pretooluse",
            &[],
            &[],
            &payload_in_session("s1", repo, command),
        );
        assert_eq!(first.stdout, "", "recording is not the call under test");
        sh(repo, &[], command);
        let mut env = vec![("DIFFCTX_TEST_HOOK_CEILING_SECS", Path::new(ceiling))];
        if let Some(spent) = spent {
            env.push(("DIFFCTX_TEST_HOOK_CEILING_EXPIRED", Path::new(spent)));
        }
        let after = in_session("s1", &payload_for("PostToolUse", repo, command));
        let answered = hook_in_env(repo, cache.path(), "posttooluse", &[], &env, &after);
        assert_eq!(answered.stdout, "", "{ceiling:?}");
        assert!(
            last_log_line(cache.path()).contains(" error:test-ceiling "),
            "{ceiling:?}: {}",
            last_log_line(cache.path())
        );
    }
}

/// gh#508: an inspection a pathspec narrows is about what it showed, the
/// pending change under that path, never the rest of the checkout; from a
/// subdirectory the pathspec is that directory's.
#[test]
fn a_path_filtered_inspection_reviews_only_that_path() {
    for (cwd, command) in [
        ("", "git status --short -- dirA"),
        ("", "git diff -- dirA"),
        ("", "git diff dirA/"),
        ("dirA", "git status --short ."),
    ] {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path();
        support::init_repo(repo);
        let both = |n: u32| {
            for d in ["a", "b"] {
                write(
                    repo,
                    &format!("dir{}/{d}.py", d.to_uppercase()),
                    &format!("def {d}():\n    return {n}\n\n\ndef use_{d}():\n    return {d}()\n"),
                );
            }
        };
        both(1);
        commit_all(repo, "base");
        both(2);
        let cache = TempDir::new().unwrap();
        let context = context_of(&run_line(&repo.join(cwd), cache.path(), command));
        assert!(context.contains("dirA/a.py::a"), "{command}: {context}");
        assert!(!context.contains("dirB/"), "{command}: {context}");
    }
}

/// Commits `before`, then rewrites those files as `after` (the same sizes)
/// within the timestamp tick of the commit, git's racy-clean case on any
/// coarse-clock filesystem: each file carries its committed mtime and the
/// index is no newer, so git reads those entries by content. ctime cannot be
/// set; the repository does not trust it, and a rewrite within one tick leaves
/// it equal anyway.
fn rewrite_within_the_commits_tick(repo: &Path, before: &[(&str, &str)], after: &[(&str, &str)]) {
    let tick = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let stamp = |rel: &str| {
        std::fs::File::options()
            .write(true)
            .open(repo.join(rel))
            .unwrap()
            .set_modified(tick)
            .unwrap();
    };
    for (rel, content) in before {
        write(repo, rel, content);
        stamp(rel);
    }
    commit_all(repo, "base");
    for (rel, content) in after {
        write(repo, rel, content);
        stamp(rel);
    }
    stamp(".git/index");
}

/// The rewrite of `a_path_filtered_inspection_reviews_only_that_path`, forced
/// into the tick instead of left to the clock: git reads the index by its own
/// mtime, so a review that works on a copy of it must too.
#[test]
fn a_same_size_rewrite_within_the_commits_tick_is_still_reviewed() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    support::init_repo(repo);
    git(repo, &["config", "core.trustctime", "false"]);
    let source = |d: &str, n: u32| {
        format!("def {d}():\n    return {n}\n\n\ndef use_{d}():\n    return {d}()\n")
    };
    rewrite_within_the_commits_tick(
        repo,
        &[
            ("dirA/a.py", &source("a", 1)),
            ("dirB/b.py", &source("b", 1)),
        ],
        &[
            ("dirA/a.py", &source("a", 2)),
            ("dirB/b.py", &source("b", 2)),
        ],
    );
    let cache = TempDir::new().unwrap();
    let context = context_of(&run_line(repo, cache.path(), "git diff -- dirA"));
    assert!(context.contains("dirA/a.py::a"), "{context}");
    assert!(!context.contains("dirB/"), "{context}");
}

/// fj#127: a reminder repeats what the review it points at asked to check.
/// A review that found no caller never gets "those callers still apply";
/// one that asked for nothing is pointed at in one line.
#[test]
fn a_reminder_names_no_callers_a_review_did_not_find() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    support::init_repo(repo);
    write(repo, "a.py", "def lonely(x):\n    return x + 1\n");
    write(repo, ".env", "A=1\n");
    write(
        repo,
        "Cargo.toml",
        "[package]\nname = \"k\"\nversion = \"0.1.0\"\n",
    );
    write(repo, "src/lib.rs", "pub mod m;\n");
    write(repo, "src/m.rs", "pub fn f(x: u32) -> u32 {\n    x\n}\n");
    commit_all(repo, "base");
    let cache = TempDir::new().unwrap();
    write(repo, "a.py", "def lonely(x):\n    return x + 2\n");
    write(repo, ".env", "A=2\n");
    let shown = context_of(&run_line(repo, cache.path(), "git diff"));
    assert!(
        shown.contains("no caller found outside the diff"),
        "{shown}"
    );
    let context = context_of(&run_line(repo, cache.path(), "git commit -qam lonely"));
    assert!(
        context.starts_with("diffctx: this command recorded a change whose impact was shown"),
        "{context}"
    );
    assert!(!context.contains("callers"), "{context}");
    assert!(!context.contains("confirm"), "{context}");
    assert_eq!(context.lines().count(), 1, "{context}");
    write(
        repo,
        "src/m.rs",
        "pub fn f(x: u32, y: u32) -> u32 {\n    x + y\n}\n",
    );
    let shown = context_of(&run_line(repo, cache.path(), "git diff"));
    assert!(shown.contains("public_api src/m.rs::f"), "{shown}");
    let context = context_of(&run_line(repo, cache.path(), "git commit -qam f"));
    assert!(!context.contains("callers"), "{context}");
    assert!(context.contains("the changed contract(s)"), "{context}");
}

/// fj#219: the cap keeps the first contract of the section it prints;
/// shedding them all left "Contracts changed:" over a count naming none.
/// Sixteen changed signatures, each with its caller, outgrow the cap until
/// definitions are omitted too.
#[test]
fn the_cap_keeps_one_changed_contract_named() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path();
    support::init_repo(repo);
    write(
        repo,
        "Cargo.toml",
        "[package]\nname = \"k\"\nversion = \"0.1.0\"\n",
    );
    let mut lib = String::new();
    for i in 0..16 {
        lib = format!("{lib}pub mod m{i};\npub mod use{i};\n");
        write(
            repo,
            &format!("src/m{i}.rs"),
            &format!("pub fn f{i}(x: u32) -> u32 {{\n    x\n}}\n"),
        );
        write(
            repo,
            &format!("src/use{i}.rs"),
            &format!("pub fn run{i}(x: u32) -> u32 {{\n    crate::m{i}::f{i}(x)\n}}\n"),
        );
    }
    write(repo, "src/lib.rs", &lib);
    commit_all(repo, "initial");
    for i in 0..16 {
        write(
            repo,
            &format!("src/m{i}.rs"),
            &format!("pub fn f{i}(x: u32, y: u32) -> u32 {{\n    x + y\n}}\n"),
        );
    }
    let cache = TempDir::new().unwrap();
    let context = context_of(&run_line(repo, cache.path(), "git diff"));
    assert!(
        context.contains("changed definition(s) omitted"),
        "the fixture no longer outgrows the cap\n{context}"
    );
    assert!(
        !context.contains("Contracts changed: "),
        "a contracts heading over a count alone\n{context}"
    );
    assert!(
        context.contains("Contracts changed:\n  - public_api "),
        "{context}"
    );
}
