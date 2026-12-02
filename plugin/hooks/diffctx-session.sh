#!/usr/bin/env bash
# SessionStart: fills uv's cache with the pinned diffctx package the git
# hooks run offline, in the background so the session never waits on it,
# and puts one line of standing context into the session: a command to run
# rather than a tool to consider, since models follow a concrete recipe more
# readily. Nothing is downloaded but the pinned package. Every path ends in
# exit 0.
#
# SubagentStart: the same line for a subagent, which never sees the
# session's context and does most of the lookups (#543).
set -u

# A source-installed tool can share the pin while carrying different code.
export UV_ISOLATED=1

payload=''
[[ -t 0 ]] || payload=$(cat 2>/dev/null)
event=SessionStart
case "$payload" in
*'"SubagentStart"'*) event=SubagentStart ;;
esac

# Up to 1.18.1 this hook downloaded a binary per release into the plugin's
# data directory. Nothing reads it since, and an update never removed the
# previous one: 61 MB per version left behind (#52).
if [[ $event == SessionStart && -n "${CLAUDE_PLUGIN_DATA:-}" ]]; then
  rm -rf "${CLAUDE_PLUGIN_DATA:?}/bin" "${CLAUDE_PLUGIN_DATA:?}"/install-failed-* 2>/dev/null
fi

[[ "${CLAUDE_PLUGIN_OPTION_IMPACT_HOOK:-true}" == "true" ]] || exit 0
command -v uvx >/dev/null 2>&1 || exit 0

[[ $event == SessionStart ]] && (uvx -q "diffctx[mcp]==1.20.0" --version </dev/null >/dev/null 2>&1 &)

# A subagent's payload names its type, never its tools, and one that cannot
# call MCP tools paid for the sentence on every start (fj#366): it hears the
# command, which any agent with Bash can run.
tool=''
[[ $event == SessionStart ]] && tool=' To review a commit or say what it affects, call the diffctx_context tool with mode=impact (diff_ref HEAD~1..HEAD for the last commit).'
context='diffctx is installed. Before committing or pushing a multi-file change, run: UV_ISOLATED=1 uvx diffctx==1.20.0 . --diff --mode impact -f md  (what the change reaches outside its diff: callers, their tests, cross-commit overlap).'"$tool"' To find who calls a name and which tests reach it without a pending change: UV_ISOLATED=1 uvx diffctx==1.20.0 . --symbol NAME -f md. The plugin also injects this once a git commit/merge/push ran and after a git diff that prints the patch (not --stat, --name-only or a piped one); a commit with no diffctx block is not a clean result (the hook may not have run), so run the command yourself. Sessions that share one checkout cannot tell one another commits and edits apart by git alone: give each session its own git worktree of a shared repository.'
printf '{"hookSpecificOutput":{"hookEventName":"%s","additionalContext":"%s"}}\n' "$event" "$context"
exit 0
