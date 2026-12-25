import json
import subprocess
import tomllib
from pathlib import Path

import pytest

import gitrepo
import indexshare
import runners
import screen
import seeds
from corpus import LANGUAGES, ROOT, Repo, load_corpus
from indexing import TIMED_OUT, IndexResult

CORPUS = load_corpus(ROOT / "corpus.toml")
COUNTS = {language: [r.language for r in CORPUS.repos].count(language) for language in LANGUAGES}
PER_LANGUAGE = 4 * max(COUNTS.values())  # two sets and the four refused below still leave each language enough


def entry(name: str) -> dict:
    return {
        "full_name": name,
        "url": f"https://github.com/{name}.git",
        "license": "MIT",
        "stars": 1,
        "size_kb": 1,
        "pushed_at": "2026-10-01T00:00:00Z",
        "feasible": True,
        "reason": "",
    }


def pools() -> dict:
    return {
        "as_of": "2026-11-27",
        "languages": {language: [entry(f"o{n}/{language}-{n}") for n in range(PER_LANGUAGE)] for language in LANGUAGES},
    }


def screening(refused: set[str] = frozenset(), absent: set[str] = frozenset()) -> dict:
    repos = {
        e["full_name"]: {"result": "timeout" if e["full_name"] in refused else "complete", "seconds": 1.0, "sha": "a" * 40}
        for entries in pools()["languages"].values()
        for e in entries
        if e["full_name"] not in absent
    }
    return {"screened": "2026-12-09", "repos": repos}


AT_LIMIT = {**pools(), "pool_limit": PER_LANGUAGE}


def planned(number: int, seed: int, **more) -> dict:
    return {"number": number, "seed": seed, "drawn": "2026-12-09", "holdout": True, **more}


def drawn_names(plan: dict, found: dict | None) -> dict[int, set[str]]:
    written = seeds.draw(pools(), plan, lambda url: "0" * 40, "2026-12-09", found)
    return {
        number: {seeds.full_name_of(r["url"]) for r in tomllib.loads(written[seeds.SEEDS / f"seed-{number}.toml"])["repo"]}
        for number in (entry["number"] for entry in plan["set"])
    }


def write_part(folder: Path, name: str, **fields) -> None:
    folder.mkdir(parents=True)
    (folder / "part.json").write_text(json.dumps({"full_name": name, **fields}), encoding="utf-8")


def test_the_merge_gathers_one_record_per_repository_from_every_artifact_folder(tmp_path: Path):
    write_part(tmp_path / "screen-a", "o/a", result="complete", seconds=12.5, sha="a" * 40)
    write_part(tmp_path / "screen-b", "o/b", result="timeout", seconds=900.0, sha="b" * 40)
    write_part(tmp_path / "screen-c", "o/c", result="error", seconds=0.0, sha="c" * 40)

    merged = screen.merge_parts(tmp_path, "2026-12-09")

    assert merged == {
        "screened": "2026-12-09",
        "repos": {
            "o/a": {"result": "complete", "seconds": 12.5, "sha": "a" * 40},
            "o/b": {"result": "timeout", "seconds": 900.0, "sha": "b" * 40},
            "o/c": {"result": "error", "seconds": 0.0, "sha": "c" * 40},
        },
    }


def test_the_merge_command_writes_the_file_the_draw_reads_and_nothing_per_row(tmp_path: Path, capsys):
    write_part(tmp_path / "parts" / "x", "o/a", result="complete", seconds=1.0, sha="a" * 40)
    out = tmp_path / "screening.json"

    assert screen.main(["merge", "--parts", str(tmp_path / "parts"), "--out", str(out)]) == 0

    written = json.loads(out.read_text(encoding="utf-8"))
    assert set(written) == {"screened", "repos"} and set(written["repos"]["o/a"]) == {"result", "seconds", "sha"}
    assert "1 screened" in capsys.readouterr().err


def test_a_screened_set_draws_only_what_screening_found_complete():
    refused = {e["full_name"] for e in pools()["languages"]["python"][:4]}
    plan = {"set": [planned(5, 11, screened=True), planned(6, 22, screened=True)]}

    found = drawn_names(plan, screening(refused=refused))

    assert not set().union(*found.values()) & refused
    assert not found[5] & found[6] and all(len(held) == sum(COUNTS.values()) for held in found.values())


def test_a_screened_set_never_draws_a_repository_screening_did_not_see():
    unseen = {e["full_name"] for entries in pools()["languages"].values() for e in entries[:5]}

    found = drawn_names({"set": [planned(5, 11, screened=True)]}, screening(absent=unseen))

    assert not found[5] & unseen


def test_a_set_that_was_not_screened_draws_as_before_whatever_screening_says():
    plan = {"set": [planned(2, 11)]}
    everything_refused = {e["full_name"] for entries in pools()["languages"].values() for e in entries}

    assert drawn_names(plan, screening(refused=everything_refused)) == drawn_names(plan, None)


def test_a_screened_set_without_a_screening_file_is_refused_before_a_file_is_written():
    with pytest.raises(SystemExit, match="screening first"):
        drawn_names({"set": [planned(5, 11, screened=True)]}, None)


def test_a_screened_pool_that_runs_short_stops_the_draw_unless_the_set_records_fewer(monkeypatch):
    monkeypatch.setattr(seeds, "POOL_LIMIT", PER_LANGUAGE)
    python = pools()["languages"]["python"]
    refused = {e["full_name"] for e in python[: PER_LANGUAGE - 1]}
    stopped = {"set": [planned(9, 11, screened=True)]}
    fewer = [{"language": "python", "count": 1, "reason": "pool at its limit, one screened repository left"}]
    recorded = {"set": [planned(9, 11, screened=True, fewer=fewer)]}

    with pytest.raises(SystemExit, match="python"):
        drawn_names(stopped, screening(refused=refused))
    assert drawn_names(recorded, screening(refused=refused))[9]


@pytest.mark.parametrize(
    "fewer",
    [
        {"language": "python", "count": COUNTS["python"], "reason": "not fewer"},
        {"language": "python", "count": 1, "reason": " "},
        {"language": "cobol", "count": 0, "reason": "no such language"},
        {"count": 0, "reason": "no language"},
    ],
)
def test_fewer_needs_a_language_a_count_below_corpus_toml_and_a_reason(fewer: dict):
    with pytest.raises(SystemExit, match="fewer"):
        seeds.counts_of({"number": 9, "fewer": [fewer]}, COUNTS, AT_LIMIT)


def test_fewer_lowers_only_its_language():
    counts = seeds.counts_of({"number": 6, "fewer": [{"language": "go", "count": 1, "reason": "r"}]}, COUNTS, AT_LIMIT)

    assert counts == {**COUNTS, "go": 1}


def test_a_counting_set_never_records_fewer():
    with pytest.raises(SystemExit, match="counting set"):
        seeds.counts_of({"number": 3, "fewer": [{"language": "go", "count": 1, "reason": "r"}]}, COUNTS, AT_LIMIT)


def test_fewer_is_refused_for_a_language_whose_pool_is_not_at_its_limit():
    with pytest.raises(SystemExit, match="not at its limit"):
        seeds.counts_of({"number": 6, "fewer": [{"language": "go", "count": 1, "reason": "r"}]}, COUNTS, pools())


def test_fewer_is_refused_while_screened_repositories_are_left(monkeypatch):
    monkeypatch.setattr(seeds, "POOL_LIMIT", PER_LANGUAGE)
    plan = {"set": [planned(6, 11, screened=True, fewer=[{"language": "python", "count": 1, "reason": "r"}])]}

    with pytest.raises(SystemExit, match="screened repositories are left"):
        drawn_names(plan, screening())


def test_screening_skips_what_an_earlier_screening_has_a_result_for():
    pool = pools()

    found = {e["full_name"] for e in seeds.candidates(pool, {"set": []}, set(), {"o0/go-0", "o1/go-1"})}

    assert not found & {"o0/go-0", "o1/go-1"} and "o2/go-2" in found


def test_the_merge_keeps_an_earlier_result_for_the_same_name(tmp_path: Path):
    parts = tmp_path / "parts"
    parts.mkdir()
    (parts / "a.json").write_text(json.dumps({"full_name": "o/a", "result": "error", "seconds": 1.0, "sha": "b" * 40}))
    (parts / "b.json").write_text(json.dumps({"full_name": "o/b", "result": "complete", "seconds": 1.0, "sha": "c" * 40}))
    earlier = tmp_path / "earlier.json"
    earlier.write_text(json.dumps({"repos": {"o/a": {"result": "complete", "seconds": 2.0, "sha": "a" * 40}}}))

    merged = screen.merge_parts(parts, "2026-12-09", earlier)

    assert merged["repos"]["o/a"]["result"] == "complete" and set(merged["repos"]) == {"o/a", "o/b"}
    assert screen.merge_parts(parts, "2026-12-09", tmp_path / "none.json")["repos"]["o/a"]["result"] == "error"


def test_screening_candidates_are_the_feasible_pool_less_replaced_and_less_what_unscreened_sets_hold():
    pool = pools()
    pool["languages"]["go"][0]["feasible"] = False
    plan = {"set": [{"number": 2, "seed": 1, "replaced": [{"name": "o1/go-1", "reason": "its indexer timed out"}]}]}

    found = {e["full_name"] for e in seeds.candidates(pool, plan, {"o2/go-2"})}

    assert not found & {"o0/go-0", "o1/go-1", "o2/go-2"} and "o3/go-3" in found
    assert len(found) == len(LANGUAGES) * PER_LANGUAGE - 3


def history(path: Path, count: int) -> str:
    env = {**gitrepo.git_env(), "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z", "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z"}
    identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"]
    path.mkdir()
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=path, env=env, check=True)
    for n in range(count):
        (path / "m.py").write_text(f"x = {n}\n")
        subprocess.run(["git", "add", "-A"], cwd=path, env=env, check=True)
        subprocess.run(["git", *identity, "commit", "-q", "-m", f"c{n}"], cwd=path, env=env, check=True)
    return subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=path, env=env, capture_output=True, text=True, check=True
    ).stdout.strip()


class Screened:
    """A repository with a real history; the indexer, the one outside system, answers from `reasons` (position -> failure)."""

    def __init__(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, reasons: dict[int, str]):
        self.head = history(tmp_path / "repo", 30)
        self.git_dir = tmp_path / "repo" / ".git"
        self.corpus = load_corpus()
        self.repo = Repo("screened", "", "python", self.head, "MIT")
        self.snapshots = screen.snapshots_of(self.corpus, self.repo, self.git_dir)
        self.reasons = {self.snapshots[position]: reason for position, reason in reasons.items()}
        self.asked: list[str] = []
        monkeypatch.setattr(screen, "CACHE", tmp_path / "cache")
        monkeypatch.setattr(screen, "index_snapshot", self.index)

    def index(self, corpus, repo, sha, tree, **options) -> IndexResult:
        self.asked.append(sha)
        reason = self.reasons.get(sha, "ok")
        return IndexResult(ok=reason == "ok", reason=reason, path=None, indexer="x", version="1")

    def screen(self) -> dict:
        return screen.screen_repo(self.corpus, self.repo, self.git_dir)


def test_a_repository_is_screened_on_its_head_and_four_sampled_commits(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    case = Screened(tmp_path, monkeypatch, {})

    found = case.screen()

    assert found["result"] == screen.COMPLETE and found["snapshots"] == 5 and found["failed"] == []
    assert case.asked == case.snapshots and len(set(case.snapshots)) == 5


def test_one_failing_sample_of_five_snapshots_is_within_the_sets_tolerance_and_is_recorded(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    case = Screened(tmp_path, monkeypatch, {3: "indexer exited 1: Source option 6 is no longer supported"})

    found = case.screen()

    assert found["result"] == screen.COMPLETE and len(case.asked) == 5
    assert found["failed"] == [{"sha": case.snapshots[3], "reason": "indexer exited 1: Source option 6 is no longer supported"}]


def test_a_failing_head_alone_does_not_exclude_a_repository_either(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    case = Screened(tmp_path, monkeypatch, {0: "indexer exited 1: plug-in not found: scip"})

    found = case.screen()

    assert found["result"] == screen.COMPLETE and [f["sha"] for f in found["failed"]] == [case.head]


def test_two_failing_snapshots_of_five_exclude_the_repository_and_stop_the_run_with_both_reasons(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    case = Screened(tmp_path, monkeypatch, {1: "no go.mod", 2: "incomplete"})

    found = case.screen()

    assert found["result"] == screen.ERROR
    assert [(f["sha"], f["reason"]) for f in found["failed"]] == [
        (case.snapshots[1], "no go.mod"),
        (case.snapshots[2], "incomplete"),
    ]
    assert case.asked == case.snapshots[:3]  # the other two cannot bring the share back under the tolerance


def test_the_tolerance_is_the_one_index_rounds_use(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    assert screen.THRESHOLD == indexshare.THRESHOLD
    case = Screened(tmp_path, monkeypatch, {1: "a", 2: "b"})
    monkeypatch.setattr(screen, "THRESHOLD", 0.4)  # two of five is exactly 0.4: not above it

    assert case.screen()["result"] == screen.COMPLETE


def test_a_timeout_ends_the_run_at_once_because_every_later_snapshot_repeats_it(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    case = Screened(tmp_path, monkeypatch, {2: TIMED_OUT})

    found = case.screen()

    assert found["result"] == screen.TIMEOUT and case.asked == case.snapshots[:3]
    assert found["failed"] == [{"sha": case.snapshots[2], "reason": TIMED_OUT}]


def test_a_failed_typescript_install_is_named_beside_the_indexers_reason(tmp_path: Path):
    (tmp_path / runners.INSTALL_FAILURE).write_text("npm install, also with --legacy-peer-deps, failed: ERESOLVE")
    failed = IndexResult(ok=False, reason="indexer exited 1: no files got indexed", path=None, indexer="x", version="1")

    reason = screen.reason_of(failed, tmp_path)

    assert reason.startswith("indexer exited 1: no files got indexed") and "ERESOLVE" in reason
    assert screen.reason_of(failed, tmp_path / "other") == "indexer exited 1: no files got indexed"


def test_a_repository_git_refuses_is_an_error_with_the_reason_in_the_part(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    def refuse(url, dest, sha):
        raise RuntimeError("git clone: repository not found")

    monkeypatch.setattr(gitrepo, "mirror", refuse)
    monkeypatch.setattr(screen, "setup_tools", lambda corpus, languages: None)
    monkeypatch.setattr(screen.lane, "prepare_environment", lambda language, job, key: {})
    out = tmp_path / "part.json"

    arguments = ["run", "--full-name", "o/n", "--name", "n", "--url", "u", "--language", "go", "--sha", "a" * 40]
    code = screen.main([*arguments, "--job", str(tmp_path), "--out", str(out)])

    part = json.loads(out.read_text())
    assert code == 0 and part["result"] == "error" and part["failed"][0]["reason"] == "git clone: repository not found"


def test_the_merge_keeps_what_a_part_recorded_beyond_the_verdict(tmp_path: Path):
    failed = [{"sha": "b" * 40, "reason": "no go.mod"}]
    write_part(tmp_path / "s", "o/a", result="error", seconds=3.0, sha="a" * 40, snapshots=5, failed=failed)

    assert screen.merge_parts(tmp_path, "2026-12-09")["repos"]["o/a"]["failed"] == failed
