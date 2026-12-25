"""The release traceability manifest over a real git range and stand-in trackers.

The two trackers are outside our control: a local HTTP server stands in for GitHub and Forgejo, keeps real issues and
answers in their shape (page parameters, pull requests listed among GitHub's issues). The git range is a real repository
built in a temporary directory.
"""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import pytest

RELEASE = Path(__file__).parent.parent / "scripts" / "release"
LABEL = "fixed-unreleased"
REPO = "nikolay-e/diffctx"


def _load():
    sys.path.insert(0, str(RELEASE))
    try:
        spec = importlib.util.spec_from_file_location("release_manifest", RELEASE / "manifest.py")
        module = importlib.util.module_from_spec(spec)
        sys.modules["release_manifest"] = module
        spec.loader.exec_module(module)
    finally:
        sys.path.remove(str(RELEASE))
    return module


manifest = _load()


def issue(number, state="open", labels=(), pull_request=False):
    row = {"number": number, "state": state, "labels": [{"name": name} for name in labels]}
    if pull_request:
        row["pull_request"] = {}
    return row


class FakeTrackers(ThreadingHTTPServer):
    """GitHub under /github and Forgejo under /forgejo, one repository each."""

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.issues = {"github": {}, "forgejo": {}}
        self.requests = []

    def add(self, kind, row):
        self.issues[kind][row["number"]] = row

    def url(self, kind):
        return f"http://127.0.0.1:{self.server_address[1]}/{kind}"


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        parsed = urlparse(self.path)
        kind, _, rest = parsed.path.lstrip("/").partition("/")
        parts = rest.split("/")
        assert parts[:3] == ["repos", "nikolay-e", "diffctx"] and parts[3] == "issues", self.path
        query = {k: v[0] for k, v in parse_qs(parsed.query).items()}
        self.server.requests.append((kind, self.path, self.headers.get("Authorization")))
        if len(parts) == 5:
            row = self.server.issues[kind].get(int(parts[4]))
            return self._send(row or {"message": "not found"}, 200 if row else 404)
        rows = [
            r
            for r in self.server.issues[kind].values()
            if r["state"] == query["state"] and query["labels"] in [label["name"] for label in r["labels"]]
        ]
        self._send(sorted(rows, key=lambda r: r["number"]) if query["page"] == "1" else [])

    def _send(self, payload, status=200):
        body = json.dumps(payload).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


@pytest.fixture
def trackers():
    server = FakeTrackers()
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    yield server
    server.shutdown()
    server.server_close()
    thread.join()


def git(repo: Path, *args: str) -> str:
    done = subprocess.run(
        ["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", *args],
        capture_output=True,
        text=True,
        check=True,
    )
    return done.stdout.strip()


@pytest.fixture
def history(tmp_path) -> Path:
    """A tag, then four commits: gh#1 and gh#3 and fj#4 fixed, fj#2 a feature, gh#5 only a test."""
    repo = tmp_path / "repo"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    for number, (subject, body) in enumerate(
        [
            ("chore: before the release (gh#900)", ""),
            ("fix: the first (gh#1)", ""),
            ("feat: a feature (fj#2) (#77)", "mentions gh#1 again and a bare #12"),
            ("fix(scope)!: the third (gh#3)", "also fj#4"),
            ("test: only a test (gh#5)", ""),
        ]
    ):
        (repo / "f.txt").write_text(f"{number}\n", encoding="utf-8")
        git(repo, "add", "f.txt")
        git(repo, "commit", "-q", "-m", subject, "-m", body or "-")
        if number == 0:
            git(repo, "tag", "v1.0.0")
    return repo


def seed(trackers: FakeTrackers) -> None:
    trackers.add("github", issue(1))
    trackers.add("github", issue(3, labels=(LABEL, "bug")))
    trackers.add("github", issue(5))
    trackers.add("github", issue(9, labels=(LABEL,)))
    trackers.add("forgejo", issue(2))
    trackers.add("forgejo", issue(4, state="closed"))


def run(history: Path, trackers: FakeTrackers, out: Path, monkeypatch, *extra: str) -> int:
    monkeypatch.setenv("GH_TOKEN", "gh-secret")
    monkeypatch.setattr(manifest, "forge_token", lambda: "fj-secret")
    return manifest.main(
        [
            "--from",
            "v1.0.0",
            "--to",
            "HEAD",
            "--out",
            str(out),
            "--repo-dir",
            str(history),
            "--github-api-url",
            trackers.url("github"),
            "--forgejo-api-url",
            trackers.url("forgejo"),
            *extra,
        ]
    )


class TestRefs:
    def test_only_tracker_prefixed_numbers_in_the_range_are_named(self, history):
        named = manifest.named_issues(manifest.range_commits(history, "v1.0.0", "HEAD"))
        assert sorted(named) == [("forgejo", 2), ("forgejo", 4), ("github", 1), ("github", 3), ("github", 5)]

    def test_a_fix_subject_makes_its_issue_a_fixed_one_and_a_repeat_does_not_undo_it(self, history):
        named = manifest.named_issues(manifest.range_commits(history, "v1.0.0", "HEAD"))
        assert {key: entry["fix"] for key, entry in named.items()} == {
            ("github", 1): True,
            ("forgejo", 2): False,
            ("github", 3): True,
            ("forgejo", 4): True,
            ("github", 5): False,
        }
        assert len(named[("github", 1)]["commits"]) == 2


class TestTraceability:
    def test_unlisted_and_unlabelled_are_counted_from_the_trackers(self, history, trackers, tmp_path, monkeypatch):
        seed(trackers)
        assert run(history, trackers, tmp_path / "out", monkeypatch) == 0
        sha = git(history, "rev-parse", "HEAD")
        trace = json.loads((tmp_path / "out" / "traceability.json").read_text("utf-8"))
        assert trace == {
            "sha": sha,
            "from": "v1.0.0",
            "issues": 5,
            "unlisted": 1,
            "unlisted_issues": ["github#9"],
            "unlabelled": 1,
            "unlabelled_issues": ["github#1"],
        }

    def test_the_gate_fails_on_a_labelled_issue_no_commit_names_and_names_it(
        self, history, trackers, tmp_path, monkeypatch, capsys
    ):
        seed(trackers)
        assert run(history, trackers, tmp_path / "out", monkeypatch, "--gate") == 1
        assert "github#9" in capsys.readouterr().err
        git(history, "commit", "-q", "--allow-empty", "-m", "chore: name the rest", "-m", "gh#9")
        assert run(history, trackers, tmp_path / "out", monkeypatch, "--gate") == 0

    def test_a_closed_fixed_issue_and_a_labelled_one_are_both_in_order(self, history, trackers, tmp_path, monkeypatch):
        seed(trackers)
        trackers.add("github", issue(1, labels=(LABEL,)))
        run(history, trackers, tmp_path / "out", monkeypatch)
        trace = json.loads((tmp_path / "out" / "traceability.json").read_text("utf-8"))
        assert trace["unlabelled"] == 0 and trace["unlisted"] == 1

    def test_the_manifest_lists_every_named_issue_with_its_state_and_labels(self, history, trackers, tmp_path, monkeypatch):
        seed(trackers)
        trackers.add("github", issue(3, state="closed", labels=(LABEL,), pull_request=True))
        run(history, trackers, tmp_path / "out", monkeypatch)
        document = json.loads((tmp_path / "out" / "release-manifest.json").read_text("utf-8"))
        assert document["sha"] == git(history, "rev-parse", "HEAD") and document["commits"] == 4
        by_ref = {(i["tracker"], i["number"]): i for i in document["issues"]}
        assert by_ref[("github", 3)]["state"] == "closed" and by_ref[("github", 3)]["pull_request"] is True
        assert by_ref[("github", 3)]["labels"] == [LABEL]
        assert by_ref[("forgejo", 4)]["state"] == "closed" and by_ref[("forgejo", 2)]["fix"] is False

    def test_an_issue_its_tracker_will_not_show_is_unreadable_and_unlabelled_is_left_out(
        self, history, trackers, tmp_path, monkeypatch
    ):
        seed(trackers)
        del trackers.issues["github"][1]
        run(history, trackers, tmp_path / "out", monkeypatch)
        trace = json.loads((tmp_path / "out" / "traceability.json").read_text("utf-8"))
        assert trace["unreadable"] == ["github#1"] and "unlabelled" not in trace and trace["unlisted"] == 1

    def test_a_tracker_that_does_not_answer_is_not_an_unreadable_issue(self, history, tmp_path, monkeypatch):
        gone = FakeTrackers()
        gone.server_close()
        monkeypatch.setattr("time.sleep", lambda _: None)
        with pytest.raises(SystemExit) as stopped:
            run(history, gone, tmp_path / "out", monkeypatch, "--gate")
        assert stopped.value.code == 75

    def test_an_unreadable_issue_no_fix_names_does_not_hide_unlabelled(self, history, trackers, tmp_path, monkeypatch):
        seed(trackers)
        del trackers.issues["github"][5]
        run(history, trackers, tmp_path / "out", monkeypatch)
        trace = json.loads((tmp_path / "out" / "traceability.json").read_text("utf-8"))
        assert trace["unreadable"] == ["github#5"] and trace["unlabelled"] == 1

    def test_each_tracker_gets_its_own_token_and_none_reaches_the_output(self, history, trackers, tmp_path, monkeypatch, capsys):
        seed(trackers)
        run(history, trackers, tmp_path / "out", monkeypatch)
        tokens = {kind: {auth for k, _, auth in trackers.requests if k == kind} for kind in ("github", "forgejo")}
        assert tokens == {"github": {"token gh-secret"}, "forgejo": {"token fj-secret"}}
        shown = capsys.readouterr()
        assert "secret" not in shown.out + shown.err
        assert "secret" not in "".join(p.read_text("utf-8") for p in (tmp_path / "out").iterdir())

    def test_the_default_folder_is_the_evidence_folder_of_the_sha(self, history, trackers, tmp_path, monkeypatch):
        seed(trackers)
        monkeypatch.setattr(manifest, "EVIDENCE_ROOT", tmp_path / "evidence")
        monkeypatch.setenv("GH_TOKEN", "gh-secret")
        monkeypatch.setattr(manifest, "forge_token", lambda: "fj-secret")
        argv = ["--from", "v1.0.0", "--to", "HEAD", "--repo-dir", str(history)]
        manifest.main([*argv, "--github-api-url", trackers.url("github"), "--forgejo-api-url", trackers.url("forgejo")])
        assert (tmp_path / "evidence" / git(history, "rev-parse", "HEAD") / "traceability.json").is_file()


class TestForgejoAddress:
    def test_it_is_the_api_of_the_host_origin_points_at(self, history):
        git(history, "remote", "add", "origin", "https://forge.example.org/owner/repo.git")
        assert manifest.forgejo_api_url(history, None) == "https://forge.example.org/api/v1"

    def test_an_address_given_wins(self, history):
        assert manifest.forgejo_api_url(history, "http://127.0.0.1:1/x") == "http://127.0.0.1:1/x"

    def test_an_ssh_origin_is_refused_not_guessed(self, history):
        git(history, "remote", "add", "origin", "git@forge.example.org:owner/repo.git")
        with pytest.raises(SystemExit, match="forgejo-api-url"):
            manifest.forgejo_api_url(history, None)


class TestForgeToken:
    def test_the_token_comes_from_the_environment(self, monkeypatch):
        monkeypatch.setenv("DIFFCTX_FORGE_TOKEN", " fj-secret ")
        assert manifest.forge_token() == "fj-secret"

    def test_without_either_variable_it_is_refused(self, monkeypatch):
        monkeypatch.delenv("DIFFCTX_FORGE_TOKEN", raising=False)
        monkeypatch.delenv("DIFFCTX_FORGE_KEYCHAIN_SERVICE", raising=False)
        with pytest.raises(SystemExit, match="DIFFCTX_FORGE_TOKEN"):
            manifest.forge_token()
