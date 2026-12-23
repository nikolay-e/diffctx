<!-- severity: medium -->
# A new file git does not track yet is part of the uncommitted change

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 3 && printf 'from app.core import price\n\n\ndef fresh():\n    return price(1, 2)\n' > repo/app/fresh.py; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for range in HEAD HEAD~1; do for tool in diffctx diffctx-py; do $tool repo --diff $range --mode impact -f json 2>/dev/null | grep -q 'app/fresh.py' && echo "$range seen" || echo "$tool $range: silent"; done; done
HEAD seen
HEAD seen
HEAD~1 seen
HEAD~1 seen
```
