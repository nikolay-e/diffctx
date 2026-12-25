<!-- severity: critical -->
# No door prints an access key that changed in a settings file

`SECURITY.md`: every read surface replaces strings of a known credential shape.

```scrut
$ write() { key="ghp_$(printf %036d "$1")"; for file in settings.yaml prod.env; do echo "TOKEN: $key" > "repo/$file"; done; echo "{\"token\": \"$key\"}" > repo/settings.json; echo "token = \"$key\"" > repo/settings.toml; }; event() { jq -nc --arg e "$1" --arg d "$PWD/repo" '{session_id: "qa", hook_event_name: $e, tool_name: "Bash", cwd: $d, tool_use_id: "t1", tool_input: {command: "git commit -qam x"}, tool_response: {stdout: "", stderr: ""}}'; }; { git init -q repo && write 1 && echo "OLD = \"$key\"" > repo/app.py && git -C repo add -f . && git -C repo commit -qm "Add settings" && write 2; } >/dev/null 2>&1 || exit 80
```

```scrut
$ event PreToolUse | diffctx hook pretooluse; git -C repo commit -qam "Rotate the key"; event PostToolUse | diffctx hook posttooluse | tee hook.txt | grep -c 'diffctx impact for'; grep -oE 'ghp_[0-9]+' hook.txt | sort | uniq -c
1
```

```scrut
$ for tool in diffctx diffctx-py; do for args in '--mode impact' '--mode impact -f json' '--mode locate' '--mode pack' '--mode pack --full' '--with-raw-diff'; do $tool repo --diff HEAD~1..HEAD $args 2>/dev/null > answer.txt; echo "$tool $args: $? $(grep -oE 'ghp_[0-9]+' answer.txt | sort -u | wc -l | tr -d ' ')"; done; done | grep -v ': 0 0$'
[1]
```

```scrut
$ qa-mcp diffctx-mcp tools/call "{\"name\": \"diffctx_context\", \"arguments\": {\"repo_path\": \"$PWD/repo\", \"diff_ref\": \"HEAD~1..HEAD\"}}" > mcp.txt; grep -c '"isError":false' mcp.txt; grep -oE 'ghp_[0-9]+' mcp.txt | sort | uniq -c
1
```
