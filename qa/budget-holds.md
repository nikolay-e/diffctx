<!-- severity: medium -->
# The answer stays within its budget

`docs/product/cli.md`: the budget covers the whole artifact; only the change summary may exceed it.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 400; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for mode in impact locate pack; do for budget in 1000 4000 16000; do for tool in diffctx diffctx-py; do $tool repo --diff HEAD~1..HEAD --mode $mode --budget $budget -f json 2>&1 >/dev/null | sed -nE 's/^([0-9,]+) tokens.*/\1/p' | tr -d , | awk -v b=$budget -v m="$tool $mode" '$1 > b { print m, "budget", b, "wrote", $1 }'; done; done; done
```
