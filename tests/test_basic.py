# tests/test_basic.py
import logging
import shutil
import sys

import pytest

from diffctx import map_directory, to_json, to_text, to_yaml

from .utils import find_node_by_path, get_all_files_in_tree, load_yaml, make_hashable


def test_basic_mapping(temp_project, run_mapper_yaml):
    """Test basic directory mapping with default settings."""
    assert run_mapper_yaml([".", "-o", "directory_tree.yaml"])
    output_file = temp_project / "directory_tree.yaml"
    assert output_file.exists()
    result = load_yaml(output_file)
    assert result["type"] == "directory"
    assert result["name"] == temp_project.name
    all_files = get_all_files_in_tree(result)
    assert "src" in all_files
    assert "main.py" in all_files
    assert "test.py" in all_files
    assert "docs" in all_files
    assert ".git" not in all_files, ".git should be ignored by default .diffctx/ignore"
    assert "output" not in all_files
    assert "directory_tree.yaml" not in all_files

    # Verify Python API produces same structure
    api_result = map_directory(temp_project)
    assert api_result["type"] == "directory"
    assert api_result["name"] == temp_project.name
    api_files = get_all_files_in_tree(api_result)
    assert "src" in api_files
    assert "main.py" in api_files
    assert ".git" not in api_files


def test_directory_content(temp_project, run_mapper_yaml):
    """Test directory structure and content preservation."""
    assert run_mapper_yaml([".", "-o", "directory_tree.yaml"])
    result = load_yaml(temp_project / "directory_tree.yaml")
    src_dir = find_node_by_path(result, ["src"])
    assert src_dir is not None
    assert src_dir["type"] == "directory"
    main_py = find_node_by_path(src_dir, ["main.py"])
    assert main_py is not None
    assert main_py["type"] == "file"
    expected_main_content = "def main():\n    print('hello')\n"
    assert main_py.get("content") == expected_main_content

    # Verify Python API returns same content
    api_result = map_directory(temp_project)
    api_main_py = find_node_by_path(api_result, ["src", "main.py"])
    assert api_main_py is not None
    assert api_main_py.get("content") == expected_main_content

    # Verify serializers preserve content
    yaml_str = to_yaml(api_result)
    assert "def main():" in yaml_str
    assert "print('hello')" in yaml_str

    json_str = to_json(api_result)
    assert "def main():" in json_str

    text_str = to_text(api_result)
    assert "main.py" in text_str


def test_custom_output(temp_project, run_mapper_yaml):
    """Test custom output file locations and names."""
    output_path1 = temp_project / "custom.yaml"
    assert run_mapper_yaml([".", "-o", str(output_path1)])
    assert output_path1.exists()

    subdir = temp_project / "subdir"
    subdir.mkdir()
    output_path2 = subdir / "output.yaml"
    assert run_mapper_yaml([".", "-o", str(output_path2)])
    assert output_path2.exists()

    result1 = load_yaml(output_path1)
    result2 = load_yaml(output_path2)

    assert find_node_by_path(result1, ["src", "main.py"]) is not None
    assert find_node_by_path(result2, ["src", "main.py"]) is not None
    assert find_node_by_path(result1, ["docs", "readme.md"]) is not None
    assert find_node_by_path(result2, ["docs", "readme.md"]) is not None
    assert find_node_by_path(result1, ["custom.yaml"]) is None
    assert find_node_by_path(result2, ["output.yaml"]) is None
    assert find_node_by_path(result2, ["subdir", "output.yaml"]) is None


def test_file_content_encoding(temp_project, run_mapper_yaml):
    """Test handling of different file encodings and content."""
    ascii_content_orig = "Hello World"
    multiline_content_orig = "line1\nline2\nline3"
    empty_content_orig = ""

    (temp_project / "ascii.txt").write_text(ascii_content_orig)
    (temp_project / "multiline.txt").write_text(multiline_content_orig)
    (temp_project / "empty.txt").write_text(empty_content_orig)

    assert run_mapper_yaml([".", "-o", "directory_tree.yaml"])
    result = load_yaml(temp_project / "directory_tree.yaml")

    ascii_node = find_node_by_path(result, ["ascii.txt"])
    multiline_node = find_node_by_path(result, ["multiline.txt"])
    empty_node = find_node_by_path(result, ["empty.txt"])

    assert ascii_node is not None
    assert ascii_node.get("content") == ascii_content_orig + "\n"
    assert multiline_node is not None
    assert multiline_node.get("content") == multiline_content_orig + "\n"
    assert empty_node is not None
    assert empty_node.get("content") == empty_content_orig


def test_nested_structures(temp_project, run_mapper_yaml):
    """Test handling of deeply nested directory structures."""
    current = temp_project
    contents = {}
    for i in range(5):
        current = current / f"level{i}"
        current.mkdir()
        content_str = f"Content {i}"
        contents[i] = content_str
        (current / f"file{i}.txt").write_text(content_str)

    assert run_mapper_yaml([".", "-o", "directory_tree.yaml"])
    result = load_yaml(temp_project / "directory_tree.yaml")

    current_node = result
    for i in range(5):
        level_dir_node = find_node_by_path(current_node, [f"level{i}"])
        assert level_dir_node is not None, f"Level {i} directory not found"
        assert level_dir_node.get("type") == "directory"

        level_file_node = find_node_by_path(level_dir_node, [f"file{i}.txt"])
        assert level_file_node is not None, f"File {i} in level {i} not found"
        assert level_file_node.get("type") == "file"

        expected_content = contents[i] + "\n"
        assert level_file_node.get("content") == expected_content
        current_node = level_dir_node


def test_absolute_relative_paths(temp_project, run_mapper_yaml):
    """Test handling of absolute and relative paths."""
    output_path_abs = temp_project / "abs_output.yaml"
    output_path_rel_src = temp_project / "src.yaml"
    output_path_rel_root = temp_project / "root.yaml"

    assert run_mapper_yaml([str(temp_project.absolute()), "-o", str(output_path_abs)])
    assert output_path_abs.exists()
    assert run_mapper_yaml(["./src", "-o", str(output_path_rel_src)])
    assert output_path_rel_src.exists()
    assert run_mapper_yaml([".", "-o", str(output_path_rel_root)])
    assert output_path_rel_root.exists()

    abs_result = load_yaml(output_path_abs)
    src_result = load_yaml(output_path_rel_src)
    root_result = load_yaml(output_path_rel_root)

    src_node_in_root = find_node_by_path(root_result, ["src"])
    assert src_node_in_root is not None

    output_files_to_ignore_src = {output_path_rel_src.name}
    src_children_set = {
        make_hashable(child) for child in src_result.get("children", []) if child.get("name") not in output_files_to_ignore_src
    }
    src_node_children_set = {make_hashable(child) for child in src_node_in_root.get("children", [])}
    assert src_children_set == src_node_children_set

    output_files_to_ignore_root = {
        output_path_abs.name,
        output_path_rel_root.name,
        output_path_rel_src.name,
    }
    abs_children_set = {
        make_hashable(child) for child in abs_result.get("children", []) if child.get("name") not in output_files_to_ignore_root
    }
    root_children_set = {
        make_hashable(child) for child in root_result.get("children", []) if child.get("name") not in output_files_to_ignore_root
    }
    assert abs_children_set == root_children_set, f"Set difference: {abs_children_set.symmetric_difference(root_children_set)}"


def test_output_handling(temp_project, run_mapper_yaml):
    """Test various output file scenarios."""
    output_file_overwrite = temp_project / "output_overwrite.yaml"
    output_file_overwrite.write_text("original content")
    assert run_mapper_yaml([".", "-o", str(output_file_overwrite)])
    assert "original content" not in output_file_overwrite.read_text()
    assert load_yaml(output_file_overwrite) is not None

    new_dir = temp_project / "new_dir_created_by_writer"
    output_path_new_dir = new_dir / "tree.yaml"
    if new_dir.exists():
        shutil.rmtree(new_dir)
    assert run_mapper_yaml([".", "-o", str(output_path_new_dir)])
    assert output_path_new_dir.exists()
    assert new_dir.is_dir()
    assert load_yaml(output_path_new_dir) is not None


WIN_SKIP_MSG = "Skipping unicode filename test on Windows (potential FS issues)"


@pytest.mark.skipif(sys.platform == "win32", reason=WIN_SKIP_MSG)
def test_unicode_filenames(temp_project, run_mapper_yaml):
    """Test: files and directories with Unicode names."""
    (temp_project / "привет_мир").mkdir()
    (temp_project / "привет_мир" / "файл.txt").write_text("содержимое", encoding="utf-8")
    (temp_project / "你好.txt").write_text("世界", encoding="utf-8")
    (temp_project / "📄").touch()

    output_path = temp_project / "unicode_names_output.yaml"
    assert run_mapper_yaml([".", "-o", str(output_path)])
    result = load_yaml(output_path)
    all_names = get_all_files_in_tree(result)

    assert "привет_мир" in all_names
    assert "файл.txt" in all_names
    assert "你好.txt" in all_names
    assert "📄" in all_names

    nihao_node = find_node_by_path(result, ["你好.txt"])
    assert nihao_node is not None

    assert nihao_node.get("content") == "世界\n"

    privet_file_node = find_node_by_path(result, ["привет_мир", "файл.txt"])
    assert privet_file_node is not None

    assert privet_file_node.get("content") == "содержимое\n"


def test_unicode_content_and_encoding_errors(temp_project, run_mapper_yaml, caplog):
    """Test: content in UTF-8, non-UTF8 (CP1251), binary."""
    utf8_content = "привет мир"
    try:
        cp1251_content_bytes = "тест".encode("cp1251")
    except LookupError:
        pytest.skip("CP1251 codec not found, skipping test")
    binary_content = b"\x00\x81\x9f\xff"

    (temp_project / "utf8.txt").write_text(utf8_content, encoding="utf-8")
    (temp_project / "cp1251.txt").write_bytes(cp1251_content_bytes)
    (temp_project / "binary.bin").write_bytes(binary_content)

    output_path = temp_project / "encodings_output.yaml"
    with caplog.at_level(logging.WARNING, logger="diffctx"):
        assert run_mapper_yaml([".", "-o", str(output_path), "--log-level", "warning"])
    result = load_yaml(output_path)

    utf8_node = find_node_by_path(result, ["utf8.txt"])
    cp1251_node = find_node_by_path(result, ["cp1251.txt"])
    binary_node = find_node_by_path(result, ["binary.bin"])

    assert utf8_node is not None, "'utf8.txt' not found"

    assert utf8_node.get("content") == utf8_content + "\n"

    assert cp1251_node is not None, "'cp1251.txt' not found"
    cp1251_content = cp1251_node.get("content", "")
    try:
        from charset_normalizer import from_bytes  # noqa: F401

        has_charset_normalizer = True
    except ImportError:
        has_charset_normalizer = False
    if has_charset_normalizer:
        assert cp1251_content, f"charset-normalizer decoded nothing: {cp1251_content!r}"
        assert "unreadable" not in cp1251_content, f"charset-normalizer should decode CP1251, got: {cp1251_content!r}"
    else:
        assert "unreadable" in cp1251_content, (
            f"CP1251 file should be marked unreadable without charset-normalizer, got: {cp1251_content!r}"
        )

    assert binary_node is not None, "'binary.bin' not found"
    binary_content = binary_node.get("content", "")
    assert isinstance(binary_content, str)
    assert binary_content.startswith(("<unreadable content", "<binary file:")), (
        f"Binary file should be marked unreadable or binary, got: {binary_content!r}"
    )


def test_svg_files_not_classified_as_binary(tmp_path):
    svg_content = '<svg xmlns="http://www.w3.org/2000/svg"><circle r="50"/></svg>'
    (tmp_path / "image.svg").write_text(svg_content)

    result = map_directory(tmp_path)
    svg_node = find_node_by_path(result, ["image.svg"])

    assert svg_node is not None, "SVG file not found in tree"
    assert svg_node["type"] == "file"
    node_content = svg_node.get("content", "")
    assert "<binary file:" not in node_content, f"SVG should not be classified as binary, got: {node_content!r}"
    assert "<unreadable content" not in node_content, f"SVG should not be marked unreadable, got: {node_content!r}"
    assert "<svg" in node_content
    assert "<circle" in node_content
    assert 'xmlns="http://www.w3.org/2000/svg"' in node_content


class TestMultiPathInput:
    def test_single_file(self, temp_project, run_mapper_yaml):
        file_path = temp_project / "src" / "main.py"
        output = temp_project / "single.yaml"
        assert run_mapper_yaml([str(file_path), "-o", str(output)])
        result = load_yaml(output)
        assert result["type"] == "file"
        assert result["name"] == "main.py"
        assert result["content"] == "def main():\n    print('hello')\n"

    def test_multiple_files(self, temp_project, run_mapper_yaml):
        f1 = temp_project / "src" / "main.py"
        f2 = temp_project / "src" / "test.py"
        output = temp_project / "multi.yaml"
        assert run_mapper_yaml([str(f1), str(f2), "-o", str(output)])
        result = load_yaml(output)
        children = result.get("children", [])
        names = {c["name"] for c in children}
        assert len(names) == 2

    def test_glob_pattern(self, temp_project, run_mapper_yaml):
        output = temp_project / "glob.yaml"
        assert run_mapper_yaml([str(temp_project / "src" / "*.py"), "-o", str(output)])
        result = load_yaml(output)
        children = result.get("children", [])
        assert len(children) >= 2
        assert all(c["name"].endswith(".py") for c in children)

    def test_directory_plus_file(self, temp_project, run_mapper_yaml):
        src_dir = temp_project / "src"
        readme = temp_project / "README.md"
        readme.write_text("# Test")
        output = temp_project / "mixed.yaml"
        assert run_mapper_yaml([str(src_dir), str(readme), "-o", str(output)])
        result = load_yaml(output)
        children = result.get("children", [])
        types = {c["type"] for c in children}
        assert "directory" in types
        assert "file" in types

    def test_multiple_directories(self, temp_project, run_mapper_yaml):
        dir1 = temp_project / "src"
        dir2 = temp_project / "docs"
        output = temp_project / "multi_dir.yaml"
        assert run_mapper_yaml([str(dir1), str(dir2), "-o", str(output)])
        result = load_yaml(output)
        children = result.get("children", [])
        names = {c["name"] for c in children}
        assert "src" in names
        assert "docs" in names

    def test_nonexistent_pattern_fails(self, run_mapper_yaml, capsys):
        assert not run_mapper_yaml(["nonexistent_*.xyz"])
        captured = capsys.readouterr()
        assert "No matches" in captured.err or "Cannot access" in captured.err
