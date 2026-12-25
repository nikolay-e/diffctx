#!/usr/bin/env bash
# SessionStart: fills uv's cache with the locked diffctx package the git
# hooks run offline, in the background so the session never waits on it,
# and puts one line of standing context into the session: a command to run
# rather than a tool to consider, since models follow a concrete recipe more
# readily. Nothing is downloaded but what uv.lock names. Every path ends in
# exit 0.
set -u

# Up to 1.18.1 this hook downloaded a binary per release into the plugin's
# data directory. Nothing reads it since, and an update never removed the
# previous one: 61 MB per version left behind (#52).
if [[ -n "${CLAUDE_PLUGIN_DATA:-}" ]]; then
  rm -rf "${CLAUDE_PLUGIN_DATA:?}/bin" "${CLAUDE_PLUGIN_DATA:?}"/install-failed-* 2>/dev/null
fi

[[ "${CLAUDE_PLUGIN_OPTION_IMPACT_HOOK:-true}" == "true" ]] || exit 0
command -v uv >/dev/null 2>&1 || exit 0

(uv run --directory "${CLAUDE_PLUGIN_ROOT}" --project "${CLAUDE_PLUGIN_ROOT}" --frozen --isolated --no-dev --no-build --no-config --no-python-downloads "${CLAUDE_PLUGIN_ROOT}/run.py" --version </dev/null >/dev/null 2>&1 &)

tool=' To review a commit or say what it affects, call the diffctx_context tool with mode=impact (diff_ref HEAD~1..HEAD for the last commit).'
context='diffctx is installed. Before committing or pushing a multi-file change, run: UV_ISOLATED=1 uvx diffctx==2.0.1 . --diff --mode impact -f md  (what the change reaches outside its diff: callers, their tests, cross-commit overlap).'"$tool"' To find who calls a name and which tests reach it without a pending change: UV_ISOLATED=1 uvx diffctx==2.0.1 . --symbol NAME -f md. The plugin also injects this once a git commit/merge/push ran and after a git diff that prints the patch (not --stat, --name-only or a piped one); a commit with no diffctx block is not a clean result (the hook may not have run), so run the command yourself. Sessions that share one checkout cannot tell one another commits and edits apart by git alone: commit only the paths you changed, or through a tool that records who holds a file, such as git-mux.'
printf '{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"%s"}}\n' "$context"
exit 0
