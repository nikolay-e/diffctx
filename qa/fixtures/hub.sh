#!/usr/bin/env bash
# hub.sh DIR COUNT: one function that COUNT modules call; the second commit changes its signature.
set -euo pipefail
mkdir -p "$1/app" "$1/tests" && cd "$1" && git init -q -b main
printf 'def price(kind):\n    return {"a": 1}.get(kind, 0)\n' >app/core.py
for ((i = 0; i < $2; i++)); do printf 'from app.core import price\n\n\ndef use_%d():\n    return price("a") + %d\n' "$i" "$i" >"app/use_$i.py"; done
printf 'from app.use_0 import use_0\n\n\ndef test_use():\n    assert use_0() == 1\n' >tests/test_use.py
git add . && git commit -qm 'Add the price table'
printf 'def price(kind, year):\n    return {"a": 1}.get(kind, 0) + year\n' >app/core.py
git commit -qam 'The price takes a year'
