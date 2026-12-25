#!/usr/bin/env bash
# Asks every install channel which version it serves and fetches every release
# asset the way install.js and Scoop do: unauthenticated. Writes a Markdown
# table to $REPORT and the failure count to $GITHUB_OUTPUT; exits 0 either way
# so the workflow can file the issue before failing. VERSIONS names one stable
# release and may name a candidate: each is asked for by the name its channel has for it.
set -uo pipefail

: "${VERSIONS:?}" "${REPO:?}" "${REPORT:?}"
GITHUB_OUTPUT=${GITHUB_OUTPUT:-/dev/null}
GITHUB_STEP_SUMMARY=${GITHUB_STEP_SUMMARY:-/dev/null}

failures=0
check() {
  local channel="$1" expected="$2" actual="$3"
  if [[ "$actual" = "$expected" ]]; then
    echo "| $channel | \`$actual\` | ok |" >>"$REPORT"
    echo "ok   $channel: $actual"
  else
    echo "| $channel | \`${actual:-<none>}\` | **expected \`$expected\`** |" >>"$REPORT"
    echo "FAIL $channel: got '${actual:-<none>}', expected '$expected'"
    failures=$((failures + 1))
  fi
  return 0
}

# A listing that failed is not an empty one.
listed() {
  local names
  if names=$(bash "$1"); then
    printf '%s\n' "$names" | paste -sd' ' -
  else
    echo "check failed"
  fi
}

fetch() { curl --proto =https --proto-redir =https -fsS "$@"; }

# What an image index offers, `linux/amd64 linux/arm64`; attestations have no platform.
platforms() {
  jq -r '[.manifests[].platform | "\(.os)/\(.architecture)" | select(. != "unknown/unknown")] | sort | join(" ")'
}

{
  echo "| Channel | Serves | Verdict |"
  echo "|---|---|---|"
} >"$REPORT"

check "release tags off main" "" "$(listed .github/scripts/release-tags.sh)"
check "release tags without a published release" "" "$(listed .github/scripts/unpublished-release-tags.sh)"

for VERSION in $VERSIONS; do
  candidate=false pypi_version=$VERSION npm_tag=latest
  if [[ "$VERSION" == *-* ]]; then
    candidate=true npm_tag=next
    pypi_version=$(sed -E 's/-(a|b|rc)[a-z]*\.?/\1/' <<<"$VERSION")
  fi

  # A drafted release still answers `gh release download` (authenticated) while
  # the public download URL 404s — the failure that broke `npm install` twice.
  draft=$(gh release view "v${VERSION}" --repo "$REPO" --json isDraft --jq '.isDraft' 2>/dev/null || echo "missing")
  check "GitHub Release v${VERSION} isDraft" "false" "$draft"

  assets=$(sed -nE "s/.*target: '([^']+)', archive: '([^']+)'.*/diffctx-${VERSION}-\1.\2/p" packaging/npm/install.js | sort)
  for asset in $assets; do
    url="https://github.com/${REPO}/releases/download/v${VERSION}/${asset}"
    check "release asset ${asset} (unauthenticated)" "200" "$(curl --proto =https --proto-redir =https -sSIL -o /dev/null -w '%{http_code}' "$url")"
  done
  # The digests the installer holds a download to, from the package npm serves.
  digests=$(fetch "https://registry.npmjs.org/diffctx/-/diffctx-${VERSION}.tgz" | tar -xzO package/checksums.json 2>/dev/null |
    jq -r 'to_entries[] | "\(.key)=\(.value)"' | sort | paste -sd' ' - || true)
  published=$(gh api "repos/${REPO}/releases/tags/v${VERSION}" --jq '.assets[] | "\(.name)=\(.digest | ltrimstr("sha256:"))"' 2>/dev/null |
    grep -E '^diffctx-[^=]+\.(tar\.gz|zip)=' | sort | paste -sd' ' - || true)
  check "npm checksums.json of ${VERSION} = release asset digests" "${published:-a digest per asset}" "$digests"
  check "npm checksums.json of ${VERSION} = install.js targets" "$(printf '%s\n' "$assets" | paste -sd' ' -)" \
    "$(tr ' ' '\n' <<<"$digests" | sed 's/=.*//' | paste -sd' ' -)"

  if ! "$candidate"; then
    check "PyPI latest" "$VERSION" "$(fetch https://pypi.org/pypi/diffctx/json | jq -r '.info.version' || true)"
    check "bucket/diffctx.json (Scoop)" "$VERSION" "$(jq -r '.version' bucket/diffctx.json)"
    # The registry lists stable releases only.
    registry=$(fetch "https://registry.modelcontextprotocol.io/v0.1/servers/io.github.nikolay-e%2Fdiffctx/versions/latest" |
      jq -r '.server.version' || true)
    check "MCP registry latest" "$VERSION" "$registry"
  fi
  release=$(fetch "https://pypi.org/pypi/diffctx/${pypi_version}/json" || true)
  pypi_files=$(printf '%s' "$release" | jq -r '.urls[].filename' 2>/dev/null || true)
  # The abi3 wheel carries the floor the checked release declared, not the one main declares now.
  requires_python=$(printf '%s' "$release" | jq -r '.info.requires_python // empty' 2>/dev/null || true)
  abis=(cp314-cp314t)
  if [[ "$requires_python" =~ ^\>=3\.([0-9]+)(,.*)?$ ]]; then
    abis=("cp3${BASH_REMATCH[1]}-abi3" "${abis[@]}")
  else
    check "PyPI requires_python of ${VERSION} names a >=3.N floor" "parsed" "unparsed '${requires_python}'"
  fi
  for platform in manylinux_2_28_x86_64 manylinux_2_28_aarch64 'macosx_[0-9_]+_arm64' 'macosx_[0-9_]+_x86_64' \
    win_amd64 win_arm64; do
    for abi in "${abis[@]}"; do
      have=$(printf '%s\n' "$pypi_files" | grep -cE "^diffctx-${pypi_version}-${abi}-${platform}\.whl$" || true)
      check "PyPI ${abi} wheel ${platform}" "1" "$have"
    done
  done

  check "npm ${npm_tag}" "$VERSION" "$(npm view "diffctx@${npm_tag}" version 2>/dev/null || true)"

  # crates.io lists a pre-release as max_version; a stable expectation reads max_stable_version.
  crate_field=max_stable_version
  "$candidate" && crate_field=max_version
  crate=$(fetch -H "User-Agent: diffctx-channel-parity (https://github.com/${REPO})" \
    https://crates.io/api/v1/crates/diffctx | jq -r ".crate.${crate_field}" || true)
  check "crates.io ${crate_field}" "$VERSION" "$crate"

  token=$(fetch "https://ghcr.io/token?scope=repository:${REPO}:pull" | jq -r '.token' || true)
  index_types='application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json'
  ghcr=$(fetch -H "Authorization: Bearer ${token}" -H "Accept: ${index_types}" \
    "https://ghcr.io/v2/${REPO}/manifests/${VERSION}" | platforms || true)
  check "ghcr.io/${REPO}:${VERSION}" "linux/amd64 linux/arm64" "$ghcr"

  hub_token=$(fetch "https://auth.docker.io/token?service=registry.docker.io&scope=repository:nikolajer/diffctx:pull" | jq -r '.token' || true)
  hub=$(fetch -H "Authorization: Bearer ${hub_token}" -H "Accept: ${index_types}" \
    "https://registry-1.docker.io/v2/nikolajer/diffctx/manifests/${VERSION}" | platforms || true)
  check "docker.io/nikolajer/diffctx:${VERSION}" "linux/amd64 linux/arm64" "$hub"
done

echo "failures=$failures" >>"$GITHUB_OUTPUT"
{
  echo "## Release channel parity — expected \`${VERSIONS}\`"
  echo
  cat "$REPORT"
} >>"$GITHUB_STEP_SUMMARY"
echo "$failures channel(s) disagree"
