from __future__ import annotations

import sys

from diffctx._diffctx import count_tokens


def _format_size(byte_size: int) -> str:
    if byte_size < 1024:
        return f"{byte_size} B"
    if byte_size < 1024 * 1024:
        return f"{byte_size / 1024:.1f} KB"
    return f"{byte_size / (1024 * 1024):.1f} MB"


def print_token_summary(text: str) -> None:
    text_len = len(text)
    if text_len > 10_000_000:
        sample = text[:100_000]
        ratio = len(sample.encode("utf-8")) / len(sample)
        byte_size = int(text_len * ratio)
    else:
        byte_size = len(text.encode("utf-8"))
    size = _format_size(byte_size)
    print(f"{count_tokens(text):,} tokens (o200k_base), {size}", file=sys.stderr)
