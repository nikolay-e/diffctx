"""What stops a release: the glibc floor, the order of its jobs, the stable commit and the release text.

The stable-commit cases run `cd.yml`'s own release steps on a copy of the files a
release moves, tagged as a candidate, so a step that rewrites more than a version
string fails here and not on release day.
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

import pytest
import yaml

PROJECT_ROOT = Path(__file__).parent.parent


def _workflow(name: str) -> dict:
    return yaml.safe_load((PROJECT_ROOT / ".github/workflows" / name).read_text(encoding="utf-8"))


def _script(relative: str, *args: str, cwd: Path = PROJECT_ROOT, stdin: str = "") -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(PROJECT_ROOT / relative), *args],
        cwd=cwd,
        input=stdin,
        capture_output=True,
        encoding="utf-8",
        check=False,
    )


def _dyn_syms(*references: str) -> str:
    return "".join(
        f"{number:6}: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND {reference} (2)\n"
        for number, reference in enumerate(references, start=1)
    )


def _floor_check(listing: str) -> subprocess.CompletedProcess[str]:
    return _script(".github/scripts/glibc-floor.py", "2.35", stdin=listing)


class TestTheGlibcFloor:
    def test_a_binary_at_the_floor_passes(self):
        result = _floor_check(_dyn_syms("memcpy@GLIBC_2.14", "hypot@GLIBC_2.35"))
        assert result.returncode == 0, result.stdout + result.stderr

    def test_a_newer_symbol_fails_and_is_named(self):
        result = _floor_check(_dyn_syms("memcpy@GLIBC_2.14", "pidfd_getpid@GLIBC_2.39"))
        assert result.returncode == 1
        assert "pidfd_getpid asks for GLIBC_2.39" in result.stdout
        assert "memcpy" not in result.stdout

    def test_an_empty_list_is_a_binary_that_was_not_read(self):
        assert _floor_check("").returncode == 1


class TestTheOrderOfTheJobs:
    def test_nothing_is_published_before_the_binaries_are_built(self):
        assert "build-binaries" in _workflow("cd.yml")["jobs"]["publish-to-pypi"]["needs"]

    def test_the_x86_64_binary_is_built_where_the_floor_holds_and_is_checked(self):
        build = _workflow("cd.yml")["jobs"]["build-binaries"]
        runners = {cell["target"]: cell["runner"] for cell in build["strategy"]["matrix"]["include"]}
        assert runners["x86_64-unknown-linux-gnu"] == "ubuntu-22.04"
        [check] = [step for step in build["steps"] if "glibc-floor.py" in step.get("run", "")]
        assert "glibc-floor.py 2.35" in check["run"]
        # `shell: bash` is what turns pipefail on: a failed readelf then fails the step.
        assert check["shell"] == "bash"

    def test_only_a_rehearsal_gets_past_a_stable_release_unlike_its_candidate(self):
        steps = _workflow("cd.yml")["jobs"]["prepare-version"]["steps"]
        tolerated = {step["name"]: step["continue-on-error"] for step in steps if "continue-on-error" in step}
        assert tolerated == {CHECK_STEP: "${{ inputs.build_only }}"}

    def test_issues_close_only_after_every_channel_agrees(self):
        jobs = _workflow("cd.yml")["jobs"]
        verify, close = jobs["verify-channels"], jobs["close-released-issues"]
        assert "verify-channels" in close["needs"]
        assert verify["if"] == close["if"]
        assert {*close["needs"]} - {"verify-channels"} == {*verify["needs"]}

    def test_the_parity_workflow_gets_what_its_job_asks_for(self):
        caller = _workflow("cd.yml")["jobs"]["verify-channels"]
        called = _workflow("channel-parity.yml")
        assert caller["uses"] == "./.github/workflows/channel-parity.yml"
        assert caller["permissions"] == called["jobs"]["parity"]["permissions"]
        assert set(caller["with"]) == set(called["on"]["workflow_call"]["inputs"])
        steps = called["jobs"]["parity"]["steps"]
        assert steps[0]["with"]["ref"] == "${{ inputs.ref }}"
        [expect] = [step for step in steps if step.get("id") == "expect"]
        assert expect["env"]["INPUT_VERSION"] == "${{ inputs.expect_version }}"


RELEASE_STEPS = (
    "Set version in version.py and pyproject.toml",
    "Move the user pins to the release",
    "Roll the CHANGELOG [Unreleased] section into the release",
    "Commit version bump (locally only, no push yet)",
)
CHECK_STEP = "A stable release is its last candidate"


def _environment(**extra: str) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_NOSYSTEM="1",
        GIT_AUTHOR_NAME="t",
        GIT_AUTHOR_EMAIL="t@example.com",
        GIT_COMMITTER_NAME="t",
        GIT_COMMITTER_EMAIL="t@example.com",
        PATH=os.pathsep.join([str(Path(sys.executable).parent), env.get("PATH", "")]),
        **extra,
    )
    return env


def _git(repo: Path, *args: str) -> None:
    subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True, env=_environment())


def _step(repo: Path, name: str, version: str = "9.0.0") -> subprocess.CompletedProcess[str]:
    """One `prepare-version` step, run the way the runner runs it."""
    job = _workflow("cd.yml")["jobs"]["prepare-version"]
    [run] = [step["run"] for step in job["steps"] if step.get("name") == name]
    env = _environment(VERSION=version, SEMVER=version, RELEASE_FILES=job["env"]["RELEASE_FILES"], GITHUB_OUTPUT=os.devnull)
    return subprocess.run(
        ["bash", "-eo", "pipefail", "-c", run], cwd=repo, env=env, capture_output=True, encoding="utf-8", check=False
    )


def _release(repo: Path) -> None:
    for name in RELEASE_STEPS:
        result = _step(repo, name)
        assert result.returncode == 0, f"{name}\n{result.stdout}{result.stderr}"


def _commit_all(repo: Path, message: str) -> None:
    _git(repo, "add", "-A")
    _git(repo, "commit", "-q", "-m", message)


@pytest.fixture(scope="module")
def candidate(tmp_path_factory) -> Path:
    repo = tmp_path_factory.mktemp("candidate") / "repo"
    files = _workflow("cd.yml")["jobs"]["prepare-version"]["env"]["RELEASE_FILES"].split()
    scripts = [f"scripts/release/{name}.py" for name in ("tree_version", "stable_commit", "release_notes")]
    for relative in [*files, *scripts]:
        (repo / relative).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(PROJECT_ROOT / relative, repo / relative)
    changelog = repo / "CHANGELOG.md"
    text = changelog.read_text(encoding="utf-8")
    changelog.write_text(text.replace("## [Unreleased]\n", "## [Unreleased]\n\n- Scratch entry.\n", 1), encoding="utf-8")
    _git(repo, "init", "-q", "-b", "main")
    _commit_all(repo, "base")
    subprocess.run(
        [sys.executable, "scripts/release/tree_version.py", "set", "9.0.0rc1"], cwd=repo, check=True, capture_output=True
    )
    _commit_all(repo, "Release version 9.0.0-rc.1")
    _git(repo, "tag", "-a", "v9.0.0-rc.1", "-m", "candidate")
    return repo


@pytest.fixture(scope="module")
def stable(candidate, tmp_path_factory) -> Path:
    repo = tmp_path_factory.mktemp("stable") / "repo"
    shutil.copytree(candidate, repo)
    _release(repo)
    return repo


@pytest.mark.skipif(sys.platform == "win32", reason="the steps are bash and run on a Linux runner")
class TestAStableReleaseIsItsLastCandidate:
    def test_the_release_commit_of_the_workflow_s_own_steps_is_accepted(self, stable):
        result = _step(stable, CHECK_STEP)
        assert result.returncode == 0, result.stdout + result.stderr
        assert "OK: only version strings" in result.stdout

    @pytest.mark.parametrize(
        ("path", "old", "new", "said"),
        [
            ("extra.py", None, "x = 1\n", "extra.py (against v9.0.0-rc.1): is not a file a release moves"),
            ("plugin/hooks/diffctx-impact.sh", None, "true\n", "lines were added or removed"),
            ("CHANGELOG.md", "Scratch entry.", "Another entry.", "an entry changed: '- Another entry.'"),
        ],
        ids=["an extra file", "an extra line", "an edited changelog entry"],
    )
    def test_anything_beyond_a_version_is_refused(self, stable, tmp_path, path, old, new, said):
        repo = tmp_path / "repo"
        shutil.copytree(stable, repo)
        target = repo / path
        text = target.read_text(encoding="utf-8") if target.exists() else ""
        assert old is None or old in text
        target.write_text(text + new if old is None else text.replace(old, new, 1), encoding="utf-8")
        _commit_all(repo, "edit")

        result = _step(repo, CHECK_STEP)

        assert result.returncode == 1, result.stdout + result.stderr
        assert said in result.stdout

    def test_a_released_candidate_without_its_tag_is_refused(self, candidate, tmp_path):
        repo = tmp_path / "repo"
        shutil.copytree(candidate, repo)
        _git(repo, "tag", "-d", "v9.0.0-rc.1")
        _release(repo)

        result = _step(repo, CHECK_STEP)

        assert result.returncode != 0
        assert "its tag is not here" in result.stderr


@pytest.mark.skipif(sys.platform == "win32", reason="channel-parity is bash and runs on a Linux runner")
class TestAFailedListingIsNotAnEmptyOne:
    @pytest.mark.parametrize(
        ("listing", "verdict"),
        [
            ("exit 128", "FAIL release tags off main: got 'check failed', expected ''"),
            ("", "ok   release tags off main: "),
            ("printf 'v1\\nv2\\n'", "FAIL release tags off main: got 'v1 v2', expected ''"),
        ],
        ids=["the listing fails", "no tag is off main", "two tags are"],
    )
    def test_release_tags_off_main(self, tmp_path, listing, verdict):
        scripts, stubs = tmp_path / ".github/scripts", tmp_path / "bin"
        scripts.mkdir(parents=True)
        stubs.mkdir()
        (scripts / "release-tags.sh").write_text(f"{listing}\n", encoding="utf-8")
        (scripts / "unpublished-release-tags.sh").write_text("", encoding="utf-8")
        for command in ("gh", "curl", "npm"):
            (stubs / command).write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
            (stubs / command).chmod(0o755)
        env = _environment(
            VERSIONS="9.0.0",
            REPO="example/example",
            REPORT=str(tmp_path / "parity.md"),
            GITHUB_OUTPUT=os.devnull,
            GITHUB_STEP_SUMMARY=os.devnull,
        )
        env["PATH"] = os.pathsep.join([str(stubs), env["PATH"]])

        result = subprocess.run(
            ["bash", str(PROJECT_ROOT / ".github/scripts/channel-parity.sh")],
            cwd=tmp_path,
            env=env,
            capture_output=True,
            encoding="utf-8",
            check=False,
        )

        assert verdict in result.stdout.splitlines(), result.stdout + result.stderr


ASSETS = [
    f"diffctx-9.0.0-rc.1-{target}"
    for target in (
        "aarch64-apple-darwin.tar.gz",
        "aarch64-pc-windows-msvc.zip",
        "aarch64-unknown-linux-gnu.tar.gz",
        "x86_64-apple-darwin.tar.gz",
        "x86_64-pc-windows-msvc.zip",
        "x86_64-unknown-linux-gnu.tar.gz",
    )
]
FAKE_CURL = """#!/bin/sh
for url; do :; done
case "$url" in
  *registry.npmjs.org*) cat "$SERVED/npm.tgz";;
  *manifests*) cat "$SERVED/index.json";;
  *token*) echo '{"token": "t"}';;
  *) exit 22;;
esac
"""
FAKE_GH = """#!/bin/sh
case "$1 $2" in
  "release view") echo false;;
  "api "*) cat "$SERVED/digests";;
esac
"""


@pytest.mark.skipif(sys.platform == "win32", reason="channel-parity is bash and runs on a Linux runner")
class TestACandidateIsHeldToWhatItsChannelsServe:
    def _parity(self, tmp_path, changed="", platforms=("amd64", "arm64")):
        served, stubs = tmp_path / "served", tmp_path / "bin"
        served.mkdir()
        stubs.mkdir()
        digests = {asset: hashlib.sha256(asset.encode()).hexdigest() for asset in ASSETS}
        (served / "digests").write_text("".join(f"{a}={d}\n" for a, d in digests.items()), encoding="utf-8")
        checksums = json.dumps(digests | ({changed: "0" * 64} if changed else {})).encode()
        with tarfile.open(served / "npm.tgz", "w:gz") as package:
            entry = tarfile.TarInfo("package/checksums.json")
            entry.size = len(checksums)
            package.addfile(entry, io.BytesIO(checksums))
        index = [{"platform": {"os": "linux", "architecture": a}} for a in platforms]
        unknown = {"platform": {"os": "unknown", "architecture": "unknown"}}
        (served / "index.json").write_text(json.dumps({"manifests": [*index, unknown]}), encoding="utf-8")
        for command, body in (
            ("curl", FAKE_CURL),
            ("gh", FAKE_GH),
            ("npm", '#!/bin/sh\n[ "$2" = diffctx@next ] && echo 9.0.0-rc.1\n'),
        ):
            (stubs / command).write_text(body, encoding="utf-8")
            (stubs / command).chmod(0o755)
        env = _environment(
            VERSIONS="9.0.0-rc.1",
            REPO="example/example",
            REPORT=str(tmp_path / "parity.md"),
            GITHUB_OUTPUT=os.devnull,
            GITHUB_STEP_SUMMARY=os.devnull,
            SERVED=str(served),
        )
        env["PATH"] = os.pathsep.join([str(stubs), env["PATH"]])
        run = subprocess.run(
            ["bash", ".github/scripts/channel-parity.sh"],
            cwd=PROJECT_ROOT,
            env=env,
            capture_output=True,
            encoding="utf-8",
            check=False,
        )
        return [line.split(":")[0] for line in run.stdout.splitlines()]

    def test_what_agrees_is_ok_under_the_candidate_s_own_names(self, tmp_path):
        said = self._parity(tmp_path)
        for held in ("npm checksums.json of 9.0.0-rc.1 = release asset digests", "npm next", "ghcr.io/example/example"):
            assert f"ok   {held}" in said, said
        assert not [line for line in said if "latest" in line or "Scoop" in line], said

    def test_a_changed_digest_and_a_missing_platform_are_red(self, tmp_path):
        said = self._parity(tmp_path, changed=ASSETS[2], platforms=("amd64",))
        assert "FAIL npm checksums.json of 9.0.0-rc.1 = release asset digests" in said, said
        assert "FAIL ghcr.io/example/example" in said, said
        assert "FAIL docker.io/nikolajer/diffctx" in said, said


CHANGELOG = """# Changelog

## [Unreleased]

- Next.

## [9.1.0] - 2026-01-02

### Added

## [9.0.0] - 2026-01-01

- First.

[Unreleased]: https://example.com/compare/v9.0.0...HEAD
"""


class TestTheReleaseText:
    @staticmethod
    def _notes(tmp_path: Path, version: str) -> subprocess.CompletedProcess[str]:
        (tmp_path / "CHANGELOG.md").write_text(CHANGELOG, encoding="utf-8")
        return _script("scripts/release/release_notes.py", version, cwd=tmp_path)

    @pytest.mark.parametrize(("version", "text"), [("9.0.0", "- First."), ("9.2.0rc1", "- Next.")])
    def test_a_version_takes_its_own_section_and_a_candidate_takes_unreleased(self, tmp_path, version, text):
        result = self._notes(tmp_path, version)
        assert result.returncode == 0, result.stderr
        assert result.stdout.strip() == text

    @pytest.mark.parametrize(("version", "said"), [("9.2.0", "has no ## [9.2.0] section"), ("9.1.0", "is empty")])
    def test_a_missing_or_empty_section_is_refused(self, tmp_path, version, said):
        result = self._notes(tmp_path, version)
        assert result.returncode == 1
        assert said in result.stderr
