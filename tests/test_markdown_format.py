# tests/test_markdown_format.py
"""Markdown output, checked against CommonMark rules rather than against a run.

CommonMark gives the oracles: ATX headings stop at six levels, a fenced block
must open with more backticks than any run inside it, and a block inside a list
item is indented to the item's content column.
"""

import pytest

from diffctx import to_markdown

from .conftest import run_diffctx_subprocess


def _file(name, content):
    return {"name": name, "type": "file", "content": content}


def _dir(name, *children):
    return {"name": name, "type": "directory", "children": list(children)}


def _fenced(content, fence="```", lang=""):
    return f"{fence}{lang}\n{content}{fence}\n\n"


class TestStructure:
    def test_headings_deepen_per_level_and_directories_end_in_a_slash(self):
        tree = _dir("root", _dir("level1", _dir("level2", _file("a.xyz", "content\n")), _file("b.xyz", "b\n")))

        assert to_markdown(tree) == (
            "# root/\n\n## level1/\n\n### level2/\n\n#### a.xyz\n\n" + _fenced("content\n") + "### b.xyz\n\n" + _fenced("b\n")
        )

    def test_below_six_heading_levels_nodes_become_a_nested_list_with_indented_blocks(self):
        node = _file("deep.py", "x = 1\n")
        for level in range(6, 0, -1):
            node = _dir(f"l{level}", node)

        assert to_markdown(_dir("root", node)) == (
            "# root/\n\n## l1/\n\n### l2/\n\n#### l3/\n\n##### l4/\n\n###### l5/\n\n"
            "  - **l6/**\n\n"
            "    - **deep.py**\n\n"
            "      ```python\n      x = 1\n      ```\n\n"
        )

    def test_a_single_file_is_rendered_as_its_own_document(self):
        assert to_markdown(_file("a.py", "x\n")) == "# a.py\n\n" + _fenced("x\n", lang="python")

    @pytest.mark.parametrize(
        ("node", "marker"),
        [
            ({"name": "e", "type": "directory"}, "_(empty directory)_"),
            ({"name": "e", "type": "directory", "children": []}, "_(empty directory)_"),
            ({"name": "e", "type": "directory", "truncated": True}, "_(children omitted: --max-depth reached)_"),
            ({"name": "e", "type": "directory", "unreadable": "denied"}, "_(unreadable directory: denied)_"),
            (_file("e", ""), "_(empty file)_"),
        ],
    )
    def test_nothing_to_show_is_said_in_italics(self, node, marker):
        suffix = "/" if node["type"] == "directory" else ""

        assert to_markdown(_dir("p", node)) == f"# p/\n\n## e{suffix}\n\n{marker}\n\n"

    def test_an_empty_root_is_only_its_heading(self):
        assert to_markdown(_dir("empty_project")) == "# empty_project/\n\n"


class TestFencedContent:
    @pytest.mark.parametrize(
        ("filename", "language"),
        [
            ("main.py", "python"),
            ("App.JS", "javascript"),
            ("index.ts", "typescript"),
            ("style.css", "css"),
            ("data.json", "json"),
            ("script.sh", "bash"),
            ("lib.rs", "rust"),
            ("Program.cs", "csharp"),
            ("README.md", "markdown"),
            ("Dockerfile", "dockerfile"),
            ("Makefile", "makefile"),
            (".gitignore", "gitignore"),
            ("unknown.xyz", ""),
        ],
    )
    def test_the_fence_names_the_language_of_the_file(self, filename, language):
        assert to_markdown(_dir("p", _file(filename, "x\n"))) == f"# p/\n\n## {filename}\n\n" + _fenced("x\n", lang=language)

    @pytest.mark.parametrize(
        ("content", "fence_length"),
        [
            ("plain\n", 3),
            ("x = `value`\n", 3),
            ("a ```code``` b\n", 4),
            ("````\n", 5),
            ("`` ``` ````\n", 5),
            ("`" * 9 + "\n", 10),
        ],
    )
    def test_the_fence_is_longer_than_any_backtick_run_inside(self, content, fence_length):
        rendered = to_markdown(_dir("p", _file("f.xyz", content)))

        assert rendered == "# p/\n\n## f.xyz\n\n" + _fenced(content, fence="`" * fence_length)

    def test_content_without_a_final_newline_still_closes_the_fence_on_its_own_line(self):
        assert to_markdown(_dir("p", _file("f.xyz", "tail"))) == "# p/\n\n## f.xyz\n\n" + _fenced("tail\n")

    @pytest.mark.parametrize(
        "placeholder",
        [
            "<binary file: 1024 bytes>",
            "  <file too large: 10485760 bytes>  ",
            "<unreadable content>",
            "<unreadable content: not utf-8>",
        ],
    )
    def test_a_placeholder_is_italic_text_not_code(self, placeholder):
        assert to_markdown(_dir("p", _file("f.bin", placeholder))) == f"# p/\n\n## f.bin\n\n_{placeholder.strip()}_\n\n"

    @pytest.mark.parametrize("content", ["<html>\n", "<not a placeholder>\n"])
    def test_angle_bracket_content_that_is_not_a_placeholder_stays_code(self, content):
        assert to_markdown(_dir("p", _file("f.xyz", content))) == "# p/\n\n## f.xyz\n\n" + _fenced(content)

    def test_content_is_emitted_verbatim(self):
        content = "# Top\n## Second\n*bold* _italic_ [link](url)\n\u041f\u0440\u0438\u0432\u0435\u0442 \U0001f389 \u4f60\u597d\n"

        assert to_markdown(_dir("p", _file("notes.md", content))) == "# p/\n\n## notes.md\n\n" + _fenced(content, lang="markdown")


class TestMarkdownCLI:
    def test_a_real_tree_is_rendered_with_its_code_fenced(self, temp_project):
        (temp_project / "test.py").write_text("def hello():\n    return 42\n", encoding="utf-8")

        result = run_diffctx_subprocess([str(temp_project), "--format", "md", "-q"])

        assert result.returncode == 0, result.stderr
        assert result.stdout.startswith(f"# {temp_project.name}/\n\n")
        assert "\n## test.py\n\n```python\ndef hello():\n    return 42\n```\n\n" in result.stdout
