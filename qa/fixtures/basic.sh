#!/usr/bin/env bash
# A caller and a test outside the change: the second commit gives rate() a new argument.
set -euo pipefail
mkdir -p "$1/app" "$1/tests" "$1/other" && cd "$1" && git init -q -b main
printf 'def rate(kind):\n    return {"a": 1, "b": 2}[kind]\n' >app/rates.py
printf 'from app.rates import rate\n\n\ndef bill(kind, n):\n    return rate(kind) * n\n' >app/bill.py
printf 'from app.bill import bill\n\n\ndef test_bill():\n    assert bill("a", 3) == 3\n' >tests/test_bill.py
printf '# Notes\n' >other/notes.md
git add . && git commit -qm 'Add billing'
printf 'def rate(kind, year):\n    return {"a": 1, "b": 2}[kind] + year\n' >app/rates.py
git commit -qam 'Rate depends on the year'
