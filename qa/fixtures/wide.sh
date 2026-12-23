#!/usr/bin/env bash
# wide.sh DIR COUNT: COUNT modules, each calling another; the second commit changes every third signature.
set -euo pipefail
mkdir -p "$1/pkg" && cd "$1" && git init -q -b main
for ((i = 0; i < $2; i++)); do printf 'from pkg.m%05d import f%d\n\n\ndef f%d(x):\n    return f%d(x) + 1\n' $(((i * 7 + 1) % $2)) $(((i * 7 + 1) % $2)) "$i" $(((i * 7 + 1) % $2)) >"$(printf 'pkg/m%05d.py' "$i")"; done
git add . && git commit -qm 'Add the modules'
for ((i = 0; i < $2; i += 3)); do printf 'from pkg.m%05d import f%d\n\n\ndef f%d(x, y):\n    return f%d(x) + y\n' $(((i * 7 + 1) % $2)) $(((i * 7 + 1) % $2)) "$i" $(((i * 7 + 1) % $2)) >"$(printf 'pkg/m%05d.py' "$i")"; done
git commit -qam 'Every third function takes y'
