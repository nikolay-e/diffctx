#!/usr/bin/env bash
# The diffctx every answer gate measures: this tree's wheel, installed into a venv, resolved from the venv's bin.
# A gate that runs target/release/diffctx measures a door no user takes; the installed package is the product.
#
#   eval/installed-wheel.sh build DIR           build the wheel into DIR, print its path
#   eval/installed-wheel.sh install WHEEL VENV  install WHEEL[mcp] into a fresh VENV, print VENV/bin/diffctx
#   eval/installed-wheel.sh local               build and install under $INSTALLED_WHEEL_DIR, print the diffctx
#
# Only the path goes to stdout. Callgrind cells (cpu, git processes) keep the release binary: valgrind cannot
# follow a Python interpreter into the extension.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

build() {
  local out="$1"
  mkdir -p "$out"
  rm -f "$out"/*.whl
  (cd "$root" && uv tool run --from "maturin==1.10.2" maturin build --release --locked --out "$out") >&2
  ls "$out"/*.whl
}

install() {
  local wheel
  wheel="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
  local venv="$2"
  rm -rf "$venv"
  uv venv --quiet "$venv" >&2
  uv pip install --quiet --python "$venv/bin/python" "diffctx[mcp] @ file://${wheel}" >&2
  "$venv/bin/diffctx" --version >&2
  echo "$venv/bin/diffctx"
}

case "${1:-}" in
build) build "${2:?usage: $0 build DIR}" ;;
install) install "${2:?usage: $0 install WHEEL VENV}" "${3:?usage: $0 install WHEEL VENV}" ;;
local)
  work="${INSTALLED_WHEEL_DIR:-$HOME/.cache/audits/diffctx/installed-wheel}"
  install "$(build "$work/dist")" "$work/venv"
  ;;
*)
  echo "usage: $0 build DIR | install WHEEL VENV | local" >&2
  exit 2
  ;;
esac
