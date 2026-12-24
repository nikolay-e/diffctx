#!/usr/bin/env bash
# A scheduled run's end, told to the tracker: a red one opens the workflow's one issue or
# comments on it while it is open, and the first green one after a red says so there.
# A release or a person closes it.
set -euo pipefail

: "${REPO:?}" "${WORKFLOW:?}" "${CONCLUSION:?}" "${RUN_URL:?}"

title="Scheduled run is red: $WORKFLOW"
number=$(gh issue list --repo "$REPO" --state open --search "\"$title\" in:title" \
  --json number,title --jq "[.[] | select(.title == \"$title\")] | first | .number // empty")

if [[ "$CONCLUSION" = success ]]; then
  [[ -n "$number" ]] || exit 0
  last=$(gh issue view "$number" --repo "$REPO" --json comments --jq '.comments | last | .body // ""')
  [[ "$last" = "Green again"* ]] || gh issue comment "$number" --repo "$REPO" --body "Green again: $RUN_URL"
elif [[ "$CONCLUSION" = skipped ]]; then
  :
elif [[ -n "$number" ]]; then
  gh issue comment "$number" --repo "$REPO" --body "Red again ($CONCLUSION): $RUN_URL"
else
  gh issue create --repo "$REPO" --title "$title" --label bug \
    --body "The scheduled run of $WORKFLOW ended as $CONCLUSION: $RUN_URL"
fi
