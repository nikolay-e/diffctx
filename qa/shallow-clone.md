<!-- severity: medium -->
# A shallow clone is reviewed or refused out loud

The exit code list of `docs/product/cli.md`: a shallow clone missing the revision is an environment error, exit 3. A shallow clone that has the revision is reviewed like any repository.

```scrut
$ { bash "$TESTDIR/fixtures/basic.sh" repo && printf 'def rate(kind, year, zone):\n    return 1\n' > repo/app/rates.py && git -C repo commit -qam "Add zone" && git clone -q --depth 1 "file://$PWD/repo" shallow && git clone -q --depth 2 "file://$PWD/repo" deep; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool shallow --diff HEAD~1..HEAD --mode impact -f md >/dev/null 2>err; rc=$?; echo "$tool $rc $(grep -qi shallow err && echo says-shallow)"; done
diffctx 3 says-shallow
diffctx-py 3 says-shallow
```

```scrut
$ for tool in diffctx diffctx-py; do $tool deep --diff HEAD~1..HEAD --mode impact -f md >out 2>/dev/null; rc=$?; echo "$tool $rc $(grep -o 'app/bill.py' out | sort -u)"; done
diffctx 0 app/bill.py
diffctx-py 0 app/bill.py
```
