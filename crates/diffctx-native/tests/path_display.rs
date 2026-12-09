//! A path git lets hold a line break or another control character is one line of
//! Markdown and text output, escaped; the JSON path stays the raw bytes (fj#414).

mod support;
use support::{commit_all, diffctx_unclocked, init_repo, write};
use tempfile::TempDir;

const CALLER: &str = "shop/we\nird.py";
const CHANGED: &str = "shop/ch\u{1}anged\nname.py";

fn repo() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    init_repo(repo);
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return sum(i.price for i in items)\n",
    );
    write(
        repo,
        CALLER,
        "from shop.pricing import total\n\n\ndef summarize(orders):\n    return [total(o.items) for o in orders]\n",
    );
    write(repo, CHANGED, "VALUE = 1\n");
    commit_all(repo, "initial");
    write(
        repo,
        "shop/pricing.py",
        "def total(items):\n    return round(sum(i.price for i in items) * 1.19, 2)\n",
    );
    write(repo, CHANGED, "VALUE = 2\n");
    commit_all(repo, "change");
    tmp
}

fn run(repo: &TempDir, mode: &str, format: &str) -> String {
    let out = diffctx_unclocked()
        .current_dir(repo.path())
        .args(["--diff", "HEAD~1..HEAD", "--mode", mode, "-q", "-f", format])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{mode} {format}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8")
}

fn assert_one_line_per_path(text: &str, escaped: &str, tail: &str, what: &str) {
    assert!(text.contains(escaped), "{what}: no `{escaped}` in\n{text}");
    assert!(
        !text.lines().any(|line| line.starts_with(tail)),
        "{what}: a path broke its line at `{tail}` in\n{text}"
    );
    assert!(!text.contains('\u{1}'), "{what}: a raw control character");
}

#[test]
fn a_changed_path_with_control_characters_stays_on_its_line() {
    let tmp = repo();
    for format in ["md", "txt"] {
        let text = run(&tmp, "pack", format);
        assert_one_line_per_path(&text, "shop/ch\\x01anged\\nname.py", "name.py", format);
    }
}

#[test]
fn a_caller_path_with_a_line_break_stays_on_its_line() {
    let tmp = repo();
    for format in ["md", "txt"] {
        let text = run(&tmp, "impact", format);
        assert_one_line_per_path(&text, "shop/we\\nird.py", "ird.py", format);
    }
}

#[test]
fn the_json_path_is_the_raw_path() {
    let tmp = repo();
    let doc: serde_json::Value =
        serde_json::from_str(&run(&tmp, "impact", "json")).expect("impact JSON");
    let paths: Vec<&str> = doc["definitions"]
        .as_array()
        .expect("definitions")
        .iter()
        .flat_map(|d| d["rows"].as_array().into_iter().flatten())
        .filter_map(|r| r["path"].as_str())
        .collect();
    assert!(paths.contains(&CALLER), "{paths:?}");
}
