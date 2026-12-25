"""The text of a GitHub release: the version's section of CHANGELOG.md.

A candidate leaves the changelog alone, so its section is [Unreleased].
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

from tree_version import is_prerelease

# GitHub refuses a longer release body, and would do so after PyPI has the version.
_LIMIT = 125_000


def section(changelog: str, version: str) -> str:
    name = "Unreleased" if is_prerelease(version) else version
    heading = re.search(rf"(?m)^## \[{re.escape(name)}\].*$", changelog)
    if heading is None:
        raise SystemExit(f"::error::CHANGELOG.md has no ## [{name}] section")
    rest = changelog[heading.end() :]
    end = re.search(r"(?m)^(## |\[(Unreleased|\d[0-9A-Za-z.-]*)\]: )", rest)
    body = rest[: end.start() if end else None].strip()
    if all(not line.strip() or line.startswith("#") for line in body.splitlines()):
        raise SystemExit(f"::error::the ## [{name}] section of CHANGELOG.md is empty")
    if len(body) > _LIMIT:
        raise SystemExit(f"::error::the ## [{name}] section is {len(body)} characters, GitHub takes {_LIMIT}")
    return body + "\n"


if __name__ == "__main__":
    sys.stdout.buffer.write(section(Path("CHANGELOG.md").read_text(encoding="utf-8"), sys.argv[1]).encode("utf-8"))
