# tests/test_default_ignores.py
import sys

import pytest
import yaml

from diffctx import map_directory

from .conftest import run_diffctx_subprocess
from .utils import get_all_files_in_tree, load_yaml


def _get_pycache_filename(module_name: str) -> str:
    py_version = f"cpython-{sys.version_info.major}{sys.version_info.minor}"
    return f"{module_name}.{py_version}.pyc"


def test_default_python_ignores(temp_project, run_mapper_yaml):
    cache_dir = temp_project / "__pycache__"
    cache_dir.mkdir(exist_ok=True)
    pycache_file = _get_pycache_filename("module")
    (cache_dir / pycache_file).touch()

    # Create .pyc files in the root
    (temp_project / "module.pyc").touch()
    (temp_project / "module.pyo").touch()
    (temp_project / "module.pyd").touch()

    # Create .egg-info directory
    egg_info_dir = temp_project / "package.egg-info"
    egg_info_dir.mkdir(exist_ok=True)
    (egg_info_dir / "PKG-INFO").touch()

    # Create pytest cache
    pytest_cache_dir = temp_project / ".pytest_cache"
    pytest_cache_dir.mkdir(exist_ok=True)
    (pytest_cache_dir / "README.md").touch()

    # Create normal Python file that should be included
    (temp_project / "actual_module.py").touch()

    # Run diffctx and check results
    assert run_mapper_yaml([".", "-o", "directory_tree.yaml"])
    result = load_yaml(temp_project / "directory_tree.yaml")
    all_files = get_all_files_in_tree(result)

    # Check that Python cache files are ignored by default
    assert "__pycache__" not in all_files
    assert pycache_file not in all_files
    assert "module.pyc" not in all_files
    assert "module.pyo" not in all_files
    assert "module.pyd" not in all_files

    # Egg info should be ignored
    assert "package.egg-info" not in all_files
    assert "PKG-INFO" not in all_files

    # Pytest cache should be ignored
    assert ".pytest_cache" not in all_files

    # Regular Python files should be included
    assert "actual_module.py" in all_files


def test_git_directory_ignored(temp_project, run_mapper_yaml):
    # Create .git directory structure
    git_dir = temp_project / ".git"
    git_dir.mkdir(exist_ok=True)
    (git_dir / "HEAD").touch()
    (git_dir / "config").touch()

    # Create branches directory
    branches_dir = git_dir / "branches"
    branches_dir.mkdir(exist_ok=True)
    (branches_dir / "main").touch()

    # Create a normal file that should be included
    (temp_project / "README.md").touch()

    # Run diffctx and check results
    assert run_mapper_yaml([".", "-o", "directory_tree.yaml"])
    result = load_yaml(temp_project / "directory_tree.yaml")
    all_files = get_all_files_in_tree(result)

    # Check that .git directory and its contents are ignored
    assert ".git" not in all_files
    assert "HEAD" not in all_files
    assert "config" not in all_files
    assert "branches" not in all_files
    assert "main" not in all_files

    # Regular files should be included
    assert "README.md" in all_files


def test_default_private_key_ignores(temp_project, run_mapper_yaml):
    secrets = ["server.pem", "tls.key", "keystore.p12", "app.pfx", "app.jks", "id_rsa", "id_ed25519"]
    for secret in secrets:
        (temp_project / secret).write_text("private-key-material do-not-leak\n", encoding="utf-8")

    kept = ["id_rsa.pub", "config.py", ".env"]
    for f in kept:
        (temp_project / f).write_text("ok\n", encoding="utf-8")

    assert run_mapper_yaml([".", "-o", "directory_tree.yaml"])
    result = load_yaml(temp_project / "directory_tree.yaml")
    all_files = get_all_files_in_tree(result)

    for secret in secrets:
        assert secret not in all_files, secret

    for f in kept:
        assert f in all_files, f


def test_default_lockfile_ignores(temp_project, run_mapper_yaml):
    lockfiles = [
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lock",
        "bun.lockb",
        "deno.lock",
        "Pipfile.lock",
        "poetry.lock",
        "uv.lock",
        "pdm.lock",
        "Cargo.lock",
        "composer.lock",
        "Gemfile.lock",
        "flake.lock",
    ]
    for lockfile in lockfiles:
        (temp_project / lockfile).write_text("generated lock content\n", encoding="utf-8")

    kept = ["pyproject.toml", "package.json", "Cargo.toml"]
    for f in kept:
        (temp_project / f).write_text("real manifest\n", encoding="utf-8")

    assert run_mapper_yaml([".", "-o", "directory_tree.yaml"])
    result = load_yaml(temp_project / "directory_tree.yaml")
    all_files = get_all_files_in_tree(result)

    for lockfile in lockfiles:
        assert lockfile not in all_files, lockfile

    for f in kept:
        assert f in all_files, f


IGNORED_BY_DEFAULT = [
    ".svn/entries",
    ".hg/dirstate",
    "node_modules/lodash/index.js",
    "packages/app/node_modules/dep.js",
    ".npm/_cacache/index",
    "target/classes/App.class",
    ".gradle/caches/state",
    "bin/Debug/app.dll",
    "obj/project.assets.json",
    "vendor/github.com/mod.go",
    "dist/output.js",
    "build/output.js",
    "out/output.js",
    ".idea/workspace.xml",
    ".vscode/settings.json",
    ".DS_Store",
    "Thumbs.db",
    "venv/bin/python",
    ".venv/bin/python",
    ".tox/py39/log",
    ".nox/tests/log",
    "module.so",
    ".coverage",
    ".eggs/package.egg",
    ".pytest_cache/data",
    ".mypy_cache/data",
    ".ruff_cache/data",
]

# Names that only resemble a default: each stays, so a pattern widened to a prefix or a suffix goes red.
KEPT_LOOKALIKES = [
    "dist.txt",
    "builder/app.py",
    "targets/t.txt",
    "libfoo.socket",
    "coverage.txt",
    "my_cache/data.txt",
    "module.pyx",
    "build.gradle",
    "src/index.ts",
]

# The directories above an ignored name that no default names: the tree lists a directory that exists, empty.
LISTED_EMPTY_PARENTS = {"packages/app/node_modules/dep.js": {"packages", "app"}}


@pytest.mark.parametrize("ignored", IGNORED_BY_DEFAULT)
def test_default_ignores_hide_the_tool_and_build_litter_and_nothing_near_it(tmp_path, ignored):
    project = tmp_path / "project"
    for rel in [ignored, *KEPT_LOOKALIKES]:
        path = project / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("x\n", encoding="utf-8")

    names = get_all_files_in_tree(map_directory(project))

    kept_names = {"project"} | {part for rel in KEPT_LOOKALIKES for part in rel.split("/")}
    assert names == kept_names | LISTED_EMPTY_PARENTS.get(ignored, set())


def _project_with_every_ignore_layer(temp_project):
    (temp_project / ".gitignore").write_text("*.log\n", encoding="utf-8")
    (temp_project / ".diffctx" / "ignore").write_text("docs/\n", encoding="utf-8")
    (temp_project / "app.log").write_text("log line\n", encoding="utf-8")
    (temp_project / "node_modules").mkdir()
    (temp_project / "node_modules" / "dep.js").write_text("module.exports = 1\n", encoding="utf-8")
    (temp_project / "extra.ignore").write_text("src/\n", encoding="utf-8")


def _names(stdout):
    return get_all_files_in_tree(yaml.safe_load(stdout))


def test_no_ignores_shows_every_layer_the_defaults_hide(temp_project):
    _project_with_every_ignore_layer(temp_project)
    kept = run_diffctx_subprocess([".", "-f", "yaml", "-o", "-"], cwd=temp_project)
    shown = run_diffctx_subprocess([".", "-f", "yaml", "-o", "-", "--no-ignores"], cwd=temp_project)
    assert shown.returncode == 0, shown.stderr
    for name in ("app.log", "docs", "readme.md", "node_modules", "dep.js", ".git", "config"):
        assert name not in _names(kept.stdout), name
        assert name in _names(shown.stdout), name


def test_no_ignores_still_applies_a_custom_ignore_file(temp_project):
    _project_with_every_ignore_layer(temp_project)
    result = run_diffctx_subprocess([".", "-f", "yaml", "-o", "-", "--no-ignores", "-i", "extra.ignore"], cwd=temp_project)
    assert result.returncode == 0, result.stderr
    names = _names(result.stdout)
    assert "src" not in names
    assert "main.py" not in names
    assert "app.log" in names


@pytest.mark.parametrize(
    ("custom", "gone"),
    [("", {"module.pyc"}), ("*.log\n", {"module.pyc", "run.log"})],
    ids=["gitignore", "gitignore-and-custom"],
)
def test_without_the_defaults_only_the_written_rules_hide(tmp_path, custom, gone):
    project = tmp_path / "project"
    for rel in (".git/config", "__pycache__/module.pyc", "kept.pyc", "run.log", "main.py"):
        (project / rel).parent.mkdir(parents=True, exist_ok=True)
        (project / rel).write_text("x\n", encoding="utf-8")
    (project / ".gitignore").write_text("*.pyc\n!kept.pyc\n", encoding="utf-8")
    (tmp_path / "custom.ignore").write_text(custom, encoding="utf-8")

    names = get_all_files_in_tree(map_directory(project, no_default_ignores=True, ignore_file=tmp_path / "custom.ignore"))

    every = {"project", ".git", "config", "__pycache__", "module.pyc", "kept.pyc", "run.log", "main.py", ".gitignore"}
    assert names == every - gone
