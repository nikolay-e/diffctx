<!-- severity: medium -->
# The budget an answer asks for is enough

A second run with `fit.needs` leaves nothing out. Refs fj#417.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 400; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for mode in impact locate pack; do needs=$(diffctx repo --diff HEAD~1..HEAD --mode $mode --budget 4000 -f json 2>/dev/null | jq .fit.needs); diffctx repo --diff HEAD~1..HEAD --mode $mode --budget $needs -f json 2>/dev/null | jq -r --arg m $mode 'if .fit.needs <= .fit.cap then "\($m) fits" else "\($m) asked for \(.fit.cap), now wants \(.fit.needs)" end'; done
impact fits
locate fits
pack fits
```
