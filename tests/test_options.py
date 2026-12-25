# tests/test_options.py
import json

import pytest

from diffctx import map_directory
from diffctx.cli import DEFAULT_MAX_FILE_BYTES

from .conftest import run_diffctx_subprocess
from .utils import get_all_files_in_tree, load_yaml


def _child(node, name):
    return next((c for c in node.get("children", []) if c.get("name") == name), None)


def test_max_depth_option(run_mapper_yaml, temp_project):
    (temp_project / "level1" / "level2" / "level3").mkdir(parents=True)
    (temp_project / "level1" / "level2" / "level3" / "deep.txt").write_text("deep")

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--max-depth", "2"])

    api_tree = map_directory(temp_project, max_depth=2)

    for tree in (load_yaml(output_file), api_tree):
        level2 = _child(_child(tree, "level1"), "level2")
        assert level2 is not None, "a directory at the depth limit is listed"
        assert "children" not in level2, "its contents are not"
        assert not {"level3", "deep.txt"} & get_all_files_in_tree(tree)


def test_no_content_option(run_mapper_yaml, temp_project):
    test_file = temp_project / "test.txt"
    test_file.write_text("This should not appear", encoding="utf-8")

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--no-content"])

    tree = load_yaml(output_file)

    test_node = next((c for c in tree.get("children", []) if c.get("name") == "test.txt"), None)
    assert test_node is not None
    assert "content" not in test_node

    api_tree = map_directory(temp_project, no_content=True)
    api_test = next((c for c in api_tree.get("children", []) if c.get("name") == "test.txt"), None)
    assert api_test is not None
    assert "content" not in api_test


def test_max_file_bytes_option(run_mapper_yaml, temp_project):
    large_file = temp_project / "large.txt"
    large_content = "x" * 1000
    large_file.write_text(large_content, encoding="utf-8")

    small_file = temp_project / "small.txt"
    small_content = "small"
    small_file.write_text(small_content, encoding="utf-8")

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--max-file-bytes", "100"])

    tree = load_yaml(output_file)

    large_found = False
    small_found = False

    for child in tree.get("children", []):
        if child.get("name") == "large.txt":
            content = child.get("content", "")
            assert "<file too large:" in content
            assert "bytes>" in content
            large_found = True
        elif child.get("name") == "small.txt":
            content = child.get("content", "")
            assert small_content in content
            small_found = True

    assert large_found
    assert small_found

    api_tree = map_directory(temp_project, max_file_bytes=100)
    api_large = next((c for c in api_tree.get("children", []) if c.get("name") == "large.txt"), None)
    api_small = next((c for c in api_tree.get("children", []) if c.get("name") == "small.txt"), None)
    assert api_large is not None
    assert "<file too large:" in api_large.get("content", "")
    assert api_small is not None
    assert small_content in api_small.get("content", "")


def test_max_depth_zero(run_mapper_yaml, temp_project):
    (temp_project / "file1.txt").write_text("content1")
    (temp_project / "dir1").mkdir()

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--max-depth", "0"])

    tree = load_yaml(output_file)

    children = tree.get("children", [])
    assert len(children) == 0


def test_no_content_with_binary_files(run_mapper_yaml, temp_project):
    binary_file = temp_project / "binary.bin"
    binary_file.write_bytes(b"\x00\x01\x02\x03")

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--no-content"])

    tree = load_yaml(output_file)

    binary_node = next((c for c in tree.get("children", []) if c.get("name") == "binary.bin"), None)
    assert binary_node is not None
    assert "content" not in binary_node


def test_combined_options(run_mapper_yaml, temp_project):
    (temp_project / "level1" / "level2").mkdir(parents=True)
    (temp_project / "level1" / "file1.txt").write_text("x" * 500)
    (temp_project / "level1" / "level2" / "file2.txt").write_text("content")

    output_file = temp_project / "output.json"

    assert run_mapper_yaml(
        [str(temp_project), "-o", str(output_file), "--max-depth", "2", "--max-file-bytes", "100", "--format", "json"]
    )

    tree = json.loads(output_file.read_text(encoding="utf-8"))
    level1 = _child(tree, "level1")
    assert "<file too large:" in _child(level1, "file1.txt")["content"]
    assert "children" not in _child(level1, "level2")
    assert "file2.txt" not in get_all_files_in_tree(tree)


def test_skipped_large_file_is_logged_at_info_level(temp_project):
    (temp_project / "large.txt").write_text("x" * 1000, encoding="utf-8")
    args = [str(temp_project), "-o", str(temp_project / "output.yaml"), "--max-file-bytes", "100"]

    info = run_diffctx_subprocess([*args, "--log-level", "info"])
    quiet = run_diffctx_subprocess(args)

    assert info.returncode == 0
    assert "Skipping large file large.txt: 1000 bytes > 100 bytes" in info.stderr
    assert "Skipping large file" not in quiet.stderr


def test_max_file_bytes_zero_is_error(temp_project):
    result = run_diffctx_subprocess([str(temp_project), "--max-file-bytes", "0"])
    assert result.returncode != 0
    assert "ambiguous" in result.stderr.lower()
    assert "--no-file-size-limit" in result.stderr


def test_no_file_size_limit_includes_all(run_mapper_yaml, temp_project):
    over_default_cap = "x" * (DEFAULT_MAX_FILE_BYTES + 1)
    (temp_project / "large.txt").write_text(over_default_cap, encoding="utf-8")

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--no-file-size-limit"])

    content = _child(load_yaml(output_file), "large.txt")["content"]
    assert "<file too large:" not in content
    assert over_default_cap in content


def test_default_cap_is_256_kib_inclusive(temp_project):
    """docs/product/cli.md: files larger than 256 KB are omitted; exactly 256 KB is kept."""
    (temp_project / "at_cap.txt").write_text("x" * DEFAULT_MAX_FILE_BYTES, encoding="utf-8")
    (temp_project / "over_cap.txt").write_text("x" * (DEFAULT_MAX_FILE_BYTES + 1), encoding="utf-8")
    output_file = temp_project.parent / "output.json"

    result = run_diffctx_subprocess([str(temp_project), "-f", "json", "-o", str(output_file)])

    assert result.returncode == 0, result.stderr
    tree = json.loads(output_file.read_text(encoding="utf-8"))
    assert "<file too large:" not in _child(tree, "at_cap.txt")["content"]
    assert _child(tree, "over_cap.txt")["content"] == f"<file too large: {DEFAULT_MAX_FILE_BYTES + 1} bytes>\n"


def test_known_binary_extension_detected(run_mapper_yaml, temp_project):
    pdf_file = temp_project / "document.pdf"
    pdf_file.write_text("not really a pdf but has extension")

    xlsx_file = temp_project / "spreadsheet.xlsx"
    xlsx_file.write_bytes(b"\x00\x01\x02")

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file)])

    tree = load_yaml(output_file)

    pdf_node = next((c for c in tree.get("children", []) if c.get("name") == "document.pdf"), None)
    assert pdf_node is not None
    assert "<binary file:" in pdf_node.get("content", "")

    xlsx_node = next((c for c in tree.get("children", []) if c.get("name") == "spreadsheet.xlsx"), None)
    assert xlsx_node is not None
    assert "<binary file:" in xlsx_node.get("content", "")


def test_output_file_without_argument_respects_format(run_mapper_yaml, temp_project):
    (temp_project / "test.txt").write_text("content", encoding="utf-8")

    for fmt, ext in [("json", "tree.json"), ("txt", "tree.txt"), ("md", "tree.md"), ("yaml", "tree.yaml")]:
        expected_file = temp_project / ext
        if expected_file.exists():
            expected_file.unlink()

        assert run_mapper_yaml([".", "--save", "-f", fmt]), f"Failed for format {fmt}"
        assert expected_file.exists(), f"Expected {expected_file} for format {fmt}"

        content = expected_file.read_text(encoding="utf-8")
        if fmt == "json":
            parsed = json.loads(content)
            assert parsed["name"] == temp_project.name
        elif fmt == "yaml":
            tree = load_yaml(expected_file)
            assert tree["name"] == temp_project.name

        expected_file.unlink()


def test_max_depth_zero_warning(temp_project):
    (temp_project / "test.txt").write_text("content", encoding="utf-8")

    result = run_diffctx_subprocess([str(temp_project), "--max-depth", "0"])

    assert result.returncode == 0
    assert "--max-depth 0 produces empty tree" in result.stderr


@pytest.mark.parametrize("limit", [1, 100])
def test_max_file_bytes_keeps_exactly_the_limit_and_omits_one_byte_more(run_mapper_yaml, temp_project, limit):
    (temp_project / "exact.txt").write_text("x" * limit, encoding="utf-8")
    (temp_project / "one_over.txt").write_text("x" * (limit + 1), encoding="utf-8")
    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--max-file-bytes", str(limit)])

    tree = load_yaml(output_file)
    assert "<file too large:" not in _child(tree, "exact.txt")["content"]
    assert "<file too large:" in _child(tree, "one_over.txt")["content"]


def test_no_content_with_max_file_bytes_combined(run_mapper_yaml, temp_project):
    small_file = temp_project / "small.txt"
    small_file.write_text("small content", encoding="utf-8")

    large_file = temp_project / "large.txt"
    large_file.write_text("x" * 1000, encoding="utf-8")

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml(
        [
            str(temp_project),
            "-o",
            str(output_file),
            "--no-content",
            "--max-file-bytes",
            "100",
        ]
    )

    tree = load_yaml(output_file)

    small_node = next((c for c in tree.get("children", []) if c.get("name") == "small.txt"), None)
    assert small_node is not None
    assert "content" not in small_node

    large_node = next((c for c in tree.get("children", []) if c.get("name") == "large.txt"), None)
    assert large_node is not None
    assert "content" not in large_node


def test_max_depth_large_value_acts_as_unlimited(run_mapper_yaml, temp_project):
    current = temp_project
    for i in range(5):
        current = current / f"d{i}"
        current.mkdir()
    (current / "deep.txt").write_text("found", encoding="utf-8")

    output_file = temp_project / "output.yaml"

    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--max-depth", "999"])

    tree = load_yaml(output_file)

    all_names = get_all_files_in_tree(tree)
    assert "deep.txt" in all_names
