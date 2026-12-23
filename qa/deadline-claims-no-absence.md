<!-- severity: medium -->
# A run stopped at its deadline says so and claims no absence

`docs/product/cli.md`: exit 0 with a partial answer. Refs fj#395, fj#205.

```scrut
$ bash "$TESTDIR/fixtures/wide.sh" repo 6000 >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool repo --diff HEAD~1..HEAD --mode impact --timeout 1 -f md 2>/dev/null | awk '/^\(partial: .*deadline.*may be missing/ { p = 1 } /^No resolved static callers/ { a = 1 } END { print (p ? "partial" : "not marked partial") (a ? ", but claims absence" : "") }'; done
partial
partial
```
