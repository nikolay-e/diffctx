<!-- severity: medium -->
# A repository without commits is an environment error

`docs/product/cli.md` promises exit 3. Refs fj#539.

```scrut
$ git init -q empty || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool empty --diff HEAD >/dev/null 2>&1; echo "$tool $?"; done
diffctx 3
diffctx-py 3
```
