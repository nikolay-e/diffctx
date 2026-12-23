<!-- severity: medium -->
# The MCP tool refuses an argument it does not declare

A misspelled argument would otherwise answer another question. Refs fj#540.

```scrut
$ bash "$TESTDIR/fixtures/basic.sh" repo || exit 80
```

```scrut
$ qa-mcp diffctx-mcp tools/call "{\"name\": \"diffctx_context\", \"arguments\": {\"repo_path\": \"$PWD/repo\", \"nope\": 1}}" | jq .result.isError
true
```
