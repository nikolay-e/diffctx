"""The engine every answer gate measures is the installed package's `diffctx`: one switch, one refusal."""

from __future__ import annotations

from pathlib import Path

PRODUCT = "the `diffctx` of an installed wheel (eval/installed-wheel.sh local), a console script of a Python environment"


def require_installed_package(binary: Path) -> Path:
    """`binary` itself when it is a Python console script; a native build (target/release) is a door no user takes."""
    with binary.open("rb") as handle:
        first_line = handle.readline(512)
    if not (first_line.startswith(b"#!") and b"python" in first_line):
        raise SystemExit(f"{binary} is not the installed package's entry point; measure {PRODUCT}")
    return binary
