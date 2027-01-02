# tests/conftest.py
import importlib.util
import logging
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import pytest

from tests.framework.profile_report import read_runs, summarize
from tests.framework.pygit2_backend import Pygit2Repo

PROJECT_ROOT = Path(__file__).parent.parent
SRC_DIR = PROJECT_ROOT / "src"

# Evaluation-only test files exercise `eval/` adapters which depend on
# `pebble` / `rank-bm25` — paper-track deps that the CLI release no longer
# pulls into [dev]. Skip collection when the deps aren't installed so the
# CLI test run stays green; evaluation developers install the deps explicitly.
# The CI cell that installs every extra sets DIFFCTX_REQUIRE_EXTRAS: a package
# missing there fails the run. An importorskip with a reason= names an optional
# package and still skips.
collect_ignore_glob: list[str] = []
if os.environ.get("DIFFCTX_REQUIRE_EXTRAS"):
    _importorskip = pytest.importorskip

    def _required(modname, *args, reason=None, **kwargs):
        return _importorskip(modname, *args, reason=reason, **kwargs) if reason else importlib.import_module(modname)

    pytest.importorskip = _required
elif importlib.util.find_spec("pebble") is None:
    collect_ignore_glob.extend(["eval/test_runner.py", "eval/test_splits.py", "eval/test_adapters.py"])

GITIGNORE = ".gitignore"

PROFILE_ENV = "DIFFCTX_PROFILE"
PROFILE_TAG_ENV = "DIFFCTX_PROFILE_TAG"
_owned_profile: Path | None = None


REPO_LOCATING_ENV = (
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
)


def scrub_repo_locating_env() -> None:
    # A git hook exports these. A test's `git add -A` in a temporary repository
    # that inherited GIT_INDEX_FILE wrote its files into the enclosing repository's index.
    for name in REPO_LOCATING_ENV:
        os.environ.pop(name, None)


def pytest_configure(config):
    scrub_repo_locating_env()
    # Every engine run of the session, in-process or a child, appends where its
    # time went; the session ends with the summary. Set before xdist starts its
    # workers, so they inherit it. An empty DIFFCTX_PROFILE turns it off.
    global _owned_profile
    if PROFILE_ENV not in os.environ and not hasattr(config, "workerinput"):
        fd, path = tempfile.mkstemp(prefix="diffctx-profile-", suffix=".jsonl")
        os.close(fd)
        os.environ[PROFILE_ENV] = path
        _owned_profile = Path(path)


def _marker_reason(mark) -> str:
    # `skip` takes its reason positionally too; `skipif` and `xfail` only as `reason=`.
    reason = mark.kwargs.get("reason") or (mark.args[0] if mark.name == "skip" and mark.args else "")
    return reason.strip() if isinstance(reason, str) else ""


def pytest_collection_modifyitems(items):
    # A skip nobody explains hides a dropped check; the reason is what a reader weighs.
    unreasoned = sorted(
        {
            item.nodeid
            for item in items
            for mark in item.iter_markers()
            if mark.name in {"skip", "skipif", "xfail"} and not _marker_reason(mark)
        }
    )
    if unreasoned:
        raise pytest.UsageError("skip/skipif/xfail without a reason= on: " + ", ".join(unreasoned))


@pytest.fixture(autouse=True)
def _profile_tag(monkeypatch, request):
    monkeypatch.setenv(PROFILE_TAG_ENV, request.node.nodeid)


def pytest_terminal_summary(terminalreporter, config):
    path = os.environ.get(PROFILE_ENV)
    if hasattr(config, "workerinput") or not path:
        return
    source = path if _owned_profile is None else f"set {PROFILE_ENV}=<file> to keep the raw lines"
    terminalreporter.write_sep("-", "diffctx profile")
    terminalreporter.write_line(summarize(read_runs(Path(path)), source=source))
    if _owned_profile is not None:
        _owned_profile.unlink(missing_ok=True)


_PROC_VERSION = Path("/proc/version")
IS_WSL = _PROC_VERSION.exists() and "microsoft" in _PROC_VERSION.read_text(errors="ignore").lower()


@pytest.fixture
def temp_project(tmp_path):
    temp_dir = tmp_path / "diffctx_test_project"
    temp_dir.mkdir()
    (temp_dir / "src").mkdir()
    (temp_dir / "src" / "main.py").write_text("def main():\n    print('hello')\n", encoding="utf-8")
    (temp_dir / "src" / "test.py").write_text("def test():\n    pass\n", encoding="utf-8")
    (temp_dir / "docs").mkdir()
    (temp_dir / "docs" / "readme.md").write_text("# Documentation\n", encoding="utf-8")
    (temp_dir / "output").mkdir()
    (temp_dir / ".git").mkdir()
    (temp_dir / ".git" / "config").write_text("git config file", encoding="utf-8")
    (temp_dir / GITIGNORE).write_text("*.pyc\n__pycache__/\n", encoding="utf-8")
    config_dir = temp_dir / ".diffctx"
    config_dir.mkdir()
    (config_dir / "ignore").write_text("output/\n.git/\n", encoding="utf-8")
    return temp_dir


@pytest.fixture
def run_mapper_yaml(monkeypatch, temp_project):
    def _run(args):
        # In-process harness for structure assertions: it pins yaml so
        # load_yaml() works, which is why it can say nothing about the CLI's
        # default format or file name — those go through run_diffctx_subprocess.
        if "-f" not in args and "--format" not in args:
            args = [*args, "-f", "yaml"]
        with monkeypatch.context() as m:
            m.chdir(temp_project)
            m.setattr(sys, "argv", ["diffctx", *args])
            try:
                from diffctx.cli import main

                main()
                return True
            except SystemExit as e:
                return e.code is None or e.code == 0

    return _run


def run_diffctx_subprocess(args, cwd=None, **kwargs):
    command = [sys.executable, "-m", "diffctx", *args]

    env = os.environ.copy()
    pythonpath = str(SRC_DIR)
    if "PYTHONPATH" in env:
        pythonpath = f"{pythonpath}{os.pathsep}{env['PYTHONPATH']}"
    env["PYTHONPATH"] = pythonpath

    if "env" in kwargs:
        env.update(kwargs["env"])
    kwargs["env"] = env

    if "capture_output" not in kwargs:
        kwargs["capture_output"] = True
    if "text" not in kwargs:
        kwargs["text"] = True
    if "encoding" not in kwargs:
        kwargs["encoding"] = "utf-8"
    if "errors" not in kwargs:
        kwargs["errors"] = "replace"

    return subprocess.run(command, cwd=cwd, **kwargs)


def _check_wsl_windows_path(path: Path) -> bool:
    if not IS_WSL:
        return False
    return "/mnt/" in str(path)


def _restore_permissions(paths_changed: list[Path], original_perms: dict[Path, int]) -> None:
    logging.debug(f"Cleaning up permissions for: {paths_changed}")
    for path in paths_changed:
        if not path.exists() or path not in original_perms:
            continue
        orig = original_perms[path]
        if orig is None:
            logging.warning(f"Original permissions for {path} were None, not restoring.")
            continue
        try:
            os.chmod(path, orig)
            logging.debug(f"Restored permissions for {path}")
        except OSError as e:
            logging.warning(f"Could not restore permissions for {path}: {e}")


@pytest.fixture
def set_perms():
    original_perms: dict[Path, int] = {}
    paths_changed: list[Path] = []

    def _set_perms(path: Path, perms: int):
        if sys.platform == "win32":
            pytest.skip("Permission tests skipped on Windows.")
        if _check_wsl_windows_path(path):
            pytest.skip(f"Permission tests skipped on Windows-mounted paths in WSL: {path}")
        if not path.exists():
            pytest.skip(f"Path does not exist, cannot set permissions: {path}")
        try:
            original_perms[path] = path.stat().st_mode
            paths_changed.append(path)
            os.chmod(path, perms)
            logging.debug(f"Set permissions {oct(perms)} for {path}")
        except OSError as e:
            pytest.skip(f"Could not set permissions on {path}: {e}. Skipping test.")

    yield _set_perms

    _restore_permissions(paths_changed, original_perms)


@pytest.fixture
def project_builder(tmp_path):
    class ProjectBuilder:
        def __init__(self, base_path: Path):
            self.root = base_path / "diffctx_test_project"
            self.root.mkdir()

        def add_file(self, path: str, content: str = "") -> Path:
            file_path = self.root / path
            file_path.parent.mkdir(parents=True, exist_ok=True)
            file_path.write_text(content, encoding="utf-8")
            return file_path

        def add_binary(self, path: str, content: bytes = b"\x00\x01\x02") -> Path:
            file_path = self.root / path
            file_path.parent.mkdir(parents=True, exist_ok=True)
            file_path.write_bytes(content)
            return file_path

        def add_dir(self, path: str) -> Path:
            dir_path = self.root / path
            dir_path.mkdir(parents=True, exist_ok=True)
            return dir_path

        def add_gitignore(self, patterns: list[str], subdir: str = "") -> Path:
            path = self.root / subdir / GITIGNORE if subdir else self.root / GITIGNORE
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("\n".join(patterns) + "\n", encoding="utf-8")
            return path

        def add_diffctx_ignore(self, patterns: list[str]) -> Path:
            config_dir = self.root / ".diffctx"
            config_dir.mkdir(exist_ok=True)
            path = config_dir / "ignore"
            path.write_text("\n".join(patterns) + "\n", encoding="utf-8")
            return path

        def create_nested(self, depth: int, files_per_level: int = 1) -> None:
            current = self.root
            for i in range(depth):
                current = current / f"level{i}"
                current.mkdir(exist_ok=True)
                for j in range(files_per_level):
                    (current / f"file{j}.txt").write_text(f"Content {i}-{j}", encoding="utf-8")

    return ProjectBuilder(tmp_path)


@pytest.fixture
def git_repo(tmp_path):
    repo_path = tmp_path / "git_test_repo"
    Pygit2Repo(repo_path)
    return repo_path
