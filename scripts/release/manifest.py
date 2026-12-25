#!/usr/bin/env python3
"""The traceability of a release: which issues its commits name, and whether the trackers agree.

    manifest.py --from v1.20.0 --to <sha> [--out DIR] [--repo-dir PATH]

Writes `release-manifest.json` (every `fj#N` / `gh#N` a commit message in `from..to` names, with each issue's state and
labels as its tracker reports them) and `traceability.json`, the evidence of the `traceability` gate:

- `issues`: how many issues the range names;
- `unlisted`: open issues labelled `fixed-unreleased` that no commit in the range names;
- `unlabelled`: issues a `fix` commit names that are neither labelled `fixed-unreleased` nor closed.

A commit "says it fixes" an issue when its subject is a conventional `fix`: the repository's commits never carry a
closing keyword. An issue its tracker cannot be asked about is listed as `unreadable`, and `unlabelled` is then left
out. The Forgejo token comes from the login Keychain only; GitHub's from `GH_TOKEN` or the signed-in `gh`.
`--out` defaults to `~/diffctx-evidence/evidence/<sha>/`.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

from tracker import DEFAULT_REPO, LABEL, UNREACHABLE, Tracker

EVIDENCE_ROOT = Path("~/diffctx-evidence/evidence").expanduser()
REF = re.compile(r"\b(fj|gh)#(\d+)\b")
FIX_SUBJECT = re.compile(r"^fix(\([^)]*\))?!?:")
KIND = {"gh": "github", "fj": "forgejo"}
RECORD, FIELD = "\x1e", "\x1f"


class Reader(Tracker):
    def issue(self, number: int) -> dict[str, Any] | None:
        """One issue or pull request as the tracker reports it; None when the tracker will not say."""
        try:
            return self._call("GET", f"issues/{number}")
        except SystemExit as refusal:
            if refusal.code == UNREACHABLE:
                raise
            return None


def git(repo: Path, *args: str) -> str:
    done = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, check=False)
    if done.returncode:
        raise SystemExit(f"git {' '.join(args[:2])} failed: {done.stderr.strip()[:300]}")
    return done.stdout


def range_commits(repo: Path, start: str, end: str) -> list[dict[str, str]]:
    log = git(repo, "log", f"--format={RECORD}%H{FIELD}%s{FIELD}%B", f"{start}..{end}")
    commits = []
    for record in filter(None, log.split(RECORD)):
        sha, subject, body = record.split(FIELD, 2)
        commits.append({"sha": sha.strip(), "subject": subject, "body": body})
    return commits


def named_issues(commits: list[dict[str, str]]) -> dict[tuple[str, int], dict[str, Any]]:
    """(kind, number) -> the commits that name it, and whether any of them is a fix."""
    named: dict[tuple[str, int], dict[str, Any]] = {}
    for commit in commits:
        for prefix, number in {(m[1], int(m[2])) for m in REF.finditer(commit["subject"] + "\n" + commit["body"])}:
            entry = named.setdefault((KIND[prefix], number), {"commits": [], "fix": False})
            entry["commits"].append(commit["sha"][:12])
            entry["fix"] = entry["fix"] or bool(FIX_SUBJECT.match(commit["subject"]))
    return named


def forge_token() -> str:
    """The token itself from DIFFCTX_FORGE_TOKEN, else the Keychain item DIFFCTX_FORGE_KEYCHAIN_SERVICE names."""
    if token := os.environ.get("DIFFCTX_FORGE_TOKEN", "").strip():
        return token
    service = os.environ.get("DIFFCTX_FORGE_KEYCHAIN_SERVICE", "")
    if not service:
        raise SystemExit("set DIFFCTX_FORGE_TOKEN, or DIFFCTX_FORGE_KEYCHAIN_SERVICE to a Keychain service name")
    done = subprocess.run(["security", "find-generic-password", "-s", service, "-w"], capture_output=True, text=True, check=False)
    if done.returncode or not done.stdout.strip():
        raise SystemExit(f"no {service} in the login Keychain")
    return done.stdout.strip()


def github_token() -> str | None:
    done = subprocess.run(["gh", "auth", "token"], capture_output=True, text=True, check=False)
    return done.stdout.strip() or None


def forgejo_api_url(repo: Path, given: str | None) -> str:
    """The address given, else the API of the host `origin` points at: no host is written here."""
    if given:
        return given
    origin = urlparse(git(repo, "remote", "get-url", "origin").strip())
    if origin.scheme not in ("http", "https") or not origin.netloc:
        raise SystemExit("origin is not an http(s) remote: pass --forgejo-api-url")
    return f"{origin.scheme}://{origin.netloc}/api/v1"


def trackers_for(repo: Path, github_url: str | None, forgejo_url: str | None) -> dict[str, Reader]:
    github = Tracker.configured("github", DEFAULT_REPO, github_url)
    github_reader = Reader("github", DEFAULT_REPO, github.api_url, github.token or github_token())
    return {
        "github": github_reader,
        "forgejo": Reader("forgejo", DEFAULT_REPO, forgejo_api_url(repo, forgejo_url), forge_token()),
    }


def ref(issue: dict[str, Any]) -> str:
    return f"{issue['tracker']}#{issue['number']}"


def trace(
    named: dict[tuple[str, int], dict[str, Any]], trackers: dict[str, Reader]
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    issues = []
    for (kind, number), entry in sorted(named.items()):
        found = trackers[kind].issue(number)
        state = {"state": found["state"], "labels": sorted(label["name"] for label in found.get("labels", []))} if found else {}
        issues.append(
            {"tracker": kind, "number": number, "pull_request": bool(found and "pull_request" in found), **state, **entry}
        )
    labelled = {(kind, issue["number"]) for kind, tracker in trackers.items() for issue in tracker.labelled_issues(LABEL)}
    unreadable = [i for i in issues if "state" not in i]
    unlisted = sorted(f"{kind}#{number}" for kind, number in labelled - set(named))
    unlabelled = [ref(i) for i in issues if i["fix"] and i.get("state") == "open" and LABEL not in i["labels"]]
    counts: dict[str, Any] = {"issues": len(issues), "unlisted": len(unlisted), "unlisted_issues": unlisted}
    if not any(i["fix"] for i in unreadable):
        counts |= {"unlabelled": len(unlabelled), "unlabelled_issues": unlabelled}
    if unreadable:
        counts["unreadable"] = [ref(i) for i in unreadable]
    return issues, counts


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--from", dest="start", required=True, help="the previous release tag")
    parser.add_argument("--to", dest="end", required=True, help="the commit measured")
    parser.add_argument("--out", type=Path, help="default: ~/diffctx-evidence/evidence/<sha>/")
    parser.add_argument("--repo-dir", type=Path, default=Path.cwd())
    parser.add_argument("--gate", action="store_true", help="exit 1 when an issue labelled fixed-unreleased is unlisted")
    parser.add_argument("--github-api-url", help="default: GITHUB_API_URL, else api.github.com")
    parser.add_argument("--forgejo-api-url", help="default: the API of the host origin points at")
    options = parser.parse_args(argv)
    sha = git(options.repo_dir, "rev-parse", "--verify", f"{options.end}^{{commit}}").strip()
    commits = range_commits(options.repo_dir, options.start, sha)
    trackers = trackers_for(options.repo_dir, options.github_api_url, options.forgejo_api_url)
    issues, counts = trace(named_issues(commits), trackers)
    out = options.out or EVIDENCE_ROOT / sha
    out.mkdir(parents=True, exist_ok=True)
    manifest = {"sha": sha, "from": options.start, "commits": len(commits), "issues": issues}
    for name, payload in (
        ("release-manifest.json", manifest),
        ("traceability.json", {"sha": sha, "from": options.start, **counts}),
    ):
        (out / name).write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(out / name)
    if options.gate and counts["unlisted"]:
        print(f"labelled {LABEL} and named by no commit: {' '.join(counts['unlisted_issues'])}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
