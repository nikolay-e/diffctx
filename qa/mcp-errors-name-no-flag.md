<!-- severity: medium -->
# An MCP error does not send the agent to a command-line flag

The agent has no command line, so a remedy such as `--budget` is one it cannot follow. Refs fj#332, gh#1144.

```scrut
$ bash "$TESTDIR/fixtures/wide.sh" repo 40 >/dev/null 2>&1 && mkdir plain && git init -q empty || exit 80
```

```scrut
$ call() { qa-mcp diffctx-mcp tools/call "$(jq -nc --arg r "$PWD/$1" --argjson a "$2" '{name: "diffctx_context", arguments: ({repo_path: $r} + $a)}')"; }; { call repo '{"diff_ref": "nope..HEAD"}'; call repo '{"diff_ref": "HEAD~9..HEAD"}'; call plain '{"diff_ref": "HEAD"}'; call empty '{"diff_ref": "HEAD"}'; call repo '{"diff_ref": "HEAD~1..HEAD", "mode": "pack", "budget_tokens": 10}'; call repo '{"diff_ref": "HEAD~1..HEAD", "mode": "nope"}'; call repo '{"symbol": "nothing_here"}'; call repo '{"diff_ref": "HEAD..HEAD"}'; } 2>&1 | tee all | grep -oE -- '--(budget|diff|mode|symbol|full|timeout|with-raw-diff)[^,;.)]*' | sort | uniq -c; wc -l <all | tr -d ' '
8
```
