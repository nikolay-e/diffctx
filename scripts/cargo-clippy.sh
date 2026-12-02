#!/usr/bin/env bash
# The pre-commit clippy run. Five lines of output on a pass; on a failure the
# `error` blocks whole (location, span, the note naming the lint) after them:
# with dozens of warnings `tail -5` kept only "could not compile ... due to 1
# previous error" and the lint that failed needed a local rerun to read.
# CI sets CARGO_TERM_COLOR=always, so a block may open with SGR escapes
# (ESC[1mESC[91merror) and a bare `^error` would match none of them.
# pipefail: without it `| tail` swallows clippy's exit code and the hook can
# never fail. --all-targets: --lib alone left the standalone binary and the
# integration tests unlinted.
set -o pipefail

log=$(mktemp)
trap 'rm -f "$log"' EXIT

cargo clippy --release --workspace --all-targets 2>&1 | tee "$log" | tail -5
status=$?
if [ "$status" -ne 0 ]; then
  awk -v RS= -v ORS='\n\n' -v esc="$(printf '\033')" '$0 ~ "^(" esc "\\[[0-9;]*m)*error"' "$log"
fi
exit "$status"
