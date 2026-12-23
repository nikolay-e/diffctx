//! The token index tokenises the files of a group side by side. Its answer is
//! the one a single thread gives, from an empty store and from a filled one.

mod snapshot_fixture;

use std::path::Path;
use std::process::Command;

use serde_json::Value;
use snapshot_fixture::Repo;
use tempfile::TempDir;

/// With the twins, more files than the index tokenises side by side at once.
const CALLERS: usize = 300;
/// Files of one blob, so that one token set is saved by several threads.
const TWINS: usize = 40;
const UNREADABLE: &str = "app/z_blind.py";

fn repository() -> Repo {
    let repo = Repo::init();
    repo.write(
        "core.py",
        "def total(a):\n    return a\n\n\ndef lonely(a):\n    return a\n",
    );
    for i in 0..CALLERS {
        repo.write(
            &format!("app/u{i:03}.py"),
            &format!("from core import total\n\n\ndef use_{i}():\n    return total({i})\n"),
        );
    }
    for i in 0..TWINS {
        repo.write(
            &format!("app/v{i:02}.py"),
            "from core import lonely\n\n\ndef again():\n    return lonely(1)\n",
        );
    }
    repo.write(UNREADABLE, "x = 1\n\0\n");
    repo.commit("base");
    repo.write(
        "core.py",
        "def total(a, b):\n    return a + b\n\n\ndef lonely(a, b):\n    return a + b\n",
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
        .env_remove("DIFFCTX_TEST_READ_FAULT")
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

fn stored(cache: &Path) -> Vec<String> {
    let tokens = cache.join("diffctx").join("facts").join("tokens");
    std::fs::read_dir(tokens)
        .expect("the token store")
        .flat_map(|version| {
            std::fs::read_dir(version.expect("a version").path()).expect("its sets")
        })
        .map(|set| {
            let name = set.expect("a set").file_name();
            name.to_string_lossy().into_owned()
        })
        .collect()
}

#[test]
fn the_answer_is_the_one_a_single_thread_gives() {
    let repo = repository();
    // A read fault past the last read strikes nothing and keeps the run on one thread.
    let serial_cache = TempDir::new().expect("a cache directory");
    let serial = answer(
        &repo,
        serial_cache.path(),
        &[("DIFFCTX_TEST_READ_FAULT", "1000000")],
    );

    let cache = TempDir::new().expect("a cache directory");
    let empty = answer(&repo, cache.path(), &[]);
    let filled = answer(&repo, cache.path(), &[]);
    assert_eq!(serial, empty);
    assert_eq!(serial, filled);

    let text = serial.to_string();
    for caller in ["app/u299.py", "app/v39.py"] {
        assert!(text.contains(caller), "{caller}: {text}");
    }
    let definitions = serial["definitions"].as_array().expect("definitions");
    assert_eq!(definitions.len(), 2, "{text}");
    for definition in definitions {
        let missed: Vec<&str> = definition["missed_in"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file["path"].as_str())
            .collect();
        assert_eq!(missed, [UNREADABLE], "{definition}");
    }

    let mut kept = stored(cache.path());
    let mut alone = stored(serial_cache.path());
    kept.sort();
    alone.sort();
    assert_eq!(kept, alone);
    assert!(
        kept.iter().all(|name| !name.starts_with(".tmp-")),
        "{kept:?}"
    );
}
