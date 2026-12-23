<!-- severity: high -->
# Deleting a function names the callers it leaves behind

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 3 && printf 'RATE = 1\n' > repo/app/core.py && git -C repo commit -qam 'Drop the function'; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool repo --diff HEAD~1..HEAD --mode impact -f md 2>/dev/null | grep -oE 'app/use_[0-9].py' | sort -u | wc -l | tr -d ' '; done
3
3
```
