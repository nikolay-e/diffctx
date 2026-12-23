//! Facts of many files are read side by side. The answer does not depend on the
//! number of threads, a stopped run repeats itself, one file too large to read
//! leaves the answer standing, and the cache of a large repository is kept.

mod snapshot_fixture;

use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde_json::Value;
use snapshot_fixture::Repo;
use tempfile::TempDir;

const CALLERS: usize = 20;

fn four_languages() -> Repo {
    let repo = Repo::init();
    repo.write("core.py", "def total(a):\n    return a\n");
    repo.write(
        "core.ts",
        "export function total(a: number) {\n  return a;\n}\n",
    );
    repo.write(
        "app/Core.java",
        "package app;\n\npublic class Core {\n    public static int total(int a) {\n        return a;\n    }\n}\n",
    );
    repo.write(
        "app/Sum.kt",
        "package app\n\nfun sum(a: Int): Int {\n    return a\n}\n",
    );
    for i in 0..CALLERS {
        repo.write(
            &format!("py/u{i}.py"),
            &format!("from core import total\n\n\ndef use_{i}():\n    return total({i})\n"),
        );
        repo.write(
            &format!("ts/u{i}.ts"),
            &format!(
                "import {{ total }} from \"../core\";\n\nexport function use{i}() {{\n  return total({i});\n}}\n"
            ),
        );
        repo.write(
            &format!("app/J{i}.java"),
            &format!(
                "package app;\n\npublic class J{i} {{\n    int use() {{\n        return Core.total({i});\n    }}\n}}\n"
            ),
        );
        repo.write(
            &format!("app/K{i}.kt"),
            &format!("package app\n\nfun use{i}(): Int {{\n    return sum({i})\n}}\n"),
        );
    }
    repo.commit("base");
    repo.write("core.py", "def total(a, b):\n    return a + b\n");
    repo.write(
        "core.ts",
        "export function total(a: number, b: number) {\n  return a + b;\n}\n",
    );
    repo.write(
        "app/Core.java",
        "package app;\n\npublic class Core {\n    public static int total(int a, int b) {\n        return a + b;\n    }\n}\n",
    );
    repo.write(
        "app/Sum.kt",
        "package app\n\nfun sum(a: Int, b: Int): Int {\n    return a + b\n}\n",
    );
    repo.commit("change");
    repo
}

/// The answer about the last commit, without the account of how it was made.
fn answer(repo: &Repo, cache: &Path, env: &[(&str, &str)]) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_diffctx"));
    for name in diffctx_snapshot::snapshot::REPO_LOCATING_ENV {
        command.env_remove(name);
    }
    let out = command
        .current_dir(repo.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("DIFFCTX_CACHE_DIR", cache)
        .env_remove("RAYON_NUM_THREADS")
        .env_remove("DIFFCTX_TEST_DEADLINE_AFTER_POLLS")
        .envs(env.iter().copied())
        .args(["--diff", "HEAD~1..HEAD", "--mode", "impact", "-f", "json"])
        // Room for every caller, so none is shed before it is compared.
        .args(["-q", "--timeout", "600", "--budget", "100000"])
        .output()
        .expect("run diffctx");
    assert!(
        out.status.success(),
        "{env:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut answer: Value = serde_json::from_slice(&out.stdout).expect("a JSON answer");
    let fields = answer.as_object_mut().expect("an object");
    fields.remove("provenance");
    answer
}

fn cold(repo: &Repo, env: &[(&str, &str)]) -> Value {
    let cache = TempDir::new().expect("a cache directory");
    answer(repo, cache.path(), env)
}

#[test]
fn the_answer_does_not_depend_on_the_number_of_threads() {
    let repo = four_languages();
    let every_core = cold(&repo, &[]);
    let text = every_core.to_string();
    let last = CALLERS - 1;
    for caller in [
        format!("py/u{last}.py"),
        format!("ts/u{last}.ts"),
        format!("app/J{last}.java"),
        format!("app/K{last}.kt"),
    ] {
        assert!(text.contains(&caller), "{caller}: {text}");
    }
    assert_eq!(every_core, cold(&repo, &[("RAYON_NUM_THREADS", "1")]));
}

#[test]
fn a_run_stopped_at_the_same_poll_gives_the_same_partial_answer() {
    let repo = four_languages();
    for polls in ["1", "8", "64"] {
        let env = [("DIFFCTX_TEST_DEADLINE_AFTER_POLLS", polls)];
        let first = cold(&repo, &env);
        let limits = first["coverage"]["limits"].to_string();
        assert!(limits.contains("\"deadline\""), "poll {polls}: {limits}");
        assert_eq!(first, cold(&repo, &env), "poll {polls}");
    }
}

#[test]
fn a_java_file_too_large_to_read_leaves_the_answer_standing() {
    let repo = four_languages();
    let padding = "// padding\n".repeat(1_500_000);
    repo.write("app/Big.java", &format!("package app;\n\n{padding}"));
    repo.commit("a large file");
    repo.write(
        "app/Core.java",
        "package app;\n\npublic class Core {\n    public static int total(int a) {\n        return a;\n    }\n}\n",
    );
    repo.commit("the change beside it");

    let text = cold(&repo, &[]).to_string();
    assert!(text.contains("app/J19.java"), "{text}");
    assert!(text.contains("app/Big.java"), "{text}");
}

fn names(dir: &Path) -> Vec<PathBuf> {
    let mut names: Vec<PathBuf> = fs::read_dir(dir)
        .expect("the store")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    names.sort();
    names
}

/// The other entries of a large repository, here 300 MiB of holes, stay in the
/// cache beside those of this run, and the next run writes none anew.
#[test]
fn a_cache_of_a_large_repository_is_kept() {
    let repo = four_languages();
    let cache = TempDir::new().expect("a cache directory");
    let store = cache.path().join("diffctx").join("facts");
    fs::create_dir_all(&store).expect("the store");
    // Used after anything this run writes, so eviction would reach those first.
    let later = SystemTime::UNIX_EPOCH + Duration::from_secs(4_000_000_000);
    for i in 0..300 {
        let file = File::create(store.join(format!("other{i}.json"))).expect("an entry");
        file.set_len(1 << 20).expect("its length");
        file.set_times(FileTimes::new().set_modified(later))
            .expect("its time");
    }

    let first = answer(&repo, cache.path(), &[]);
    let kept = names(&store);
    let others = kept
        .iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("other"))
        })
        .count();
    assert_eq!(others, 300);
    assert!(kept.len() > others, "this run kept nothing");

    assert_eq!(first, answer(&repo, cache.path(), &[]));
    assert_eq!(names(&store), kept);
}
