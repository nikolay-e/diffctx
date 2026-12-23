<!-- severity: medium -->
# The hook reviews what git recorded, not what a command says

Refs gh#1224, gh#1226, fj#306.

```scrut
$ bash "$TESTDIR/fixtures/basic.sh" repo || exit 80
```

```scrut
$ event() { jq -nc --arg e "$1" --arg c "$2" --arg d "$PWD/repo" '{session_id: "qa", hook_event_name: $e, tool_name: "Bash", cwd: $d, tool_use_id: "t1", tool_input: {command: $c}, tool_response: {stdout: "", stderr: ""}}'; }; say="echo 'git commit -m x'"; event PreToolUse "$say" | diffctx hook pretooluse; event PostToolUse "$say" | diffctx hook posttooluse | wc -c | tr -d ' '
0
```

```scrut
$ git -C repo config alias.keep commit; event PreToolUse 'git keep -am z' | diffctx hook pretooluse; printf 'def rate(kind, year, zone):\n    return 1\n' > repo/app/rates.py; git -C repo -c user.name=qa -c user.email=qa@example.invalid keep -qam z; event PostToolUse 'git keep -am z' | diffctx hook posttooluse | grep -o 'app/bill.py' | sort -u
app/bill.py
```
