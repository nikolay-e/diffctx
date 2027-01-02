"""Fail a Linux binary that asks the loader for a newer glibc than the floor it promises.

Reads `readelf --dyn-syms --wide` of the binary on stdin. A weak reference counts
like a strong one: the loader names it too when the system is older.
"""

from __future__ import annotations

import re
import sys

_REFERENCE = re.compile(r"([^\s@]+)@+GLIBC_(\d+(?:\.\d+)+)")


def _release(version: str) -> tuple[int, ...]:
    return tuple(int(part) for part in version.split("."))


def main(argv: list[str]) -> int:
    floor = argv[0]
    asked = [(_release(version), symbol, version) for symbol, version in _REFERENCE.findall(sys.stdin.read())]
    if not asked:
        print("::error::no GLIBC symbol in the list: the binary was not read")
        return 1
    above = sorted({(release, symbol, version) for release, symbol, version in asked if release > _release(floor)})
    for _, symbol, version in above:
        print(f"::error::{symbol} asks for GLIBC_{version}, above the floor of {floor}")
    if above:
        return 1
    print(f"OK: the highest glibc asked for is {max(asked)[2]}, the floor is {floor}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
