<!-- severity: medium -->
# A changed field is named with its class, a shell local is not a definition

Refs gh#1119, fj#418.

```scrut
$ { git init -q -b main repo && cd repo && printf 'class A:\n    limit = 1\n\n\nclass B:\n    limit = 2\n' > m.py && printf 'run() {\n  local depth=1\n  echo "$depth"\n}\nrun\n' > s.sh && git add . && git commit -qm one && printf 'class A:\n    limit = 3\n\n\nclass B:\n    limit = 2\n' > m.py && printf 'run() {\n  local depth=2\n  echo "$depth"\n}\nrun\n' > s.sh && git commit -qam two; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool . --diff HEAD~1..HEAD --mode impact -f json 2>/dev/null | jq -r '.definitions[].symbol' | sort | paste -sd ' ' -; done
A A.limit run
A A.limit run
```
