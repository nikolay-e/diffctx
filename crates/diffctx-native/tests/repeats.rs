use serde_json::{Value, json};

mod support;
use support::{diffctx, repo};

// Long enough that the changed line lands in a nameless chunk of the function.
fn total(name: &str, step: &str) -> String {
    let body: String = (0..20)
        .map(|i| {
            let add = if i == 11 {
                step.to_string()
            } else {
                i.to_string()
            };
            format!("        if row > {i}:\n            total += {add}\n")
        })
        .collect();
    format!("def {name}(rows):\n    total = 0\n    for row in rows:\n{body}    return total\n")
}

fn view(module: &str) -> String {
    format!(
        "from totals.{module} import {module}_total\n\n\ndef {module}_report(rows):\n    return str({module}_total(rows))\n"
    )
}

#[test]
fn chunks_of_equal_size_and_names_of_one_script_each_keep_their_own_callers() {
    let alpha = total("alpha_total", "11");
    let beta = total("beta_total", "11");
    let script = "#!/bin/sh\npython - <<'EOF'\nfrom totals.alpha import alpha_total\nfrom totals.beta import beta_total\nprint(alpha_total([1]), beta_total([2]))\nEOF\n";
    let only_a_string =
        "#!/bin/sh\npython -c 'print(\"alpha_total and beta_total run nightly\")'\n";
    let dir = repo(
        &[
            ("totals/__init__.py", ""),
            ("totals/alpha.py", &alpha),
            ("totals/beta.py", &beta),
            ("totals/alpha_view.py", &view("alpha")),
            ("totals/beta_view.py", &view("beta")),
            ("scripts/report.sh", script),
            ("scripts/note.sh", only_a_string),
        ],
        &[
            ("totals/alpha.py", &total("alpha_total", "110")),
            ("totals/beta.py", &total("beta_total", "110")),
        ],
    );

    let out = diffctx()
        .arg(dir.path())
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-q"])
        .args(["-f", "json"])
        .output()
        .expect("diffctx runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let answer: Value = serde_json::from_slice(&out.stdout).expect("a JSON answer");

    let read: Vec<Value> = answer["definitions"]
        .as_array()
        .expect("definitions")
        .iter()
        .map(|d| {
            let callers: Vec<Value> = d["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .map(|r| json!([r["path"], r["symbol"]]))
                .collect();
            json!({
                "definition": [d["path"], d["symbol"]],
                "callers": callers,
                "missed_in": d["missed_in"],
            })
        })
        .collect();
    let expected: Vec<Value> = ["alpha", "beta"]
        .iter()
        .map(|n| {
            json!({
                "definition": [format!("totals/{n}.py"), format!("{n}_total")],
                "callers": [[format!("totals/{n}_view.py"), format!("{n}_report")]],
                "missed_in": [{
                    "path": "scripts/report.sh",
                    "language": "bash",
                    "reason": "embedded_code",
                    "lines": [2],
                }],
            })
        })
        .collect();
    assert_eq!(read, expected, "{answer}");
}
