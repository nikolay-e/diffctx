// A config file that calls a definition is a caller its cell owns, so a test
// that only shares the file's name is no static test link to it. Run on a real
// git repository through the binary.

use std::path::Path;

use serde_json::Value;

mod support;
use support::{diffctx, repo};

fn symbol(repo: &Path, query: &str) -> Value {
    let out = diffctx()
        .current_dir(repo)
        .args(["--symbol", query, "-q", "--unfold", "-f", "json"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{query}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json")
}

/// `inc.yaml` includes the named template; `test_inc.py` is named for `inc` and
/// asserts nothing of the template. The chart cell owns `inc.yaml` through its
/// `include` binding, so the shared name is not read as a test of the caller: it
/// stays without a static test link.
#[test]
fn a_chart_file_that_includes_a_template_stays_untested_when_a_test_names_the_file() {
    let tmp = repo(
        &[
            (
                "chart/Chart.yaml",
                "apiVersion: v2\nname: web\nversion: 0.1.0\n",
            ),
            ("chart/values.yaml", "image: nginx\n"),
            (
                "chart/templates/_helpers.tpl",
                "{{- define \"web.img\" -}}{{ .Values.image }}{{- end -}}\n",
            ),
            (
                "chart/templates/inc.yaml",
                "x: {{ include \"web.img\" . }}\n",
            ),
            ("tests/test_inc.py", "def test_inc():\n    assert True\n"),
        ],
        &[],
    );
    let doc = symbol(tmp.path(), "web.img");
    let row = &doc["definitions"][0]["rows"][0];
    assert_eq!(row["path"], "chart/templates/inc.yaml", "{doc:#}");
    assert_eq!(row["guard"]["state"], "none", "{doc:#}");
    assert_eq!(doc["summary"]["untested_callers"], 1, "{doc:#}");
}
