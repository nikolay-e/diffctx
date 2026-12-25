<!-- severity: medium -->
# A closed pipe and Ctrl-C end the run with the documented exits

`docs/product/cli.md`: 141 for a broken pipe, 130 for an interrupt.

```scrut
$ { bash "$TESTDIR/fixtures/wide.sh" repo 1000; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool repo --diff HEAD~1..HEAD --with-raw-diff --budget -1 2>err | head -c 64 >/dev/null; echo "${PIPESTATUS[0]} $(grep -ciE 'panic|traceback' err)"; done
141 0
141 0
```

```scrut
$ for tool in diffctx diffctx-py; do timeout --preserve-status -s INT 0.1 $tool repo --diff HEAD~1..HEAD >/dev/null 2>&1; echo $?; done
130
130
```
