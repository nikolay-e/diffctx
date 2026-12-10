// A changed lock file is listed and counted whatever moved in it, and the
// answer claims no dependency bump it did not check (#495, #593). These run
// the binary on a real git repository, the way the hook does.

mod support;
use support::{diffctx_unclocked, repo};

const LOCK: &str = r#"version = 1

[[package]]
name = "shared"
version = "0"
source = { editable = "../../shared" }
"#;

const REGISTRY_LOCK: &str = r#"version = 1

[[package]]
name = "requests"
version = "2.0.0"
source = { registry = "https://pypi.org/simple" }
"#;

fn lock_change_is_listed(before: &str, after: &str) {
    let code = ("app.py", "def f():\n    return 1\n");
    let tmp = repo(&[code, ("uv.lock", before)], &[("uv.lock", after)]);
    let run = |format: &[&str]| {
        let out = diffctx_unclocked()
            .current_dir(tmp.path())
            .args(["--diff", "HEAD~1..HEAD", "--mode", "impact"])
            .args(format)
            .output()
            .expect("run diffctx");
        assert!(
            out.status.success(),
            "impact failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("utf-8 answer")
    };
    let doc: serde_json::Value = serde_json::from_str(&run(&["-q"])).expect("impact JSON");
    assert_eq!(
        doc["inventory"]["lockfiles"]["items"],
        serde_json::json!(["uv.lock"])
    );
    let text = run(&["-f", "md"]);
    assert!(!text.contains("No changes to analyse"), "{text}");
    assert!(text.contains("uv.lock"), "{text}");
}

#[test]
fn a_lock_whose_only_change_is_a_local_path_is_listed() {
    lock_change_is_listed(LOCK, &LOCK.replace("../../shared", "../shared"));
}

#[test]
fn a_registry_version_bump_is_listed() {
    lock_change_is_listed(REGISTRY_LOCK, &REGISTRY_LOCK.replace("2.0.0", "2.1.0"));
}
