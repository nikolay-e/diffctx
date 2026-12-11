from __future__ import annotations

from pathlib import Path

import pytest

import diffctx
from tests.framework.pygit2_backend import Pygit2Repo


def _repo_with_import_neighbour(tmp_path, ignore_patterns: str | None):
    """app.py is the only *changed* file across the two commits; neighbor.py is
    committed once and never touched again, so it can only ever enter the
    rendered output as neighbour context discovered because app.py imports it -
    never via the changed_files path (already filtered since #85)."""
    repo = Pygit2Repo(tmp_path / "repo")
    if ignore_patterns is not None:
        repo.add_file(".diffctx/ignore", ignore_patterns)
    repo.add_file("neighbor.py", "NEIGHBOR_MARKER_INITIAL = 1\n")
    repo.add_file(
        "app.py",
        "import neighbor\n\ndef use():\n    return neighbor.NEIGHBOR_MARKER_INITIAL\n",
    )
    repo.commit("initial")

    repo.add_file(
        "app.py",
        "import neighbor\n\ndef use():\n    return neighbor.NEIGHBOR_MARKER_INITIAL + 1\n",
    )
    repo.commit("change app only")
    return repo


def test_diff_context_excludes_diffctx_ignore_neighbour_file(tmp_path):
    """The discovery universe (candidate_files::collect_candidate_files) used to be
    filtered only by language, never by .diffctx/ignore or is_secret_path - unlike
    changed_files (pipeline::compute_scored_state). Because .diffctx/ignore is not a
    gitignore, neighbor.py was still listed by `git ls-files -z`, entered
    all_candidate_files, and was discovered (app.py imports it) and rendered as
    neighbour context even though the user explicitly excluded it. This test fails
    before the collect_candidate_files fix and passes after."""
    repo = _repo_with_import_neighbour(tmp_path, ignore_patterns="neighbor.py\n")

    rendered = diffctx.to_yaml(diffctx.build_diff_context(root_dir=repo.path, diff_range="HEAD~1"))
    assert "neighbor.py" not in rendered
    assert "app.py" in rendered


def test_diff_context_includes_neighbour_file_without_ignore_rule(tmp_path):
    """Control for the test above: with no .diffctx/ignore rule at all, the same
    import-driven discovery DOES surface neighbor.py as neighbour context - proving
    the assertion above exercises the ignore filter rather than a coincidentally
    empty/broken selection."""
    repo = _repo_with_import_neighbour(tmp_path, ignore_patterns=None)

    rendered = diffctx.to_yaml(diffctx.build_diff_context(root_dir=repo.path, diff_range="HEAD~1"))
    assert "neighbor.py" in rendered
    assert "NEIGHBOR_MARKER_INITIAL" in rendered


def test_diff_context_never_leaks_an_unchanged_secret_that_has_a_language(tmp_path):
    """`.npmrc` is a registered language file (ini), so only the secret-path
    admission keeps it out of the discovery universe: without it the file app.py
    names would render as neighbour context. A name with no language (id_rsa)
    would be excluded by the language lookup alone and prove nothing."""
    repo = Pygit2Repo(tmp_path / "repo")
    repo.add_file(".npmrc", "NPMRC_LEAK_MARKER\n")  # pragma: allowlist secret
    repo.add_file("app.py", "import os\n\nRC_PATH = '.npmrc'\n")
    repo.commit("initial")

    repo.add_file("app.py", "import os\n\nRC_PATH = '.npmrc'\nTOKEN = os.environ['T']\n")
    repo.commit("change app only")

    rendered = diffctx.to_yaml(diffctx.build_diff_context(root_dir=repo.path, diff_range="HEAD~1"))
    assert "app.py" in rendered
    assert "NPMRC_LEAK_MARKER" not in rendered


@pytest.mark.parametrize("full", [False, True])
def test_diff_context_excludes_changed_diffctx_ignored_file_in_all_roles(tmp_path, full):
    """#173 repro: a *changed, tracked* file excluded via .diffctx/ignore was
    dropped from changed_files but pulled back by the graph as a context chunk,
    content included. Asserts the excluded path appears in NO fragment in any
    role, for both the default and --full modes."""
    repo = Pygit2Repo(tmp_path / "repo")
    repo.add_file(".diffctx/ignore", "excluded.py\n")
    repo.add_file("keep.py", "import excluded\n\ndef use():\n    return excluded.value\n")
    repo.add_file("excluded.py", "value = 41  # EXCLUDED_CONTENT_MARKER\n")
    repo.commit("initial")

    repo.add_file("keep.py", "import excluded\n\ndef use():\n    return excluded.value + 1\n")
    repo.add_file("excluded.py", "value = 42  # EXCLUDED_CONTENT_MARKER\n")
    repo.commit("change both")

    rendered = diffctx.to_yaml(diffctx.build_diff_context(root_dir=repo.path, diff_range="HEAD~1", full=full))
    assert "excluded.py" not in rendered
    assert "EXCLUDED_CONTENT_MARKER" not in rendered
    assert "keep.py" in rendered


@pytest.mark.parametrize("refused", ["ignore_file", "whitelist_file", "no_default_ignores"])
def test_diff_mode_takes_no_custom_path_spec_layer(refused):
    # The engine applies .gitignore and .diffctx/ignore only; an argument that
    # promised a custom layer and silently dropped it would expose what the
    # caller meant to exclude, so the API has no such argument at all.
    with pytest.raises(TypeError, match=refused):
        diffctx.build_diff_context(root_dir=Path("."), diff_range="HEAD", **{refused: True})
