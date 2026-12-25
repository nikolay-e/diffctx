import shutil
import stat
import subprocess
import sys

import pytest

from diffctx.clipboard import detect_clipboard_command
from diffctx.tokens import _format_size
from tests.conftest import run_diffctx_subprocess


@pytest.fixture
def temp_project(tmp_path):
    project = tmp_path / "test_project"
    project.mkdir()
    (project / "file.txt").write_text("hello", encoding="utf-8")
    (project / "src").mkdir()
    (project / "src" / "main.py").write_text("def main():\n    print('hello')\n", encoding="utf-8")
    (project / "src" / "unicode.txt").write_text("\u65e5\u672c\u8a9e\u30c6\u30b9\u30c8\n", encoding="utf-8")
    return project


posix_only = pytest.mark.skipif(sys.platform == "win32", reason="fake clipboard tools are shell scripts")


def _clipboard_env(tmp_path, tool_script):
    """A PATH holding only a fake clipboard tool (or nothing), so detection runs for real."""
    bin_dir = tmp_path / "fake_bin"
    bin_dir.mkdir()
    if tool_script is not None:
        tool = bin_dir / ("pbcopy" if sys.platform == "darwin" else "xclip")
        tool.write_text(f"#!/bin/sh\n{tool_script}\n", encoding="utf-8")
        tool.chmod(tool.stat().st_mode | stat.S_IEXEC)
    env = {"PATH": str(bin_dir)}
    if sys.platform != "darwin":
        env["DISPLAY"] = ":0" if tool_script is not None else ""
        env["WAYLAND_DISPLAY"] = ""
    return env


class TestDetectClipboardCommand:
    @pytest.mark.skipif(sys.platform != "darwin", reason="macOS only")
    def test_macos_detects_pbcopy(self):
        result = detect_clipboard_command()
        assert result is not None
        assert result[0] == "pbcopy"

    @pytest.mark.skipif(sys.platform != "win32", reason="Windows only")
    def test_windows_detects_clip(self):
        result = detect_clipboard_command()
        assert result is not None
        assert result[0] == "clip"


@pytest.mark.parametrize(
    ("byte_size", "shown"),
    [(0, "0 B"), (1023, "1023 B"), (1024, "1.0 KB"), (1536, "1.5 KB"), (1024 * 1024, "1.0 MB"), (1536 * 1024, "1.5 MB")],
)
def test_the_summary_size_picks_the_unit_at_1024(byte_size, shown):
    """The `N tokens, SIZE` line on stderr: a unit is used from its first whole byte count."""
    assert _format_size(byte_size) == shown


@posix_only
def test_the_stderr_summary_states_the_output_byte_count(temp_project):
    result = run_diffctx_subprocess([".", "-f", "txt", "-o", "-"], cwd=temp_project)

    assert result.returncode == 0, result.stderr
    assert f"tokens (o200k_base), {len(result.stdout.encode())} B\n" in result.stderr


class TestCliCopyFlags:
    def test_help_shows_copy_options(self, temp_project):
        result = run_diffctx_subprocess(["--help"], cwd=temp_project)
        assert "--copy" in result.stdout

    @posix_only
    def test_copy_hands_the_exact_output_to_the_clipboard_tool(self, temp_project, tmp_path):
        captured = tmp_path / "captured.txt"
        env = _clipboard_env(tmp_path, f'/bin/cat > "{captured}"')
        expected = run_diffctx_subprocess(["src", "-f", "txt", "-o", "-"], cwd=temp_project).stdout

        result = run_diffctx_subprocess(["src", "-c", "-f", "txt"], cwd=temp_project, env=env)

        assert result.returncode == 0, result.stderr
        assert result.stdout == ""
        assert "Copied to clipboard" in result.stderr
        assert captured.read_text(encoding="utf-8") == expected
        assert "\u65e5\u672c\u8a9e\u30c6\u30b9\u30c8" in expected

    @posix_only
    def test_copy_with_a_file_writes_both_with_the_same_content(self, temp_project, tmp_path):
        captured = tmp_path / "captured.txt"
        env = _clipboard_env(tmp_path, f'/bin/cat > "{captured}"')

        result = run_diffctx_subprocess([".", "-c", "-o", "out.yaml"], cwd=temp_project, env=env)

        assert result.returncode == 0, result.stderr
        assert result.stdout == ""
        assert (temp_project / "out.yaml").read_text(encoding="utf-8") == captured.read_text(encoding="utf-8")

    @posix_only
    def test_a_clipboard_tool_that_fails_falls_back_to_stdout(self, temp_project, tmp_path):
        env = _clipboard_env(tmp_path, "echo no display >&2; exit 1")

        result = run_diffctx_subprocess([".", "-c", "-f", "txt"], cwd=temp_project, env=env)

        assert result.returncode == 0, result.stderr
        assert "clipboard unavailable (no display); writing to stdout instead" in result.stderr
        assert "file.txt" in result.stdout

    @posix_only
    def test_no_clipboard_tool_warns_and_writes_to_stdout(self, temp_project, tmp_path):
        env = _clipboard_env(tmp_path, None)

        result = run_diffctx_subprocess([".", "-c", "-f", "txt"], cwd=temp_project, env=env)

        assert result.returncode == 0, result.stderr
        assert "clipboard unavailable (No clipboard tool found." in result.stderr
        assert "writing to stdout instead" in result.stderr
        assert "file.txt" in result.stdout


def _read_clipboard():
    if sys.platform == "darwin":
        return subprocess.run(["pbpaste"], capture_output=True, text=True, check=True).stdout
    if sys.platform == "win32":
        script = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-Clipboard -Raw"
        try:
            return subprocess.run(
                ["powershell", "-NoProfile", "-Command", script],
                capture_output=True,
                encoding="utf-8",
                check=True,
                timeout=20,
            ).stdout
        except subprocess.TimeoutExpired:
            # Observed on the windows-11-arm runner: Get-Clipboard never answers
            # there although clip.exe accepted the copy.
            pytest.skip("PowerShell Get-Clipboard did not answer on this machine")
    for reader in (["wl-paste", "--no-newline"], ["xclip", "-selection", "clipboard", "-o"]):
        if shutil.which(reader[0]):
            return subprocess.run(reader, capture_output=True, text=True, check=True).stdout
    pytest.skip("no clipboard reader on this machine")


class TestCopyRoundTrip:
    @pytest.mark.skipif(detect_clipboard_command() is None, reason="Clipboard not available (no display or clipboard tool)")
    def test_copied_text_equals_the_stdout_artifact(self, temp_project):
        expected = run_diffctx_subprocess(["src", "-f", "txt", "-o", "-"], cwd=temp_project).stdout
        for _attempt in range(3):
            copied = run_diffctx_subprocess(["src", "-c", "-f", "txt"], cwd=temp_project)
            assert copied.returncode == 0, copied.stderr
            assert copied.stdout == ""
            assert "Copied to clipboard" in copied.stderr
            pasted = _read_clipboard()
            if pasted.replace("\r\n", "\n").rstrip("\n") == expected.rstrip("\n"):
                return
        # Other workers of this suite write the clipboard too; three
        # consecutive mismatches are the tool, not a race.
        assert pasted.replace("\r\n", "\n").rstrip("\n") == expected.rstrip("\n")


@pytest.mark.parametrize("extra", [["-c", "-o", "-"], ["-o", "-"]])
def test_explicit_stdout_prints_even_when_copying(temp_project, extra):
    result = run_diffctx_subprocess([".", *extra], cwd=temp_project)

    assert result.returncode == 0, result.stderr
    assert "file.txt" in result.stdout
