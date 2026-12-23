<!-- severity: high -->
# An open range reads the new side

`A..` means `A..HEAD`.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 3; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool repo --diff HEAD~1.. --mode pack -f json 2>/dev/null | jq -r '.fragments[] | select(.path == "app/core.py") | .content' | grep -c 'kind, year'; done
1
1
```
