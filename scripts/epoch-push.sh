#!/usr/bin/env bash
# The maintainers' work reaches `main` one epoch at a time. Between landings it is a single
# commit on `next`, on top of `main`, so no branch piles up commits. Maintainer commits that
# reached `main` one by one are squashed there (AGENTS.md); contributors' commits and release
# tags are never rewritten. The fold never touches the working tree or the index: other
# sessions' uncommitted files in the shared checkout stay as they are.
#
#   scripts/epoch-push.sh        fold every commit since main into the epoch commit,
#                                push it to `next` on every remote, open the epoch PR
#   scripts/epoch-push.sh last   the same, under the last commit's message alone: after a squash
#                                merge the log above main still names what main already carries
#   scripts/epoch-push.sh land   fast-forward `main` to the epoch commit on every remote
set -euo pipefail

die() {
  echo "epoch-push: $*" >&2
  exit 1
}

[[ "$(git symbolic-ref --short HEAD 2>/dev/null)" = next ]] || die "run it on the next branch"

src=origin
remotes=$(git remote)
for r in $remotes; do git fetch --quiet --prune "$r"; done
has_next() {
  local remote=$1
  git rev-parse --verify --quiet "refs/remotes/$remote/next" >/dev/null
}
# The epoch PR lives where CI runs; with two remotes, gh would otherwise stop to ask which.
gh_repo=$(git remote -v | sed -nE 's#.*github\.com[:/]([^ ]+/[^ ]+) \(push\)$#\1#p' | sed 's/\.git$//' | head -1)
[[ -n "$gh_repo" ]] && command -v gh >/dev/null || gh_repo=''
epoch_pr() { gh pr list -R "$gh_repo" --head next --base main --state open --json number -q '.[0].number // empty'; }

# The branch a remote is sent: next, or, where main shares no history with ours (the public
# repository, begun anew from one released tree), the epoch's tree and message on that main
# and none of the commits behind it, without the lines that name our tickets: nobody there can
# open them. Made with the epoch's dates, so asked twice it is one commit.
# A `public-*` tag names a tree we put there that this line never had.
line_for() {
  local r=$1 tree date epoch
  [[ -z "$(git merge-base HEAD "$r/main" 2>/dev/null)" ]] || {
    echo next
    return
  }
  tree=$(git rev-parse --verify --quiet "$r/main^{tree}") || die "$r has no main"
  git log --format=%T HEAD --tags='public-*' | grep -x "$tree" >/dev/null ||
    die "$r/main holds a tree this line never had: land its change on $src/main first; nothing was pushed to $r"
  date=$(git log -1 --format=%cI)
  epoch=$(git log -1 --format=%B | sed '/^Refs /d' | git stripspace |
    GIT_AUTHOR_DATE=$date GIT_COMMITTER_DATE=$date git commit-tree 'HEAD^{tree}' -p "$r/main")
  # A branch with a reflog: git-mux replaces a remote branch only by what was made from it.
  GIT_MUX=1 git update-ref --create-reflog "refs/heads/$r-next" "$epoch"
  echo "$r-next"
}

# The commit about to leave is checked against the pins that need no build, so a stale pin
# fails here and not a CI cycle later. It is read in a tree of its own: the shared checkout
# also holds other sessions' uncommitted edits. A repository without the script has none to check.
preflight() {
  local script=scripts/pins-preflight.sh tree ok=1
  git cat-file -e "HEAD:$script" 2>/dev/null || return 0
  tree=$(mktemp -d)
  GIT_MUX=1 git worktree add --quiet --detach "$tree" HEAD
  (cd "$tree" && "./$script" "$src/main") || ok=0
  GIT_MUX=1 git worktree remove --force "$tree"
  ((ok)) || die "a pin or baseline is stale ($script); nothing was pushed"
}

# A release closes every issue labelled as fixed, so each must be named by a commit since the
# last stable release: the epoch message is the place, and main is too late to add it.
traceable() {
  local root since status=0
  root=$(git rev-parse --show-toplevel)
  [[ -f "$root/scripts/release/manifest.py" ]] || return 0
  command -v python3 >/dev/null || die "python3 is not on PATH: the release trace cannot run; nothing was landed"
  since=$(git describe --tags --abbrev=0 --match 'v*' --exclude '*-*' HEAD) || die "no stable release tag to trace from"
  python3 "$root/scripts/release/manifest.py" --gate --from "$since" --to HEAD || status=$?
  # 75: scripts/release/tracker.py lost its connection.
  ((status != 75)) || die "the trackers could not be read, so no issue was checked; nothing was landed, run it again"
  ((status == 0)) || die "name the issues above in the epoch message; nothing was landed"
}

fold() {
  # Ours are the commits above main that main does not already carry as patches: a dependency
  # bump brought in with `git mux land main` is main's, not the epoch's.
  local ours=(--cherry-pick --right-only --no-merges "$src/main...HEAD")
  # A contributor's identity must survive even a refused fold.
  local me foreign
  me=$(git config user.email)
  foreign=$(
    git log --format='%h %an <%ae>' "${ours[@]}" | grep -vF "<$me>" || true
    git log --format=%B "${ours[@]}" | grep -i '^Co-authored-by:' || true
  )
  [[ -z "$foreign" ]] || die "commits by someone else sit above main — land them on main as themselves first:
$foreign"
  # The epoch is this tree on top of main, so whatever main or another fold of next carries
  # must already be in it, or the epoch would revert it.
  local base contained msg tree epoch head how line
  head=$(git rev-parse HEAD)
  [[ "$head" != "$(git rev-parse "$src/main")" ]] || {
    echo "epoch-push: nothing above main"
    return
  }
  tree=$(git rev-parse 'HEAD^{tree}')
  for base in "$src/main" "$src/next"; do
    [[ "$base" = "$src/main" ]] || has_next "$src" || continue
    contained=$(git merge-tree --write-tree "$base" HEAD 2>/dev/null | head -1) || contained=
    [[ "$contained" = "$tree" ]] || die "$base has changes this tree lacks: bring them in first (git fetch $src main:main, git mux land main); nothing was pushed"
  done
  preflight
  msg=$(mktemp)
  trap 'rm -f "$msg"' RETURN
  [[ "${1:-}" != last ]] || ours=(-1 HEAD)
  git log --reverse --format=%B "${ours[@]}" | git stripspace >"$msg"

  # Every folded commit already took its tree and its message through pre-commit and
  # commit-msg (git mux commit runs them in a slot), and the epoch's subject is the first of
  # them; post-commit, which git-mux never runs, runs here on the epoch.
  epoch=$(git commit-tree "$tree" -p "$src/main" -F "$msg")
  # One deliberate move of the shared branch (git-mux lets GIT_MUX through), by compare-and-swap:
  # a commit that landed meanwhile keeps next where it is.
  GIT_MUX=1 git update-ref -m "epoch-push: fold" refs/heads/next "$epoch" "$head" ||
    die "a commit landed on next meanwhile; run it again"
  GIT_MUX=1 git hook run --ignore-missing post-commit

  for r in $remotes; do
    line=$(line_for "$r")
    # git-mux refuses to drop from a remote what the fold does not carry; the lease is for a machine without it.
    # A remote drops next when the epoch's PR merges, so there may be nothing to replace.
    if git mux --version >/dev/null 2>&1; then
      how=(--to "$r")
      ! has_next "$r" || how+=(--replace)
      git mux push "${how[@]}" "$line:next"
    else
      git push --quiet --force-with-lease=refs/heads/next "$r" "$line:refs/heads/next"
    fi
  done
  if [[ -n "$gh_repo" ]] && [[ -z "$(epoch_pr)" ]]; then
    gh pr create -R "$gh_repo" --draft --base main --head next --title "$(git log -1 --format=%s)" \
      --body "One epoch of maintainer work, kept as a single commit by scripts/epoch-push.sh. It lands on main by fast-forward."
  fi
  echo "epoch-push: next = main + $(git log -1 --format='%h %s')"
}

land() {
  [[ "$(git rev-parse HEAD)" = "$(git rev-parse "$src/next")" ]] || die "local next differs from $src/next; fold first"
  [[ "$(git rev-list --count "$src/main..$src/next")" = 1 ]] || die "$src/next is not one commit above $src/main; fold first"
  preflight
  traceable
  if [[ -n "$gh_repo" ]]; then
    pr=$(epoch_pr)
    [[ -z "$pr" ]] || gh pr checks -R "$gh_repo" "$pr" >/dev/null || die "the epoch PR #$pr is not green yet"
  fi
  local line
  for r in $remotes; do
    line=$(line_for "$r")
    [[ "$(git rev-parse "$line")" = "$(git rev-parse "$r/next")" ]] || die "$r/next is not this epoch; fold first"
    if git mux --version >/dev/null 2>&1; then git mux push --to "$r" "$line:main"; else git push --quiet "$r" "$line:refs/heads/main"; fi
  done
  echo "epoch-push: main = $(git log -1 --format='%h %s')"
}

case "${1:-}" in
"") fold ;;
last) fold last ;;
land) land ;;
*) die "usage: scripts/epoch-push.sh [last | land]" ;;
esac
