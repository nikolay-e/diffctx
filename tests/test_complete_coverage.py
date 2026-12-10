# tests/test_complete_coverage.py
import sys

import pytest

from diffctx import map_directory

from .utils import find_node_by_path, get_all_files_in_tree


class TestPythonAPIEdgeCases:
    def test_nonexistent_directory(self, tmp_path):
        nonexistent = tmp_path / "does_not_exist"
        with pytest.raises((FileNotFoundError, ValueError, SystemExit)):
            map_directory(nonexistent)


class TestIgnorePatternEdgeCases:
    def test_negation_with_no_default_ignores(self, tmp_path):
        project = tmp_path / "project"
        project.mkdir()

        (project / "__pycache__").mkdir()
        (project / "__pycache__" / "module.pyc").write_text("bytecode", encoding="utf-8")
        (project / "important.pyc").write_text("important", encoding="utf-8")
        (project / ".gitignore").write_text("*.pyc\n!important.pyc\n", encoding="utf-8")
        (project / "main.py").write_text("print('hello')", encoding="utf-8")

        tree = map_directory(project, no_default_ignores=True)
        names = get_all_files_in_tree(tree)

        assert "__pycache__" in names
        assert "important.pyc" in names
        assert "main.py" in names

    def test_trailing_slash_directory_pattern(self, tmp_path):
        project = tmp_path / "project"
        project.mkdir()

        (project / "logs").mkdir()
        (project / "logs" / "app.log").write_text("log entry", encoding="utf-8")
        logs_file = project / "logs.txt"
        logs_file.write_text("not a directory", encoding="utf-8")

        (project / ".gitignore").write_text("logs/\n", encoding="utf-8")

        tree = map_directory(project)
        names = get_all_files_in_tree(tree)

        assert "logs" not in names
        assert "logs.txt" in names

    def test_pattern_matches_exact_name(self, tmp_path):
        project = tmp_path / "project"
        project.mkdir()

        (project / "temp").mkdir()
        (project / "temp" / "data.txt").write_text("data", encoding="utf-8")
        (project / "temp.txt").write_text("temp file", encoding="utf-8")

        (project / ".gitignore").write_text("temp\n", encoding="utf-8")

        tree = map_directory(project)
        names = get_all_files_in_tree(tree)

        assert "temp" not in names
        assert "data.txt" not in names
        assert "temp.txt" in names

    def test_pattern_with_spaces(self, tmp_path):
        project = tmp_path / "project"
        project.mkdir()

        spaced_file = project / "my file.txt"
        spaced_file.write_text("content with spaces", encoding="utf-8")
        (project / "myfile.txt").write_text("no spaces", encoding="utf-8")

        (project / ".gitignore").write_text("my file.txt\n", encoding="utf-8")

        tree = map_directory(project)
        names = get_all_files_in_tree(tree)

        assert "my file.txt" not in names
        assert "myfile.txt" in names

    def test_comment_lines_ignored(self, tmp_path):
        project = tmp_path / "project"
        project.mkdir()

        (project / "file.txt").write_text("content", encoding="utf-8")
        (project / "ignored.log").write_text("log", encoding="utf-8")

        (project / ".gitignore").write_text("# This is a comment\n*.log\n# Another comment\n", encoding="utf-8")

        tree = map_directory(project)
        names = get_all_files_in_tree(tree)

        assert "file.txt" in names
        assert "ignored.log" not in names

    def test_empty_lines_ignored(self, tmp_path):
        project = tmp_path / "project"
        project.mkdir()

        (project / "file.txt").write_text("content", encoding="utf-8")
        (project / "ignored.log").write_text("log", encoding="utf-8")

        (project / ".gitignore").write_text("\n\n*.log\n\n", encoding="utf-8")

        tree = map_directory(project)
        names = get_all_files_in_tree(tree)

        assert "file.txt" in names
        assert "ignored.log" not in names


class TestContentPlaceholders:
    def test_binary_file_placeholder(self, tmp_path):
        project = tmp_path / "project"
        project.mkdir()

        binary_file = project / "binary.bin"
        binary_file.write_bytes(b"text\x00binary\x00data")

        tree = map_directory(project)

        node = find_node_by_path(tree, ["binary.bin"])
        assert node is not None
        content = node.get("content", "")
        assert "<binary file:" in content

    def test_non_utf8_placeholder(self, tmp_path):
        project = tmp_path / "project"
        project.mkdir()

        non_utf8 = project / "non_utf8.txt"
        non_utf8.write_bytes(b"\x80\x81\x82\x83")

        tree = map_directory(project)

        node = find_node_by_path(tree, ["non_utf8.txt"])
        assert node is not None
        content = node.get("content", "")
        try:
            from charset_normalizer import from_bytes  # noqa: F401

            assert content
            assert "<unreadable content" not in content
        except ImportError:
            assert "<unreadable content" in content

    @pytest.mark.skipif(
        sys.platform == "win32",
        reason="Permission tests skipped on Windows",
    )
    def test_unreadable_file_placeholder(self, tmp_path, set_perms):
        project = tmp_path / "project"
        project.mkdir()

        unreadable = project / "unreadable.txt"
        unreadable.write_text("secret content", encoding="utf-8")
        set_perms(unreadable, 0o000)

        tree = map_directory(project)

        node = find_node_by_path(tree, ["unreadable.txt"])
        assert node is not None
        content = node.get("content", "")
        assert "<unreadable content>" in content
