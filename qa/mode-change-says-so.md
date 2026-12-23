<!-- severity: medium -->
# A change without lines is reported as what it is

Only the executable bit changed, and the answer says that instead of guessing.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 1 && chmod +x repo/app/core.py && git -C repo commit -qam 'Make it executable'; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool repo --diff HEAD~1..HEAD --mode pack 2>&1 >/dev/null | grep -o '1 changed file(s) carry no text hunk'; done
1 changed file(s) carry no text hunk
1 changed file(s) carry no text hunk
```
