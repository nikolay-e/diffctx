<!-- severity: medium -->
# Every door refuses bad input with a failing exit

The exit code list of `docs/product/cli.md`: 1 is a missing path, 2 a usage error
such as an unknown revision, 3 an environment error such as a directory that is
not a repository. Both commands give the same code.

```scrut
$ { mkdir plain && bash "$TESTDIR/fixtures/basic.sh" repo; } >/dev/null 2>&1 || exit 80
```

A directory that is not a repository.

```scrut
$ for tool in diffctx diffctx-py; do $tool plain --diff HEAD >/dev/null 2>&1; echo "$tool $?"; done
diffctx 3
diffctx-py 3
```

A missing directory and an unknown revision.

```scrut
$ doors() { name=$1; shift; diffctx "$@" >/dev/null 2>&1; a=$?; diffctx-py "$@" >/dev/null 2>&1; echo "$name: $a $?"; }; doors 'missing directory' absent --diff HEAD; doors 'unknown revision' repo --diff no-such-revision..HEAD
missing directory: 1 1
unknown revision: 2 2
```

An empty range is an invalid value, so a usage error.

```scrut
$ for tool in diffctx diffctx-py; do $tool repo --diff '' >/dev/null 2>&1; echo "$tool $?"; done
diffctx 2
diffctx-py 2
```
