<!-- severity: medium -->
# Options from the environment do not change the answer

git reads `GIT_DIFF_OPTS`, the user of the answer does not see it.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 3; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for opts in '' -u0 -u20; do GIT_DIFF_OPTS=$opts diffctx repo --diff HEAD~1..HEAD --mode pack -f json 2>/dev/null | jq -S 'del(.latency)' | cksum; done | sort -u | wc -l | tr -d ' '
1
```
