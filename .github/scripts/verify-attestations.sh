#!/usr/bin/env bash
# Verifies that what the channels serve was built by this repository's release
# workflow, and that a changed byte is refused: an attestation nobody checks proves nothing.
# Usage: verify-attestations.sh PEP440_VERSION SEMVER OWNER/REPO
set -euo pipefail

: "${PYPI_ATTESTATIONS_VERSION:?}"
version=$1 semver=$2 repo=$3
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

signed() { gh attestation verify "$1" --repo "$repo" --signer-workflow "$repo/.github/workflows/cd.yml"; }

asset="diffctx-${semver}-x86_64-unknown-linux-gnu.tar.gz"
gh release download "v${semver}" --repo "$repo" --pattern "$asset"
signed "$asset"
cp "$asset" changed.tar.gz
printf 'x' >>changed.tar.gz
if signed changed.tar.gz; then
  echo "::error::a changed copy of ${asset} passed the attestation check"
  exit 1
fi
echo "OK: ${asset} is attested, a changed copy is refused"

wheel=$(curl --proto =https -fsS "https://pypi.org/pypi/diffctx/${version}/json" |
  jq -r '[.urls[].filename | select(test("manylinux.*x86_64"))] | first')
uvx "pypi-attestations==${PYPI_ATTESTATIONS_VERSION}" verify pypi --repository "https://github.com/${repo}" "pypi:${wheel}"

npm init -y >/dev/null
npm install --prefer-online --ignore-scripts --no-fund "diffctx@${semver}"
npm audit signatures --json --include-attestations >npm.json || {
  cat npm.json
  exit 1
}
jq -e '.verified[] | select(.name == "diffctx")' npm.json >/dev/null || {
  cat npm.json
  exit 1
}
echo "OK: npm's diffctx@${semver} is attested"
