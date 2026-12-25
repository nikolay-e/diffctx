// `--diff staged` (#354): the index captured once as a tree is the whole
// current side of the run — the changed files, the callers, their imports,
// the stale-reference search. The working tree is never read in its place,
// so every case here makes the disk say something different from the index.

use std::path::Path;
use std::process::Output;

use tempfile::TempDir;

mod support;
use diffctx_snapshot::snapshot::git_command;
use support::{diffctx, write};

fn git_out(repo: &Path, args: &[&str]) -> Output {
    git_command(repo).args(args).output().expect("run git")
}

fn git(repo: &Path, args: &[&str]) {
    let out = git_out(repo, args);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_repo(repo: &Path, extra: &[&str]) {
    let mut args = vec!["init", "-q"];
    args.extend(extra);
    args.push(".");
    git(repo, &args);
    git(repo, &["config", "user.email", "test@example.com"]);
    git(repo, &["config", "user.name", "diffctx tests"]);
}

fn run(repo: &Path, args: &[&str]) -> Output {
    diffctx()
        .current_dir(repo)
        .env("DIFFCTX_NO_MARKER", "1")
        .args(args)
        .output()
        .expect("run diffctx")
}

fn impact(repo: &Path, range: &str) -> serde_json::Value {
    let out = run(
        repo,
        &[
            &format!("--diff={range}"),
            "--mode",
            "impact",
            "-q",
            "-f",
            "json",
        ],
    );
    assert!(
        out.status.success(),
        "impact failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("impact JSON")
}

fn markdown(repo: &Path, range: &str) -> String {
    let out = run(
        repo,
        &[
            &format!("--diff={range}"),
            "--mode",
            "impact",
            "-q",
            "-f",
            "md",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8")
}

fn callers(doc: &serde_json::Value, symbol: &str) -> Vec<String> {
    let mut found: Vec<String> = doc["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["symbol"] == symbol)
        .flat_map(|c| c["rows"].as_array().cloned().unwrap_or_default())
        .map(|c| {
            format!(
                "{}::{}",
                c["path"].as_str().unwrap_or(""),
                c["symbol"].as_str().unwrap_or("")
            )
        })
        .collect();
    found.sort();
    found
}

fn changed_symbols(doc: &serde_json::Value) -> Vec<String> {
    let mut found: Vec<String> = doc["definitions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["symbol"].as_str().map(str::to_string))
        .collect();
    found.sort();
    found
}

/// `shop/pricing.py::total` and `tax`; `shop/checkout.py::charge` calls
/// `total`, `shop/billing.py::invoice` calls `tax`.
fn shop() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo, &[]);
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return sum(items)\n\n\ndef tax(amount):\n    return amount * 0.19\n",
    );
    write(
        repo,
        "shop/checkout.py",
        "from shop.pricing import total\n\n\ndef charge(cart):\n    return total(cart)\n",
    );
    write(
        repo,
        "shop/billing.py",
        "from shop.pricing import tax\n\n\ndef invoice(amount):\n    return tax(amount)\n",
    );
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "initial"]);
    tmp
}

const TOTAL_CHANGED: &str = "def total(items):\n    return sum(items) * 2\n\n\ndef tax(amount):\n    return amount * 0.19\n";

#[test]
fn an_unstaged_file_is_not_part_of_the_staged_change() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "shop/pricing.py"]);
    write(
        repo,
        "shop/report.py",
        "from shop.pricing import total\n\n\ndef summarize(rows):\n    return total(rows)\n",
    );
    let doc = impact(repo, "staged");
    assert_eq!(
        doc["inventory"]["changed"]["items"],
        serde_json::json!(["shop/pricing.py"])
    );
    assert_eq!(callers(&doc, "total"), vec!["shop/checkout.py::charge"]);
}

#[test]
fn only_the_staged_half_of_a_file_is_the_change() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "shop/pricing.py"]);
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return sum(items) * 2\n\n\ndef tax(amount):\n    return amount * 0.25\n",
    );
    let doc = impact(repo, "staged");
    assert_eq!(changed_symbols(&doc), vec!["total"], "{doc}");
    let disk = impact(repo, "HEAD");
    assert!(
        changed_symbols(&disk).contains(&"tax".to_string()),
        "the working tree does change tax: {disk}"
    );
}

#[test]
fn an_unchanged_caller_is_read_from_the_index_not_the_disk() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "shop/pricing.py"]);
    write(
        repo,
        "shop/checkout.py",
        "def charge(cart):\n    return sum(cart)\n",
    );
    let tree = String::from_utf8(git_out(repo, &["write-tree"]).stdout).unwrap();
    for range in [format!("HEAD..{}", tree.trim()), "staged".to_string()] {
        let doc = impact(repo, &range);
        assert_eq!(
            callers(&doc, "total"),
            vec!["shop/checkout.py::charge"],
            "{range}: the index still calls total; the disk's edit is not staged: {doc}"
        );
    }
}

#[test]
fn the_index_imports_decide_the_binding_not_the_disk() {
    let tmp = shop();
    let repo = tmp.path();
    write(
        repo,
        "shop/legacy.py",
        "def total(rows):\n    return len(rows)\n",
    );
    write(
        repo,
        "shop/refund.py",
        "from shop.pricing import total\n\n\ndef refund(cart):\n    return -total(cart)\n",
    );
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "refunds"]);
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "shop/pricing.py"]);
    write(
        repo,
        "shop/refund.py",
        "from shop.legacy import total\n\n\ndef refund(cart):\n    return -total(cart)\n",
    );
    let staged = impact(repo, "staged");
    assert_eq!(
        callers(&staged, "total"),
        ["shop/checkout.py::charge", "shop/refund.py::refund"],
        "the index's refund.py imports shop.pricing: {staged}"
    );
    let disk = impact(repo, "HEAD");
    assert_eq!(
        callers(&disk, "total"),
        ["shop/checkout.py::charge"],
        "the working tree's refund.py imports shop.legacy: {disk}"
    );
}

#[test]
fn staged_deletes_and_renames_are_what_stale_references_search() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "Dockerfile", "COPY shop/billing.py /app/\n");
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "docker"]);
    git(repo, &["rm", "-q", "shop/billing.py"]);
    write(repo, "Dockerfile", "COPY shop/ /app/\n");
    let doc = impact(repo, "staged");
    assert_eq!(
        doc["inventory"]["deleted"]["items"],
        serde_json::json!(["shop/billing.py"])
    );
    let stale: Vec<(&str, u64, &str)> = doc["stale"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["path"].as_str().unwrap(),
                s["line"].as_u64().unwrap(),
                s["target"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        stale,
        [("Dockerfile", 1, "shop/billing.py")],
        "the index's Dockerfile still names the deleted file; the disk's does not: {doc}"
    );
}

#[test]
fn the_first_commit_is_reviewed_against_the_empty_tree() {
    for format in [None, Some("sha256")] {
        let tmp = TempDir::new().expect("tempdir");
        let repo = tmp.path();
        let extra: Vec<String> = format
            .map(|f| vec![format!("--object-format={f}")])
            .unwrap_or_default();
        let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
        init_repo(repo, &extra);
        write(repo, "lib.py", "def area(r):\n    return 3.14 * r * r\n");
        write(
            repo,
            "app.py",
            "from lib import area\n\n\ndef main():\n    return area(2)\n",
        );
        git(repo, &["add", "-A"]);
        let doc = impact(repo, "staged");
        assert_eq!(
            doc["inventory"]["changed"]["items"],
            serde_json::json!(["app.py", "lib.py"]),
            "{format:?}: {doc}"
        );
        assert!(
            markdown(repo, "staged").starts_with("diffctx impact for staged changes (index tree "),
            "{format:?}"
        );
    }
}

#[test]
fn an_empty_index_diff_is_an_empty_change_set() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    // Nothing staged leaves nothing to analyse: the answer is written, the exit is 4.
    let ask = |format: &str| {
        run(
            repo,
            &["--diff=staged", "--mode", "impact", "-q", "-f", format],
        )
    };
    let (json, md) = (ask("json"), ask("md"));
    assert_eq!(json.status.code(), Some(4));
    assert_eq!(md.status.code(), Some(4));
    let doc: serde_json::Value = serde_json::from_slice(&json.stdout).expect("impact JSON");
    assert!(doc["inventory"]["changed"].is_null(), "{doc}");
    assert_eq!(doc["empty"], true);
    let text = String::from_utf8(md.stdout).expect("utf8");
    assert!(text.contains("No changes to analyse."), "{text}");
    assert!(!text.contains("No resolved static callers"), "{text}");
}

/// Nothing staged is an empty pack whose hint names a command git accepts;
/// `git diff --stat staged` is not one (#409).
#[test]
fn an_empty_staged_pack_points_at_the_index() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    for args in [
        &[".", "--diff", "staged"][..],
        &[".", "--diff=--cached"][..],
        &[".", "--diff", "staged", "--mode", "locate"][..],
    ] {
        let out = run(repo, args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(4), "{args:?}: {stderr}");
        assert!(
            stderr.contains("git diff --cached --stat"),
            "{args:?}: {stderr}"
        );
    }
}

/// `write-tree` on the real index takes its lock; a `git add` running
/// beside the review used to fail it as "unmerged entries?".
#[test]
fn a_held_index_lock_does_not_stop_the_staged_review() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "shop/pricing.py"]);
    let lock = repo.join(".git/index.lock");
    std::fs::write(&lock, b"").expect("lock");
    let doc = impact(repo, "staged");
    assert!(lock.exists(), "the review never touches the lock");
    assert_eq!(callers(&doc, "total"), vec!["shop/checkout.py::charge"]);
}

#[test]
fn an_unmerged_index_is_an_error_not_the_working_tree() {
    let tmp = shop();
    let repo = tmp.path();
    git(repo, &["checkout", "-q", "-b", "other"]);
    write(repo, "shop/pricing.py", "def total(items):\n    return 1\n");
    git(repo, &["commit", "-qam", "other"]);
    git(repo, &["checkout", "-q", "-"]);
    write(repo, "shop/pricing.py", "def total(items):\n    return 2\n");
    git(repo, &["commit", "-qam", "main"]);
    let merge = git_out(repo, &["merge", "-q", "other"]);
    assert!(!merge.status.success(), "the fixture needs a conflict");
    let out = run(repo, &["--diff", "staged", "--mode", "impact", "-q"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unmerged"), "{err}");
    assert_eq!(out.stdout, [] as [u8; 0]);
}

#[test]
fn the_snapshot_identity_is_the_index_tree_and_every_spelling_agrees() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "shop/pricing.py"]);
    let tree = String::from_utf8(git_out(repo, &["write-tree"]).stdout)
        .unwrap()
        .trim()
        .to_string();
    let staged = impact(repo, "staged");
    assert_eq!(staged["range"]["index_tree"], tree.as_str());
    let cached = impact(repo, "--cached");
    let hook_form = impact(repo, &format!("HEAD..{tree}"));
    for other in [&cached, &hook_form] {
        assert_eq!(other["range"]["index_tree"], staged["range"]["index_tree"]);
        assert_eq!(other["definitions"], staged["definitions"]);
    }
    let text = markdown(repo, "staged");
    assert!(
        text.starts_with(&format!(
            "diffctx impact for staged changes (index tree {}",
            &tree[..10]
        )),
        "{text}"
    );
}

#[test]
fn a_caller_deleted_only_on_disk_is_still_a_caller_of_the_snapshot() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "shop/pricing.py"]);
    std::fs::remove_file(repo.join("shop/checkout.py")).unwrap();
    let tree = String::from_utf8(git_out(repo, &["write-tree"]).stdout).unwrap();
    for range in [format!("HEAD..{}", tree.trim()), "staged".to_string()] {
        let doc = impact(repo, &range);
        assert_eq!(
            callers(&doc, "total"),
            vec!["shop/checkout.py::charge"],
            "{range}: the index holds checkout.py whatever the disk lost: {doc}"
        );
    }
}

fn json_of(repo: &Path, args: &[&str]) -> serde_json::Value {
    let out = run(repo, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON")
}

/// #409: every mode that takes `staged` reads the index, not the disk: an
/// edit made after the add is neither a changed file nor fragment content.
#[test]
fn every_mode_reads_the_staged_change_from_the_index() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "shop/pricing.py"]);
    write(
        repo,
        "shop/pricing.py",
        &TOTAL_CHANGED.replace("* 2", "* 3"),
    );
    write(
        repo,
        "shop/report.py",
        "def summarize(rows):\n    return rows\n",
    );
    for mode in [&["--mode", "pack"][..], &["--full"], &["--mode", "locate"]] {
        let mut args = vec![".", "--diff", "staged", "-q", "-f", "json"];
        args.extend_from_slice(mode);
        let doc = json_of(repo, &args);
        assert_eq!(
            doc["inventory"]["changed"]["items"],
            serde_json::json!(["shop/pricing.py"]),
            "{mode:?}: {doc}"
        );
        let text = doc.to_string();
        assert!(!text.contains("* 3"), "{mode:?} read the disk: {text}");
        if mode != ["--mode", "locate"] {
            assert!(text.contains("* 2"), "{mode:?}: {text}");
        }
    }
}

/// #409: a staged rename and a staged mode change are changes of the
/// index in every mode, and the renamed-away path is no changed file.
#[cfg(unix)]
#[test]
fn a_staged_rename_and_mode_change_are_read_in_every_mode() {
    let tmp = shop();
    let repo = tmp.path();
    git(repo, &["mv", "shop/billing.py", "shop/invoicing.py"]);
    git(repo, &["update-index", "--chmod=+x", "shop/checkout.py"]);
    for mode in [&["--mode", "pack"][..], &["--full"], &["--mode", "locate"]] {
        let mut args = vec![".", "--diff", "staged", "-q", "-f", "json"];
        args.extend_from_slice(mode);
        let doc = json_of(repo, &args);
        assert_eq!(
            doc["inventory"]["changed"]["items"],
            serde_json::json!(["shop/checkout.py", "shop/invoicing.py"]),
            "{mode:?}: {doc}"
        );
    }
}

/// #409: `--full A..B` shows what `B` holds; a file `B` deleted or renamed
/// away is no changed content, its old body read from `A` was.
#[test]
fn full_over_a_range_never_shows_a_deleted_or_renamed_away_body() {
    let tmp = shop();
    let repo = tmp.path();
    git(repo, &["rm", "-q", "shop/billing.py"]);
    git(repo, &["mv", "shop/checkout.py", "shop/payment.py"]);
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    git(repo, &["add", "-A"]);
    git(
        repo,
        &["commit", "-q", "-m", "drop billing, rename checkout"],
    );
    let doc = json_of(
        repo,
        &[".", "--diff", "HEAD~1..HEAD", "--full", "-q", "-f", "json"],
    );
    let text = doc.to_string();
    assert!(!text.contains("def invoice"), "deleted body shown: {text}");
    let mut paths: Vec<&str> = doc["fragments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["path"].as_str())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    assert_eq!(paths, ["shop/payment.py", "shop/pricing.py"], "{doc}");
}

/// #463: a tree its caller built (the hook's edited set) is named as the
/// tree it is, not as the staged changes; prose beside the migrations is no
/// schema contract.
#[test]
fn a_built_tree_is_no_staged_change_and_migration_prose_no_schema() {
    let tmp = shop();
    let repo = tmp.path();
    write(repo, "shop/pricing.py", TOTAL_CHANGED);
    write(
        repo,
        "db/migration/PLAN.md",
        "| step | table |\n| 1 | users |\n",
    );
    write(
        repo,
        "db/migration/V2__users.sql",
        "ALTER TABLE users ADD x int;\n",
    );
    git(repo, &["add", "-A"]);
    let tree = String::from_utf8(git_out(repo, &["write-tree"]).stdout).unwrap();
    git(repo, &["reset", "-q"]);
    let text = markdown(repo, &format!("HEAD..{}", tree.trim()));
    assert!(
        text.starts_with(&format!(
            "diffctx impact for the snapshot tree {}",
            &tree[..10]
        )),
        "{text}"
    );
    let doc = impact(repo, &format!("HEAD..{}", tree.trim()));
    assert_eq!(
        doc["contracts"]["items"],
        serde_json::json!([{"path": "db/migration/V2__users.sql", "kind": "schema"}]),
        "{doc}"
    );
}
