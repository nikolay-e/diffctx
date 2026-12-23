"""A stable release is its last candidate: only version strings and the changelog's layout may differ.

Run at the release commit with the files a release moves as arguments. With no
candidate of the version, the release commit is held against its parent.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys

from tree_version import cargo_spelling

CHANGELOG = "CHANGELOG.md"
# In the order a version passes through them.
_CANDIDATE_LABELS = ("dev", "a", "b", "rc")


def _git(*args: str) -> str:
    return subprocess.run(["git", *args], check=True, stdout=subprocess.PIPE).stdout.decode("utf-8")


def _base(semver: str) -> str:
    candidate = re.compile(rf"v{re.escape(semver)}-({'|'.join(_CANDIDATE_LABELS)})\.(\d+)")
    tags = [
        (_CANDIDATE_LABELS.index(found[1]), int(found[2]), found[0])
        for found in map(candidate.fullmatch, _git("tag", "-l", f"v{semver}-*").split())
        if found
    ]
    if tags:
        return max(tags)[2]
    if any(subject.startswith(f"Release version {semver}-") for subject in _git("log", "--format=%s", "HEAD").splitlines()):
        raise SystemExit(f"::error::a candidate of {semver} was released and its tag is not here")
    print(f"::warning::no candidate of {semver}: the release commit is held against its parent")
    return "HEAD~1"


def _spellings(base: str, version: str) -> dict[str, str]:
    """Every way the base spells a version this release moves, to what it becomes."""
    pinned = json.loads(_git("show", f"{base}:server.json"))["version"]
    module = _git("show", f"{base}:src/diffctx/version.py")
    found = re.search(r'__version__\s*=\s*"([^"]+)"', module)
    if found is None:
        raise SystemExit(f"::error::{base} has no __version__")
    return {pinned: version, found[1]: version, cargo_spelling(found[1]): cargo_spelling(version)}


def _version_lines(old: str, new: str, spellings: dict[str, str]) -> str | None:
    before, after = old.splitlines(keepends=True), new.splitlines(keepends=True)
    if len(before) != len(after):
        return "lines were added or removed"
    alternatives = "|".join(map(re.escape, sorted(spellings, key=len, reverse=True)))
    moved = re.compile(rf"(?<![0-9.])({alternatives})(?![0-9A-Za-z]|\.[0-9])")
    for number, (was, now) in enumerate(zip(before, after), start=1):
        if now not in (was, moved.sub(lambda found: spellings[found[1]], was)):
            return f"line {number} changed beyond its version: {now.strip()!a}"
    return None


def _changelog_entries(old: str, new: str, version: str) -> str | None:
    released = re.escape(version)
    layout = re.compile(
        rf"\s*|## \[Unreleased\]|## \[{released}\] - \d{{4}}-\d{{2}}-\d{{2}}"
        rf"|\[(Unreleased|{released})\]: https://\S+/compare/v[0-9A-Za-z.-]+\.\.\.(HEAD|v{released})"
    )
    before, after = ([line for line in text.splitlines() if not layout.fullmatch(line)] for text in (old, new))
    if before == after:
        return None
    first = next((now for was, now in zip(before, after) if was != now), None)
    return "entries were added or removed" if first is None else f"an entry changed: {first.strip()!a}"


def differences(version: str, files: set[str]) -> list[str]:
    base = _base(cargo_spelling(version))
    spellings = _spellings(base, version)
    raw = _git("diff", "--raw", "--no-renames", "-z", base, "HEAD").split("\0")
    found = []
    for meta, path in zip(raw[::2], raw[1::2]):
        old_mode, new_mode, _, _, status = meta.lstrip(":").split()
        if path not in files:
            problem = "is not a file a release moves"
        elif status != "M" or old_mode != new_mode:
            problem = "was added, removed or changed its mode"
        else:
            old, new = _git("show", f"{base}:{path}"), _git("show", f"HEAD:{path}")
            problem = _changelog_entries(old, new, version) if path == CHANGELOG else _version_lines(old, new, spellings)
        if problem:
            found.append(f"{path} (against {base}): {problem}")
    return found


def main(argv: list[str]) -> int:
    version, *files = argv
    found = differences(version, set(files))
    for difference in found:
        print(f"::error::{difference}")
    if not found:
        print("OK: only version strings and the changelog's layout moved")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
