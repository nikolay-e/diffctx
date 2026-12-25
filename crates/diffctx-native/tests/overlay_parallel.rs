//! Changed files are read side by side, a wave at a time, and the declarations of
//! many files are parsed side by side: the answer is the one a single thread
//! gives, past the first wave too.

mod snapshot_fixture;

use std::process::Command;

use serde_json::Value;
use snapshot_fixture::Repo;
use tempfile::TempDir;

/// Every other module changes in four languages: more files than one wave.
const MODULES: usize = 34;

/// Past the last read of any run, so it strikes nothing and only keeps the reads
/// on one thread.
const UNSTRUCK_FAULT: (&str, &str) = ("DIFFCTX_TEST_READ_FAULT", "1000000000");
const ONE_WORKER: (&str, &str) = ("RAYON_NUM_THREADS", "1");

fn write_module(repo: &Repo, i: usize, wide: bool) {
    let (py, ts, typed, sum) = if wide {
        ("a, b", "a: number, b: number", "int a, int b", "a + b")
    } else {
        ("a", "a: number", "int a", "a")
    };
    let go = if wide { "a int, b int" } else { "a int" };
    repo.write(
        &format!("py/m{i}.py"),
        &format!("LIMIT = {i}\n\n\ndef py_f{i}({py}):\n    return {sum}\n"),
    );
    repo.write(
        &format!("ts/m{i}.ts"),
        &format!("export function ts_f{i}({ts}) {{\n  return {sum};\n}}\n"),
    );
    repo.write(
        &format!("java/app/M{i}.java"),
        &format!(
            "package app;\n\npublic class M{i} {{\n    public static int jf{i}({typed}) {{\n        return {sum};\n    }}\n}}\n"
        ),
    );
    repo.write(
        &format!("go/m{i}.go"),
        &format!("package m\n\nfunc GoF{i}({go}) int {{\n\treturn {sum}\n}}\n"),
    );
}

fn write_callers(repo: &Repo, i: usize) {
    repo.write(
        &format!("py/u{i}.py"),
        &format!("from py.m{i} import py_f{i}\n\n\ndef use_{i}():\n    return py_f{i}(1)\n"),
    );
    repo.write(
        &format!("ts/u{i}.ts"),
        &format!(
            "import {{ ts_f{i} }} from \"./m{i}\";\n\nexport function use{i}() {{\n  return ts_f{i}(1);\n}}\n"
        ),
    );
    repo.write(
        &format!("java/app/U{i}.java"),
        &format!(
            "package app;\n\npublic class U{i} {{\n    int use() {{\n        return M{i}.jf{i}(1);\n    }}\n}}\n"
        ),
    );
    repo.write(
        &format!("go/u{i}.go"),
        &format!("package m\n\nfunc Use{i}() int {{\n\treturn GoF{i}(1)\n}}\n"),
    );
    repo.write(&format!("js/m{i}.js"), &format!("self.LIMIT = {i};\n"));
}

/// The last commit changes half of the modules, removes one file, renames one
/// and adds one.
fn many_languages() -> Repo {
    let repo = Repo::init();
    repo.write("go/go.mod", "module example.com/m\n\ngo 1.22\n");
    repo.write("py/__init__.py", "");
    repo.write("py/gone.py", "def gone():\n    return 0\n");
    repo.write(
        "py/use_gone.py",
        "from py.gone import gone\n\n\ndef still():\n    return gone()\n",
    );
    repo.write("ts/old.ts", "export function kept() {\n  return 0;\n}\n");
    for i in 0..MODULES {
        write_module(&repo, i, false);
        write_callers(&repo, i);
    }
    repo.commit("base");
    for i in (0..MODULES).step_by(2) {
        write_module(&repo, i, true);
    }
    repo.remove("py/gone.py");
    repo.git(&["mv", "ts/old.ts", "ts/renamed.ts"]);
    repo.write(
        "java/app/Added.java",
        "package app;\n\npublic class Added {\n}\n",
    );
    repo.commit("change");
    repo
}

/// The answer to `query`, cold, without the account of how it was made.
fn answer(repo: &Repo, query: &[&str], env: &[(&str, &str)]) -> Value {
    let cache = TempDir::new().expect("a cache directory");
    let mut command = Command::new(env!("CARGO_BIN_EXE_diffctx"));
    for name in diffctx_snapshot::snapshot::REPO_LOCATING_ENV {
        command.env_remove(name);
    }
    let out = command
        .current_dir(repo.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("DIFFCTX_CACHE_DIR", cache.path())
        .env_remove(ONE_WORKER.0)
        .env_remove(UNSTRUCK_FAULT.0)
        .env_remove("DIFFCTX_TEST_DEADLINE_AFTER_POLLS")
        .envs(env.iter().copied())
        .args(query)
        .args(["-f", "json", "-q", "--timeout", "600", "--budget", "100000"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{query:?} {env:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut answer: Value = serde_json::from_slice(&out.stdout).expect("a JSON answer");
    let fields = answer.as_object_mut().expect("an object");
    fields.remove("provenance");
    answer
}

#[test]
fn changed_files_read_side_by_side_give_the_answer_of_one_thread() {
    let repo = many_languages();
    let query = ["--diff", "HEAD~1..HEAD", "--mode", "impact"];
    let side_by_side = answer(&repo, &query, &[]);
    let text = side_by_side.to_string();
    let last = (MODULES - 1) / 2 * 2;
    for caller in [
        format!("py/u{last}.py"),
        format!("ts/u{last}.ts"),
        format!("java/app/U{last}.java"),
        format!("go/u{last}.go"),
        "py/use_gone.py".to_string(),
    ] {
        assert!(text.contains(&caller), "{caller}: {text}");
    }
    assert_eq!(side_by_side, answer(&repo, &query, &[UNSTRUCK_FAULT]));
    assert_eq!(side_by_side, answer(&repo, &query, &[ONE_WORKER]));
}

#[test]
fn declarations_parsed_side_by_side_give_the_answer_of_one_thread() {
    let repo = many_languages();
    let query = ["--symbol", "LIMIT"];
    let side_by_side = answer(&repo, &query, &[]);
    let text = side_by_side.to_string();
    let last = MODULES - 1;
    for declaring in [format!("py/m{last}.py"), format!("js/m{last}.js")] {
        assert!(text.contains(&declaring), "{declaring}: {text}");
    }
    assert_eq!(side_by_side, answer(&repo, &query, &[UNSTRUCK_FAULT]));
    assert_eq!(side_by_side, answer(&repo, &query, &[ONE_WORKER]));
}
