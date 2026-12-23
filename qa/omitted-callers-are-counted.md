<!-- severity: high -->
# Callers a list leaves out are counted

Refs gh#1124, gh#1145, fj#273.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 400; } >/dev/null 2>&1 || exit 80
```

```scrut
$ diffctx repo --diff HEAD~1..HEAD --mode impact --budget 2000 -f json 2>/dev/null | jq -c '[.summary.callers.n, ([.definitions[].rows | length] | add) + .summary.shed]'
[400,400]
```

```scrut
$ diffctx repo --diff HEAD~1..HEAD --mode impact --budget 2000 -f md 2>/dev/null | awk '/called from/ { n++ } /^\([0-9]+ weaker caller\(s\) omitted/ { n += substr($0, 2) } END { print n }'
400
```
