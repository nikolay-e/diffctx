import json
import tomllib
from pathlib import Path

import pytest

import screen
import seeds
from corpus import LANGUAGES, ROOT, load_corpus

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


def test_a_screened_pool_that_runs_short_stops_the_draw_unless_the_set_records_fewer():
    python = pools()["languages"]["python"]
    refused = {e["full_name"] for e in python[: PER_LANGUAGE - 1]}
    stopped = {"set": [planned(9, 11, screened=True)]}
    fewer = [{"language": "python", "count": 0, "reason": "one screened repository left"}]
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
        seeds.counts_of({"number": 9, "fewer": [fewer]}, COUNTS)


def test_fewer_lowers_only_its_language():
    counts = seeds.counts_of({"number": 9, "fewer": [{"language": "go", "count": 1, "reason": "r"}]}, COUNTS)

    assert counts == {**COUNTS, "go": 1}


def test_screening_candidates_are_the_feasible_pool_less_replaced_and_less_what_unscreened_sets_hold():
    pool = pools()
    pool["languages"]["go"][0]["feasible"] = False
    plan = {"set": [{"number": 2, "seed": 1, "replaced": [{"name": "o1/go-1", "reason": "its indexer timed out"}]}]}

    found = {e["full_name"] for e in seeds.candidates(pool, plan, {"o2/go-2"})}

    assert not found & {"o0/go-0", "o1/go-1", "o2/go-2"} and "o3/go-3" in found
    assert len(found) == len(LANGUAGES) * PER_LANGUAGE - 3
