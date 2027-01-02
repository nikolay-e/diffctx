<!-- severity: medium -->
# A withheld file is counted as withheld, not as part of the change

`docs/product/faq.md`: impact counts the changed files withheld this way and names none of them.

```scrut
$ { bash "$TESTDIR/fixtures/hub.sh" repo 1 && printf 'x = 9\n' >> repo/app/use_0.py && echo key > repo/id_rsa && git -C repo add -f . && git -C repo commit -qm 'Touch both'; } >/dev/null 2>&1 || exit 80
```

```scrut
$ diffctx repo --diff HEAD~1..HEAD --mode impact -f md 2>&1 | grep -oE '^diffctx impact for [^:]*: [0-9]+ changed file|[0-9]+ file\(s\)[a-z ]* withheld|id_rsa'
diffctx impact for HEAD~1..HEAD: 1 changed file
1 file(s) of the repository withheld
```
