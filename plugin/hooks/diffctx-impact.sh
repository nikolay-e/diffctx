#!/usr/bin/env bash
# PreToolUse / PostToolUse / PostToolUseFailure: hands the tool event on stdin to `diffctx hook
# <event>` from the package uv.lock pins, which prints the change's impact as
# additionalContext or nothing. It is the MCP server's own launch, so the
# packages the server's start put in uv's cache are the ones this runs;
# UV_OFFLINE keeps the commit path off the network. Every path ends in exit 0:
# a non-zero exit would block the agent's git command, and no impact review is
# worth a blocked commit.
set -u

[[ "${CLAUDE_PLUGIN_OPTION_IMPACT_HOOK:-true}" == "true" ]] || exit 0

# Read the event once and leave a call outside any git work tree alone before
# starting anything: the matcher is every Bash call, and inside a repository
# whatever a line runs may commit, so git's record decides what it did, not the
# line's text.
payload=$(cat 2>/dev/null) || exit 0
case "$payload" in
*'"PreToolUse"'*) event=pretooluse hook_event=PreToolUse ;;
*'"PostToolUse"'*) event=posttooluse hook_event=PostToolUse ;;
# A line that exits non-zero; what it committed or pushed landed all the same (#532).
*'"PostToolUseFailure"'*) event=posttoolusefailure hook_event=PostToolUseFailure ;;
*) exit 0 ;;
esac

# Whether the call runs in a git work tree, where a program of any kind may
# commit: its refs are recorded before and compared after, so a script
# that commits is reviewed though its line shows no git. The `cd` target of
# the command and a Grep tool's `path` move the directory; only the command is
# read for it, since the payload also carries the tool's output, and a `cd
# /srv` the grep printed is not where it ran.
inside_a_repository() {
  local command='' re='"command"[[:space:]]*:[[:space:]]*"(([^"\\]|\\.)*)"'
  [[ $payload =~ $re ]] && command=${BASH_REMATCH[1]}
  local dir=.
  re='"cwd"[[:space:]]*:[[:space:]]*"([^"]*)"'
  [[ $payload =~ $re ]] && dir=${BASH_REMATCH[1]}
  re='(^|[[:space:]"])cd[[:space:]]+((/|~/)[^[:space:];&|"\\]+)'
  [[ $command =~ $re ]] && dir=${BASH_REMATCH[2]}
  # A Grep searches its own `path`, which need not be under the cwd (#407).
  re='"tool_name"[[:space:]]*:[[:space:]]*"Grep".*"tool_input"[[:space:]]*:[[:space:]]*\{[^}]*"path"[[:space:]]*:[[:space:]]*"(/[^"]*)"'
  [[ $payload =~ $re ]] && dir=${BASH_REMATCH[1]}
  # The payload's literal `~/`, expanded the way the shell running the command will.
  [[ ${dir:0:1} == "~" && ${dir:1:1} == / ]] && dir="${HOME:-}/${dir:2}"
  [[ -f $dir ]] && dir=$(dirname "$dir")
  [[ $(git -C "$dir" rev-parse --is-inside-work-tree 2>/dev/null) == true ]]
}
# A line this session ran in the background left its record for whatever
# event comes next, which need not name git (#617).
waits_for_background_line() {
  local re='"session_id"[[:space:]]*:[[:space:]]*"([A-Za-z0-9-]+)"'
  [[ $payload =~ $re ]] || return 1
  [[ -e "${DIFFCTX_CACHE_DIR:-${XDG_CACHE_HOME:-${HOME:-}/.cache}}/diffctx/seen/pending.${BASH_REMATCH[1]}" ]]
}
case "$payload" in
*'git '* | *'gh '*) ;;
*) waits_for_background_line || inside_a_repository || exit 0 ;;
esac

# The launched version for the log's last field, so an audit can tell an old
# plugin (#524); the release rewrites it. Not named `pin` (#565).
spec="diffctx[mcp]==2.0.1"

# The binary logs every run it gets (#338); a launch that never reached it
# is logged here, or an audit could not tell it from a hook with nothing to say.
# The binary's own log, not the `hook.log` an older pin rotates (#555).
log_failure() {
  local dir="${DIFFCTX_CACHE_DIR:-${XDG_CACHE_HOME:-${HOME:-}/.cache}}/diffctx" session=- call=-
  local re='"session_id"[[:space:]]*:[[:space:]]*"([A-Za-z0-9-]+)"'
  [[ $payload =~ $re ]] && session=${BASH_REMATCH[1]}
  re='"tool_use_id"[[:space:]]*:[[:space:]]*"([A-Za-z0-9_-]+)"'
  [[ $payload =~ $re ]] && call=${BASH_REMATCH[1]}
  mkdir -p "$dir" 2>/dev/null &&
    printf '%s %s %s - - error:%s - - call=%s roots=- %s\n' "$(date +%s)" "$session" "$hook_event" "$1" "$call" "${spec##*==}" >>"$dir/hook-runs.log" 2>/dev/null
  return 0
}

# One array, never empty: under bash 3.2 (macOS /bin/bash) `set -u` treats
# an empty array's expansion as unbound and the pipeline dies silently.
args=(hook "$event")
# Only a commit about to run can be gated; the other events take no flag.
if [[ $event == pretooluse && "${CLAUDE_PLUGIN_OPTION_IMPACT_GATE:-false}" == "true" ]]; then
  args+=(--gate)
fi

# A cache uv has not filled yet, or no Python 3.11, exits non-zero and prints
# nothing, which is the right answer on the commit path.
if [[ -n "${DIFFCTX_HOOK_BIN:-}" ]]; then
  answer=$(printf '%s' "$payload" | "$DIFFCTX_HOOK_BIN" "${args[@]}" 2>/dev/null)
elif command -v uv >/dev/null 2>&1; then
  export UV_OFFLINE=1
  answer=$(printf '%s' "$payload" | uv run --directory "${CLAUDE_PLUGIN_ROOT}" --project "${CLAUDE_PLUGIN_ROOT}" --frozen --isolated --no-dev --no-build --no-config --no-python-downloads "${CLAUDE_PLUGIN_ROOT}/run.py" "${args[@]}" 2>/dev/null)
else
  log_failure no-uv
  exit 0
fi
status=$?
[[ $status -eq 0 ]] || log_failure "launch-$status"
# This hook never approves a tool call: of all decisions only a denial (the opt-in gate) is passed on.
# Inside a JSON string these quotes are escaped, so the patterns match a real key alone.
case "$answer" in
*'"permissionDecision":"deny"'*) ;;
*'"permissionDecision":'* | *'"decision":'* | *'"updatedInput":'*) log_failure decision && exit 0 ;;
esac
[[ -z $answer ]] || printf '%s\n' "$answer"
exit 0
