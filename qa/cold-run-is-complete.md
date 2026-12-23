<!-- severity: medium -->
# The first answer on a cold cache is complete

A deadline that cuts an ordinary commit makes the review partial. Refs fj#409, gh#619.

```scrut
$ bash "$TESTDIR/fixtures/wide.sh" repo 400 >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do XDG_CACHE_HOME=$PWD/cold-$tool $tool repo --diff HEAD~1..HEAD --mode impact -f json 2>/dev/null | jq -c '[.summary.definitions, .coverage.scope.complete]'; done
[134,true]
[134,true]
```
