<!-- severity: high -->
# A caller it cannot see does not become "no caller"

The call goes through a computed name, so the answer may not claim completeness. Refs fj#499, fj#506, fj#507.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 1 && cd repo && rm -r app/use_0.py tests && printf 'from app import core\n\n\ndef dyn(kind):\n    return getattr(core, "pri" + "ce")(kind)\n' > app/dyn.py && git add -A && git commit -qm 'Call by a computed name' && printf 'def price(kind, year, zone):\n    return 1\n' > app/core.py && git commit -qam 'Another argument'; cd ..; } >/dev/null 2>&1 || exit 80
```

```scrut
$ diffctx repo --diff HEAD~1..HEAD --mode impact -f json 2>/dev/null | jq -c '[.definitions[] | select(.symbol == "price") | .coverage.calls.complete]'
[false]
```
