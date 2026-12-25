<!-- severity: medium -->
# A range that changes nothing is an answer on both doors, not an error

```scrut
$ bash "$TESTDIR/fixtures/basic.sh" repo || exit 80
```

```scrut
$ diffctx repo --diff HEAD..HEAD -f json >/dev/null 2>&1
[4]
```

```scrut
$ qa-mcp diffctx-mcp tools/call "{\"name\": \"diffctx_context\", \"arguments\": {\"repo_path\": \"$PWD/repo\", \"diff_ref\": \"HEAD..HEAD\"}}" | jq .result.isError
false
```
