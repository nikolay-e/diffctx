<!-- severity: medium -->
# JSON on stdout stays one document, whatever is logged, and three runs agree

```scrut
$ bash "$TESTDIR/fixtures/basic.sh" repo || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do RUST_LOG=trace $tool repo --diff HEAD~1..HEAD -f json 2>/dev/null | jq -s length; done
1
1
```

```scrut
$ for i in 1 2 3; do diffctx repo --diff HEAD~1..HEAD -f json | jq -cS 'del(.latency)'; done | sort -u | wc -l | tr -d ' '
1
```
