//! A file the key search could not read says so; only a file over the cap is "too large".

mod support;

use serde_json::{Value, json};
use support::{diffctx_unclocked, repo};

fn unanalysed_beside_a_changed_key(name: &str, content: &str) -> Value {
    let tmp = repo(
        &[
            ("settings.yaml", "API_URL: http://a\n"),
            ("app.py", "import os\n\nURL = os.environ[\"API_URL\"]\n"),
            (name, content),
        ],
        &[("settings.yaml", "API_URL: http://b\n")],
    );
    let out = diffctx_unclocked()
        .current_dir(tmp.path())
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-q"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).expect("impact JSON");
    doc["coverage"]["unanalysed"]["items"].clone()
}

#[test]
fn a_file_holding_a_nul_byte_is_unreadable_not_too_large() {
    assert_eq!(
        unanalysed_beside_a_changed_key("binary_reader.py", "API_URL = 1\n\0\n"),
        json!([{"path": "binary_reader.py", "language": "python", "reason": "unreadable"}])
    );
}

#[test]
fn a_file_over_the_cap_of_an_ungrouped_file_is_too_large() {
    let over = format!("{}\nAPI_URL\n", "x".repeat(1_100_000));
    assert_eq!(
        unanalysed_beside_a_changed_key("over.jsonnet", &over),
        json!([{"path": "over.jsonnet", "reason": "too_large"}])
    );
}
