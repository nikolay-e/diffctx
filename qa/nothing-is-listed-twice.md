<!-- severity: low -->
# The impact report says nothing twice

Two changed rules with one selector are two entries told apart by their lines, and the line about unresolved callers carries its label, `callers not resolved`, once.

```scrut
$ { mkdir css sh && cd css && git init -q && printf '.legend .formula {\n  color: red;\n}\n\n@media print {\n  .legend .formula {\n    color: black;\n  }\n}\n' > learn.css && printf '<link rel="stylesheet" href="learn.css">\n<p class="legend"><span class="formula">x</span></p>\n' > index.html && git add . && git commit -qm "Add styles" && sed -i 's/red/blue/; s/black/gray/' learn.css && git commit -qam "Recolor" && cd ../sh && git init -q && printf 'g() {\n  echo "$1"\n}\n' > a.sh && printf '#!/bin/bash\nsource ./a.sh\ng one\n' > u.sh && printf '#!/bin/zsh\nsource ./a.sh\ng two\n' > c.zsh && git add . && git commit -qm "Add greeting" && printf 'g() {\n  echo "$1 $2"\n}\n' > a.sh && git commit -qam "Change arity" && cd ..; } >/dev/null 2>&1 || exit 80
```

```scrut
$ for tool in diffctx diffctx-py; do $tool css --diff HEAD~1..HEAD --mode impact -f md 2>/dev/null | grep '^- learn\.css::' | grep -oE '[0-9]+-[0-9]+' | paste -sd ' ' -; done
1-3 6-8
1-3 6-8
```

A shell script sourced by a zsh script leaves callers unresolved.

```scrut
$ for tool in diffctx diffctx-py; do $tool sh --diff HEAD~1..HEAD --mode impact -f md 2>/dev/null | grep -o 'callers not [a-z]*'; done
callers not resolved
callers not resolved
```
