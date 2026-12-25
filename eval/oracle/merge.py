"""Join the parts of one round, each measured by its own job, into the one run directory `report.py` reads."""

from __future__ import annotations

import argparse
import json
import shutil
import sys
from collections import Counter
from pathlib import Path

from measure import ANSWERS, RESULT_FILES, RUN_FILE

MANIFEST_KEYS = ("engine", "budget", "engine_args", "fresh")


def expected_repositories(plan: Path) -> list[str]:
    """The repositories a round measures: the matrix `run.py plan` prints (the whole line, or its `matrix`)."""
    document = json.loads(plan.read_text(encoding="utf-8"))
    names = [entry["repo"] for entry in document.get("matrix", document)["include"]]
    if not names or len(set(names)) != len(names):
        raise SystemExit(f"{plan} names no repository, or names one twice: there is no set of parts to expect")
    return names


def read_manifest(part: Path) -> dict:
    path = part / RUN_FILE
    if not path.is_file():
        raise SystemExit(f"the part {part} has no {RUN_FILE}: what measured it is unknown, and its rows decide nothing")
    manifest = json.loads(path.read_text(encoding="utf-8"))
    absent = [key for key in MANIFEST_KEYS if key not in manifest]
    if absent:
        raise SystemExit(f"the manifest of {part} lacks {', '.join(absent)}")
    return manifest


def part_repositories(part: Path) -> set[str]:
    """Every repository the part's rows and answers name."""
    names = {d.name for d in (part / ANSWERS).iterdir() if d.is_dir()} if (part / ANSWERS).is_dir() else set()
    for name in RESULT_FILES:
        if (part / name).exists():
            lines = (part / name).read_text(encoding="utf-8").splitlines()
            names.update(json.loads(line)["repo"] for line in lines if line.strip())
    return names


def check_parts(parts: list[Path], expected: list[str]) -> dict:
    """The manifest every part shares, once the parts are exactly the expected ones; nothing is written before this."""
    manifests = [read_manifest(part) for part in parts]
    different = [(part, m) for part, m in zip(parts, manifests, strict=True) if m != manifests[0]]
    if different:
        part, manifest = different[0]
        keys = sorted(k for k in {*manifest, *manifests[0]} if manifest.get(k) != manifests[0].get(k))
        raise SystemExit(
            f"the parts were not measured alike: {part} differs from {parts[0]} in {', '.join(keys)}: "
            f"{ {k: manifest.get(k) for k in keys} } against { {k: manifests[0].get(k) for k in keys} }"
        )
    held = Counter()
    for part in parts:
        named = part_repositories(part)
        if not named:
            raise SystemExit(f"the part {part} names no repository")
        held.update(named)
    problems = [
        f"{label}: {', '.join(sorted(names))}"
        for label, names in (
            ("missing", set(expected) - set(held)),
            ("not in the plan", set(held) - set(expected)),
            ("in more than one part", {name for name, count in held.items() if count > 1}),
        )
        if names
    ]
    if problems:
        raise SystemExit("the parts are not the plan's: " + "; ".join(problems))
    return manifests[0]


def merge(parts: list[Path], out: Path, expected: list[str]) -> dict:
    """Concatenate each result file of the parts, and carry their answers; the parts must be exactly the expected set,
    measured by one engine, at one budget, with the same arguments."""
    manifest = check_parts(parts, expected)
    if out.exists() and any(out.iterdir()):
        raise SystemExit(f"{out} is not empty: a merged run is written to a directory of its own")
    out.mkdir(parents=True, exist_ok=True)
    (out / RUN_FILE).write_text(json.dumps(manifest, sort_keys=True) + "\n", encoding="utf-8")
    for name in RESULT_FILES:
        with (out / name).open("w", encoding="utf-8") as target:
            for part in parts:
                if (part / name).exists():
                    text = (part / name).read_text(encoding="utf-8")
                    target.write(text if text.endswith("\n") or not text else text + "\n")
    for part in parts:
        if (part / ANSWERS).is_dir():
            shutil.copytree(part / ANSWERS, out / ANSWERS, dirs_exist_ok=True)
    return manifest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="merge", description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--plan", type=Path, required=True, help="the round's plan (`run.py plan`): the parts to expect")
    parser.add_argument("parts", nargs="+", type=Path)
    options = parser.parse_args(argv)
    run = merge(options.parts, options.out, expected_repositories(options.plan))
    print(
        f"merged {len(options.parts)} parts into {options.out} ({run.get('engine')}, budget {run.get('budget')})", file=sys.stderr
    )
    return 0
