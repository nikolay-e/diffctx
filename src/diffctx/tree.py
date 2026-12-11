from __future__ import annotations

import logging
import os
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import pathspec

from ._diffctx import sanitize_text
from .ignore import is_whitelisted, should_ignore

logger = logging.getLogger(__name__)

BINARY_DETECTION_SAMPLE_SIZE = 8192
MAX_SAFE_FILE_SIZE = 100 * 1024 * 1024  # 100 MB - prevent OOM when --max-file-bytes 0

KNOWN_BINARY_EXTENSIONS = frozenset(
    {
        ".pdf",
        ".doc",
        ".docx",
        ".xls",
        ".xlsx",
        ".ppt",
        ".pptx",
        ".odt",
        ".ods",
        ".odp",
        ".rtf",
        ".zip",
        ".tar",
        ".gz",
        ".bz2",
        ".xz",
        ".7z",
        ".rar",
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".bmp",
        ".ico",
        ".webp",
        ".tiff",
        ".tif",
        ".mp3",
        ".mp4",
        ".avi",
        ".mov",
        ".mkv",
        ".flv",
        ".wmv",
        ".wav",
        ".flac",
        ".ogg",
        ".m4a",
        ".exe",
        ".dll",
        ".so",
        ".dylib",
        ".bin",
        ".dmg",
        ".iso",
        ".img",
        ".ttf",
        ".otf",
        ".woff",
        ".woff2",
        ".eot",
        ".sqlite",
        ".db",
        ".mdb",
        ".class",
        ".jar",
        ".war",
        ".ear",
        ".o",
        ".a",
        ".lib",
        ".obj",
        ".pyc",
        ".pyo",
        ".pyd",
        ".whl",
        ".egg",
        ".deb",
        ".rpm",
        ".apk",
        ".ipa",
        ".sketch",
        ".fig",
        ".psd",
        ".ai",
        ".eps",
        ".heic",
        ".heif",
        ".raw",
        ".cr2",
        ".nef",
        ".arw",
    }
)


@dataclass
class TreeBuildContext:
    base_dir: Path
    combined_spec: pathspec.PathSpec
    output_file: Path | None = None
    max_depth: int | None = None
    no_content: bool = False
    max_file_bytes: int | None = None
    whitelist_spec: pathspec.PathSpec | None = None
    _resolved_output_file: Path | None = None

    def __post_init__(self) -> None:
        if self.output_file:
            try:
                self._resolved_output_file = self.output_file.resolve()
            except (OSError, RuntimeError):
                self._resolved_output_file = None

    def is_output_file(self, entry: Path) -> bool:
        if not self._resolved_output_file:
            return False
        if entry.name != self._resolved_output_file.name:
            return False
        try:
            return entry.resolve() == self._resolved_output_file
        except (OSError, RuntimeError):
            return False


def printable(name: str) -> str:
    # A filename the filesystem could not decode reaches Python as surrogate
    # escapes, which neither the PyO3 boundary nor a UTF-8 writer accepts;
    # the raw bytes are shown as \xNN so the run survives and the name is
    # still recognisable.
    try:
        name.encode("utf-8")
        return name
    except UnicodeEncodeError:
        pass
    try:
        raw = os.fsencode(name)
    except UnicodeEncodeError:
        return name.encode("utf-8", "backslashreplace").decode("utf-8")
    return raw.decode("utf-8", "backslashreplace")


def build_tree(dir_path: Path, ctx: TreeBuildContext, current_depth: int = 0) -> list[dict[str, Any]]:
    children, error = _read_directory(dir_path, ctx, current_depth)
    if error:
        raise PermissionError(f"cannot read directory '{dir_path}': {error}")
    return children


def _read_directory(dir_path: Path, ctx: TreeBuildContext, current_depth: int) -> tuple[list[dict[str, Any]], str | None]:
    if ctx.max_depth is not None and current_depth > ctx.max_depth:
        return [], None
    try:
        entries = sorted(dir_path.iterdir())
    except PermissionError:
        return [], "permission denied"
    except OSError as e:
        return [], (e.strerror or str(e)).lower()

    tree: list[dict[str, Any]] = []
    for entry in entries[:5]:
        node = _process_entry(entry, ctx, current_depth)
        if node:
            tree.append(node)
    return tree, None


def _process_entry(entry: Path, ctx: TreeBuildContext, current_depth: int) -> dict[str, Any] | None:
    try:
        relative_path = printable(entry.relative_to(ctx.base_dir).as_posix())
        is_dir = entry.is_dir()
    except (OSError, ValueError) as e:
        logger.warning("Could not process path for entry %s: %s", entry, e)
        return None

    if ctx.is_output_file(entry):
        logger.debug("Skipping output file: %s", entry)
        return None

    path_to_check = relative_path + "/" if is_dir else relative_path
    if should_ignore(path_to_check, ctx.combined_spec):
        return None

    if not is_whitelisted(relative_path, ctx.whitelist_spec, is_dir=is_dir):
        return None

    if entry.is_symlink() or not entry.exists():
        logger.debug("Skipping '%s': symlink or not exists", path_to_check)
        return None

    return _create_node(entry, ctx, current_depth, is_dir)


def _is_depth_pruned(entry: Path, ctx: TreeBuildContext, child_depth: int) -> bool:
    if ctx.max_depth is None or child_depth < ctx.max_depth:
        return False
    try:
        return next(iter(entry.iterdir()), None) is not None
    except OSError:
        return False


def _create_node(entry: Path, ctx: TreeBuildContext, current_depth: int, is_dir: bool) -> dict[str, Any] | None:
    try:
        node: dict[str, Any] = {"name": printable(entry.name), "type": "directory" if is_dir else "file"}

        if is_dir:
            children, error = _read_directory(entry, ctx, current_depth + 1)
            if error:
                logger.error("Could not read directory %s: %s", entry, error)
                node["unreadable"] = error
            elif children:
                node["children"] = children
            elif _is_depth_pruned(entry, ctx, current_depth + 1):
                node["truncated"] = True
            elif ctx.whitelist_spec is not None:
                return None
        elif not ctx.no_content:
            set_file_content(node, entry, ctx.max_file_bytes)

        return node
    except OSError:
        logger.exception("Failed to create node for %s", entry.name)
        return None


def _format_binary_placeholder(file_size: int) -> str:
    return f"<binary file: {file_size} bytes>\n"


def _format_size_placeholder(file_size: int) -> str:
    return f"<file too large: {file_size} bytes>\n"


def _detect_binary_in_sample(file_path: Path, file_size: int) -> str | None:
    with file_path.open("rb") as f:
        sample = f.read(BINARY_DETECTION_SAMPLE_SIZE)
    if b"\x00" in sample:
        logger.debug("Detected binary file %s", file_path.name)
        return _format_binary_placeholder(file_size)
    return None


def _try_charset_normalizer(raw_bytes: bytes, file_path: Path) -> str | None:
    try:
        from charset_normalizer import from_bytes

        matches = from_bytes(raw_bytes)
        best = matches.best()
        if best is not None:
            logger.info("Decoded %s as %s via charset-normalizer", file_path.name, best.encoding)
            return str(best)
    except ImportError:
        # The optional dependency is absent; the caller's fallback is correct.
        pass
    except (OSError, ValueError) as e:
        # Detection failing is recoverable — the caller falls back — but a bare
        # `except Exception: pass` here also swallowed programming errors, so
        # the next real bug in this path would have been invisible.
        logger.debug("language detection failed: %s", e)
    return None


def _decode_file_content(raw_bytes: bytes, file_path: Path, file_size: int) -> str:
    if b"\x00" in raw_bytes[BINARY_DETECTION_SAMPLE_SIZE:]:
        logger.debug("Detected binary file %s (null in remainder)", file_path.name)
        return _format_binary_placeholder(file_size)

    try:
        content = raw_bytes.decode("utf-8")
    except UnicodeDecodeError:
        fallback = _try_charset_normalizer(raw_bytes, file_path)
        if fallback is None:
            raise
        content = fallback

    content = content.replace("\r\n", "\n").replace("\r", "\n")
    if not content:
        return ""
    return content if content.endswith("\n") else content + "\n"


def set_file_content(node: dict[str, Any], file_path: Path, max_file_bytes: int | None) -> None:
    content, redacted, _categories = sanitize_text(_read_file_content(file_path, max_file_bytes))
    node["content"] = content
    if redacted:
        node["redactions"] = redacted


def redaction_total(tree: dict[str, Any]) -> int:
    return int(tree.get("redactions", 0)) + sum(redaction_total(c) for c in tree.get("children", []))


def _read_file_content(file_path: Path, max_file_bytes: int | None) -> str:
    try:
        file_size = file_path.stat().st_size

        if file_path.suffix.lower() in KNOWN_BINARY_EXTENSIONS:
            logger.debug("Skipping known binary extension: %s", file_path.name)
            return _format_binary_placeholder(file_size)

        effective_limit = max_file_bytes if max_file_bytes is not None else MAX_SAFE_FILE_SIZE
        if file_size >= effective_limit:
            logger.debug("Skipping large file %s: %d bytes > %d bytes", file_path.name, file_size, effective_limit)
            return _format_size_placeholder(file_size)

        binary_result = _detect_binary_in_sample(file_path, file_size)
        if binary_result is not None:
            return binary_result

        with file_path.open("rb") as f:
            raw_bytes = f.read()
        return _decode_file_content(raw_bytes, file_path, file_size)

    except PermissionError:
        logger.error("Could not read %s: Permission denied", file_path.name)
        return "<unreadable content>\n"
    except UnicodeDecodeError:
        logger.error("Cannot decode %s as UTF-8. Marking as unreadable.", file_path.name)
        return "<unreadable content: not utf-8>\n"
    except OSError:
        logger.exception("Could not read %s", file_path.name)
        return "<unreadable content>\n"
