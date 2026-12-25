# tests/test_output_formats.py
import io
import json

import pytest
import yaml

from diffctx import map_directory, to_json, to_text, to_yaml
from diffctx.writer import write_tree_yaml

from .conftest import run_diffctx_subprocess
from .utils import load_yaml


@pytest.mark.parametrize(
    "fmt,ext",
    [
        ("yaml", ".yaml"),
        ("json", ".json"),
        ("txt", ".txt"),
        ("md", ".md"),
    ],
)
def test_format_output_to_file(run_mapper_yaml, temp_project, fmt, ext):
    output_file = temp_project / f"output{ext}"
    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--format", fmt])
    assert output_file.exists()

    content = output_file.read_text(encoding="utf-8")
    if fmt == "yaml":
        tree = yaml.safe_load(content)
        assert tree["name"] == temp_project.name
        assert tree["type"] == "directory"
    elif fmt == "json":
        tree = json.loads(content)
        assert tree["name"] == temp_project.name
        assert tree["type"] == "directory"
    elif fmt == "md":
        assert f"# {temp_project.name}/" in content
    else:
        assert f"{temp_project.name}/" in content
        assert "  " in content


@pytest.mark.parametrize("fmt", ["yaml", "json", "txt", "md"])
def test_format_output_to_stdout(temp_project, fmt):
    result = run_diffctx_subprocess([str(temp_project), "--format", fmt])
    assert result.returncode == 0

    if fmt == "yaml":
        tree = yaml.safe_load(result.stdout)
        assert tree["name"] == temp_project.name
    elif fmt == "json":
        tree = json.loads(result.stdout)
        assert tree["name"] == temp_project.name
    elif fmt == "md":
        assert f"# {temp_project.name}/" in result.stdout
    else:
        assert f"{temp_project.name}/" in result.stdout


def test_python_api_serializers(temp_project):
    api_tree = map_directory(temp_project)

    yaml_str = to_yaml(api_tree)
    parsed_yaml = yaml.safe_load(yaml_str)
    assert parsed_yaml["name"] == temp_project.name

    json_str = to_json(api_tree)
    parsed_json = json.loads(json_str)
    assert parsed_json["name"] == temp_project.name

    text_str = to_text(api_tree)
    assert f"{temp_project.name}/" in text_str


def test_format_with_file_content(run_mapper_yaml, temp_project):
    test_file = temp_project / "test.txt"
    test_content = "Hello, format test!"
    test_file.write_text(test_content, encoding="utf-8")

    for fmt in ["yaml", "json", "txt"]:
        output_file = temp_project / f"output.{fmt}"
        assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--format", fmt])

        content = output_file.read_text(encoding="utf-8")
        assert test_content in content


def test_multiline_content_preservation(run_mapper_yaml, temp_project):
    test_content = "Line 1\nLine 2\nLine 3\n"
    (temp_project / "multiline.txt").write_text(test_content, encoding="utf-8")

    output_file = temp_project / "output.yaml"
    assert run_mapper_yaml([str(temp_project), "-o", str(output_file), "--format", "yaml"])

    node = next(c for c in load_yaml(output_file)["children"] if c["name"] == "multiline.txt")
    assert node["content"] == test_content


def test_yaml_output_parses_with_control_characters(temp_project):
    control_content = "before\x0cform_feed\x1bescape\x07bell\x0bvtab\x7fdel\x9fc1\nafter\n"
    control_file = temp_project / "src" / "control_chars.c"
    control_file.write_text(control_content, encoding="utf-8")

    result = run_diffctx_subprocess([str(temp_project), "--format", "yaml"])
    assert result.returncode == 0

    tree = yaml.safe_load(result.stdout)
    found = next(c for c in tree["children"] if c["name"] == "src")
    file_node = next(c for c in found["children"] if c["name"] == "control_chars.c")
    assert file_node["content"] == control_content


def test_format_option_invalid(temp_project):
    result = run_diffctx_subprocess([str(temp_project), "--format", "invalid"])
    assert result.returncode != 0
    assert "invalid choice" in result.stderr.lower()


def test_default_format_is_md(temp_project):
    # Bypass run_mapper_yaml (which pins yaml) to exercise the real CLI default.
    result = run_diffctx_subprocess([".", "-o", "-"], cwd=temp_project)
    assert result.returncode == 0
    assert result.stdout.startswith(f"# {temp_project.name}/")


def _parses_as(fmt):
    return {
        "yaml": lambda text, name: yaml.safe_load(text)["name"] == name,
        "json": lambda text, name: json.loads(text)["name"] == name,
        "md": lambda text, name: text.startswith(f"# {name}/"),
        "txt": lambda text, name: text.startswith(f"{name}/\n"),
    }[fmt]


@pytest.mark.parametrize(
    "ext,fmt",
    [(".json", "json"), (".md", "md"), (".markdown", "md"), (".txt", "txt"), (".yml", "yaml"), (".data", "md")],
)
def test_output_extension_selects_the_format(temp_project, ext, fmt):
    out = temp_project / f"out{ext}"
    result = run_diffctx_subprocess([".", "-o", str(out)], cwd=temp_project)
    assert result.returncode == 0, result.stderr
    assert "does not match" not in result.stderr
    assert _parses_as(fmt)(out.read_text(encoding="utf-8"), temp_project.name), (ext, fmt)


def test_explicit_format_wins_over_the_extension_with_a_warning(temp_project):
    out = temp_project / "out.yaml"
    result = run_diffctx_subprocess([".", "-f", "json", "-o", str(out)], cwd=temp_project)
    assert result.returncode == 0, result.stderr
    assert f"-f json does not match the '{out}' extension; writing json" in result.stderr
    assert json.loads(out.read_text(encoding="utf-8"))["name"] == temp_project.name


@pytest.mark.parametrize("fmt", ["yaml", "json", "txt", "md"])
def test_max_depth_marks_the_pruned_directory_but_not_an_empty_one(temp_project, fmt):
    (temp_project / "deep" / "inner").mkdir(parents=True)
    (temp_project / "deep" / "inner" / "leaf.txt").write_text("leaf\n", encoding="utf-8")
    (temp_project / "hollow").mkdir()
    result = run_diffctx_subprocess([".", "--max-depth", "1", "-f", fmt], cwd=temp_project)
    assert result.returncode == 0, result.stderr
    assert "inner" not in result.stdout
    if fmt == "yaml":
        nodes = {c["name"]: c for c in yaml.safe_load(result.stdout)["children"]}
        assert nodes["deep"].get("truncated") is True
        assert "truncated" not in nodes["hollow"]
    elif fmt == "json":
        nodes = {c["name"]: c for c in json.loads(result.stdout)["children"]}
        assert nodes["deep"].get("truncated") is True
        assert "truncated" not in nodes["hollow"]
    elif fmt == "md":
        sections = {s.split("\n", 1)[0]: s for s in result.stdout.split("\n## ")}
        assert "_(children omitted: --max-depth reached)_" in sections["deep/"]
        assert "_(empty directory)_" in sections["hollow/"]
        assert "children omitted" not in sections["hollow/"]
    else:
        assert "├── deep/\n    (children omitted: depth limit)\n" in result.stdout
        assert "├── hollow/\n└── src/\n" in result.stdout


# --- Writer behaviour reached through the CLI ---


def test_output_path_creates_missing_parent_directories(temp_project):
    result = run_diffctx_subprocess([".", "-o", "nested/dir/out.yaml"], cwd=temp_project)

    assert result.returncode == 0, result.stderr
    assert yaml.safe_load((temp_project / "nested" / "dir" / "out.yaml").read_text(encoding="utf-8"))["type"] == "directory"


def test_text_format_marks_an_empty_file_and_no_content_drops_the_marker(temp_project):
    (temp_project / "empty.txt").write_text("", encoding="utf-8")

    with_content = run_diffctx_subprocess([".", "-f", "txt", "-q"], cwd=temp_project)
    without = run_diffctx_subprocess([".", "-f", "txt", "-q", "--no-content"], cwd=temp_project)

    assert "├── empty.txt\n    (empty file)\n" in with_content.stdout
    assert "├── empty.txt\n" in without.stdout
    assert "(empty file)" not in without.stdout


def test_non_ascii_names_and_content_survive_json(temp_project):
    (temp_project / "\u0444").mkdir()
    (temp_project / "\u0444" / "\u0444\u0430\u0439\u043b.txt").write_text(
        "\u041f\u0440\u0438\u0432\u0435\u0442 \u043c\u0438\u0440\n", encoding="utf-8"
    )

    result = run_diffctx_subprocess([".", "-f", "json", "-q"], cwd=temp_project)

    folder = next(c for c in json.loads(result.stdout)["children"] if c["name"] == "\u0444")
    assert folder["children"] == [
        {
            "name": "\u0444\u0430\u0439\u043b.txt",
            "type": "file",
            "content": "\u041f\u0440\u0438\u0432\u0435\u0442 \u043c\u0438\u0440\n",
        }
    ]


class TestYamlEmitterEdgeCases:
    def _roundtrip(self, tree):
        output = io.StringIO()
        write_tree_yaml(output, tree)
        raw = output.getvalue()
        parsed = yaml.safe_load(raw)
        return parsed, raw

    def test_empty_string_content(self):
        tree = {"name": "p", "type": "directory", "children": [{"name": "e.txt", "type": "file", "content": ""}]}
        parsed, _ = self._roundtrip(tree)
        assert parsed["children"][0]["content"] == ""

    def test_whitespace_only_content(self):
        tree = {"name": "p", "type": "directory", "children": [{"name": "w.txt", "type": "file", "content": "   \n  \n"}]}
        parsed, _ = self._roundtrip(tree)
        assert parsed["children"][0]["content"] == "   \n  \n"

    @pytest.mark.parametrize(
        "filename",
        ["true", "false", "null", "yes", "no", "on", "off", "1.0", "1e2", "0x1A", ".nan", ".inf"],
    )
    def test_yaml_keyword_filenames(self, filename):
        tree = {"name": "root", "type": "directory", "children": [{"name": filename, "type": "file", "content": "x\n"}]}
        parsed, _raw = self._roundtrip(tree)
        child = parsed["children"][0]
        assert child["name"] == filename, f"Filename '{filename}' was not preserved as string"
        assert isinstance(child["name"], str)

    def test_control_chars_in_content(self):
        content = "line1\rline2\x00line3\x85line4\n"
        tree = {"name": "p", "type": "directory", "children": [{"name": "c.txt", "type": "file", "content": content}]}
        parsed, _ = self._roundtrip(tree)
        assert parsed["children"][0]["content"] == content

    def test_special_chars_in_filename(self):
        for name in ['file "quoted".txt', "file\\back.txt", "file: colon.txt", "file\nnewline.txt"]:
            tree = {"name": "p", "type": "directory", "children": [{"name": name, "type": "file", "content": "x\n"}]}
            parsed, _ = self._roundtrip(tree)
            assert parsed["children"][0]["name"] == name

    def test_deeply_nested_structure(self):
        node = {"name": "leaf.txt", "type": "file", "content": "found\n"}
        for i in range(20):
            node = {"name": f"d{i}", "type": "directory", "children": [node]}
        tree = {"name": "root", "type": "directory", "children": [node]}
        parsed, _ = self._roundtrip(tree)

        current = parsed
        for i in range(19, -1, -1):
            current = current["children"][0]
            assert current["name"] == f"d{i}"
        assert current["children"][0]["name"] == "leaf.txt"
        assert current["children"][0]["content"] == "found\n"

    def test_backtick_content(self):
        content = "```python\nprint('hi')\n```\n"
        tree = {"name": "p", "type": "directory", "children": [{"name": "md.txt", "type": "file", "content": content}]}
        parsed, _ = self._roundtrip(tree)
        assert parsed["children"][0]["content"] == content

    def test_unicode_line_separators(self):
        content = "a\u2028b\u2029c\n"
        tree = {"name": "p", "type": "directory", "children": [{"name": "u.txt", "type": "file", "content": content}]}
        parsed, _ = self._roundtrip(tree)
        assert parsed["children"][0]["content"] == content

    def test_empty_directory_round_trips_as_a_directory(self):
        tree = {"name": "empty", "type": "directory", "children": []}
        parsed, _ = self._roundtrip(tree)
        assert (parsed["name"], parsed["type"]) == ("empty", "directory")
