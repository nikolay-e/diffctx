<!-- severity: medium -->
# One file name that is not UTF-8 does not end the run

```scrut
$ { bash "$TESTDIR/fixtures/basic.sh" repo && touch "$(printf 'repo/app/bad\377.py')" && git -C repo add . && git -C repo commit -qm "A name in Latin-1"; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do for range in HEAD HEAD~1..HEAD HEAD~2..HEAD; do $tool repo --diff $range --mode impact -f json >/dev/null 2>&1; echo -n "$? "; done; done; diffctx-py repo 2>/dev/null | grep -c 'bill.py'
4 0 0 4 0 0 2
```
