<!-- severity: medium -->
# A subdirectory the commit did not touch says so

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 1 && mkdir -p repo/docs && touch repo/docs/a.md && git -C repo add . && git -C repo commit -qm docs; } >/dev/null 2>&1 || exit 80
```

```scrut
$ cd repo/app; for tool in diffctx diffctx-py; do $tool . --diff HEAD~1..HEAD --mode impact -f md 2>&1 | grep -o 'no file under app changed'; echo "${PIPESTATUS[0]}"; done
no file under app changed
4
no file under app changed
4
```
