import json
import re
import tomllib

import pytest

import plan
import seeds
from corpus import LANGUAGES, ROOT, load_corpus

EARLIER_SEEDS = {20261031, 20261112}  # the seeds corpus.toml's header names as spent or read
PLAN = tomllib.loads(seeds.DRAW_FILE.read_text(encoding="utf-8"))
POOLS = json.loads(seeds.POOL_FILE.read_text(encoding="utf-8"))
SEED_FILES = {entry["number"]: ROOT / "seeds" / f"seed-{entry['number']}.toml" for entry in PLAN["set"]}
SETS = {number: load_corpus(path) for number, path in SEED_FILES.items() if path.exists()}
DRAWN_PLAN = {"set": [entry for entry in PLAN["set"] if entry["number"] in SETS]}
SCREENING = json.loads(seeds.SCREENING_FILE.read_text(encoding="utf-8")) if seeds.SCREENING_FILE.exists() else None
CORPUS = load_corpus(ROOT / "corpus.toml")


def owner(url: str) -> str:
    return url.split("/")[3].lower()


def full_name(repo) -> str:
    return "/".join(repo.url.removesuffix(".git").split("/")[3:5])


def test_the_plan_names_sets_two_to_ten_and_every_one_not_yet_drawn_is_screened_and_waits_for_the_draw():
    waiting = [entry for entry in PLAN["set"] if entry["number"] not in SETS]

    assert [entry["number"] for entry in PLAN["set"]] == list(range(2, 11)) and seeds.SET_COUNT == len(PLAN["set"])
    assert all(entry.get("screened") and entry["number"] >= 5 for entry in waiting)
    assert all(entry.get("screened") for entry in PLAN["set"] if entry["number"] >= 5)
    assert SCREENING is not None or not any(number >= 5 for number in SETS)


def test_every_drawn_set_is_as_large_per_language_as_corpus_toml_less_what_it_records_as_fewer():
    corpus_counts = {language: [r.language for r in CORPUS.repos].count(language) for language in LANGUAGES}
    for entry in DRAWN_PLAN["set"]:
        loaded = SETS[entry["number"]]
        expected = seeds.counts_of(entry, corpus_counts, POOLS)
        assert {language: [r.language for r in loaded.repos].count(language) for language in LANGUAGES} == expected
        assert [r.fast for r in loaded.repos].count(True) == sum(count > 0 for count in expected.values())


def test_every_holdout_set_is_planned_blind_whatever_the_round_asks_and_seed_2_is_not():
    for number in SETS:
        planned = plan.round_plan([f"seeds/seed-{number}.toml"], "full", blind=False)
        assert planned["blind"] is (number != 2), number


def test_no_repository_or_owner_is_shared_between_sets_or_with_corpus_toml():
    everything = [(number, repo) for number, loaded in SETS.items() for repo in loaded.repos]
    names = [full_name(repo) for _, repo in everything]

    assert len(set(names)) == len(names)
    assert len({repo.name for _, repo in everything}) == len(everything)
    corpus_owners = {owner(repo.url) for repo in CORPUS.repos}
    assert not [full_name(repo) for _, repo in everything if owner(repo.url) in corpus_owners]
    assert not {repo.name for _, repo in everything} & {repo.name for repo in CORPUS.repos}


def test_every_repository_is_pinned_permissively_licensed_and_was_feasible_in_the_frozen_pool():
    feasible = {e["full_name"]: e for entries in POOLS["languages"].values() for e in entries if e["feasible"]}
    for loaded in SETS.values():
        for repo in loaded.repos:
            assert re.fullmatch(r"[0-9a-f]{40}", repo.sha) and repo.url.startswith("https://github.com/"), repo.name
            assert set(repo.license.split(" OR ")) <= seeds.PERMISSIVE_LICENSES, repo.name
            assert feasible[full_name(repo)]["license"] == repo.license
            assert repo.name == seeds.repo_name(full_name(repo))


def test_the_set_seeds_are_distinct_recorded_with_their_date_and_never_an_earlier_seed():
    recorded = [entry["seed"] for entry in PLAN["set"]]

    assert len(set(recorded)) == len(recorded) and not {*EARLIER_SEEDS, CORPUS.sampling.seed} & set(recorded)
    assert all(re.fullmatch(r"\d{4}-\d{2}-\d{2}", entry["drawn"]) for entry in PLAN["set"])
    assert {n: loaded.sampling.seed for n, loaded in SETS.items()} == {e["number"]: e["seed"] for e in DRAWN_PLAN["set"]}
    assert {entry["number"]: entry["holdout"] for entry in PLAN["set"]} == {n: n != 2 for n in range(2, 11)}
    assert {n: loaded.holdout for n, loaded in SETS.items()} == {n: n != 2 for n in SETS}
    assert all(loaded.spent == {} and loaded.tools == CORPUS.tools for loaded in SETS.values())


def test_sets_5_to_10_draw_from_the_extended_pool_and_no_earlier_set_can_see_the_extension():
    extension = {e["read"] for entries in POOLS["languages"].values() for e in entries if "read" in e}
    later = [entry for entry in PLAN["set"] if entry["number"] >= 5]

    assert extension and min(extension) > POOLS["as_of"]
    assert all(entry["pool"] >= max(extension) and entry["drawn"] >= POOLS["as_of"] for entry in later)
    assert all(entry["drawn"] >= entry["pool"] for entry in later if entry["number"] >= 7)
    assert not [entry for entry in PLAN["set"] if entry["number"] < 5 and entry.get("pool", POOLS["as_of"]) != POOLS["as_of"]]


def test_drawing_again_from_the_frozen_pool_and_seeds_gives_the_recorded_sets():
    pins = {repo.url: repo.sha for loaded in SETS.values() for repo in loaded.repos}

    again = seeds.draw(POOLS, DRAWN_PLAN, pins.__getitem__, "2026-11-27", SCREENING)

    for path, text in again.items():
        drawn = tomllib.loads(text)
        recorded = tomllib.loads(path.read_text(encoding="utf-8"))
        assert drawn["repo"] == recorded["repo"] and drawn["sampling"] == recorded["sampling"], path.name


def earlier_than_latest_reading(entries: list[dict]) -> int:
    """Entries kept from an earlier reading: a later reading ranks afresh, so it may drop some of them out of its limit."""
    reads = [e.get("read", POOLS["as_of"]) for e in entries]
    return sum(read < max(reads) for read in reads)


def test_the_pool_is_the_documented_size_ranked_by_stars_and_free_of_corpus_owners():
    assert POOLS["pool_size"] == seeds.POOL_SIZE and POOLS["pool_limit"] == seeds.POOL_LIMIT
    corpus_owners = {owner(repo.url) for repo in CORPUS.repos}
    for language, entries in POOLS["languages"].items():
        assert seeds.POOL_SIZE <= len(entries) <= seeds.POOL_LIMIT + earlier_than_latest_reading(entries), language
        assert [e["stars"] for e in entries] == sorted((e["stars"] for e in entries), reverse=True), language
        assert not [e["full_name"] for e in entries if owner(e["url"]) in corpus_owners], language
        assert all(seeds.permissive(e["license"]) and e["feasible"] == (e["reason"] == "") for e in entries), language


def test_a_set_that_cannot_be_drawn_is_refused_before_a_file_is_written():
    shrunk = {**POOLS, "languages": {**POOLS["languages"], "kotlin": POOLS["languages"]["kotlin"][:0]}}

    with pytest.raises(SystemExit, match="kotlin"):
        seeds.draw(shrunk, DRAWN_PLAN, lambda url: "0" * 40, "2026-11-27", SCREENING)


def test_a_replacement_in_the_recorded_draw_is_deterministic_and_disjoint_from_every_set_and_corpus_toml():
    now = {number: {full_name(repo) for repo in loaded.repos} for number, loaded in SETS.items()}
    corpus_owners = {owner(repo.url) for repo in CORPUS.repos}

    def drawn(plan: dict) -> dict[int, set[str]]:
        written = seeds.draw(POOLS, plan, lambda url: "0" * 40, "2026-11-27", SCREENING)
        found = {number: tomllib.loads(written[seeds.SEEDS / f"seed-{number}.toml"])["repo"] for number in SETS}
        return {
            number: {"/".join(r["url"].removesuffix(".git").split("/")[3:5]) for r in repos} for number, repos in found.items()
        }

    for number in SETS:
        victim = sorted(now[number])[0]
        replaced = {
            "set": [
                {
                    **entry,
                    **({"replaced": [{"name": victim, "reason": "its indexer timed out"}]} if entry["number"] == number else {}),
                }
                for entry in DRAWN_PLAN["set"]
            ]
        }

        again = drawn(replaced)

        assert again == drawn(replaced)
        assert victim not in set().union(*again.values())
        assert {n: held for n, held in again.items() if n != number} == {n: held for n, held in now.items() if n != number}
        (added,) = again[number] - now[number]
        assert added not in set().union(*now.values()) and added.split("/")[0].lower() not in corpus_owners
        assert again[number] - {added} == now[number] - {victim}
