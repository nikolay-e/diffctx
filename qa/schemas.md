<!-- severity: high -->
# Every JSON answer fits the schema published with the release

```scrut
$ bash "$TESTDIR/fixtures/basic.sh" repo || exit 80
```

```scrut
$ for mode in impact:impact locate:locate pack:context; do for tool in diffctx diffctx-py; do $tool repo --diff HEAD~1..HEAD --mode ${mode%:*} -f json 2>/dev/null | qa-schema "$QA_REPO/schemas/diffctx.${mode#*:}.v2.json"; done; done
```
