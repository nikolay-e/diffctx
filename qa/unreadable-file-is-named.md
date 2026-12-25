<!-- severity: high -->
# A file that cannot be read is named, not taken for "no caller"

Refs fj#139, fj#205, fj#395, fj#408.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 3 && printf 'def price(kind, year, zone):\n    return 1\n' > repo/app/core.py && chmod 000 repo/app/use_1.py; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do for format in md json; do $tool repo --diff HEAD --mode impact -f $format 2>&1 | grep -q 'app/use_1.py' && echo named || echo "$tool $format: silent"; done; done
named
named
named
named
```
