<!-- severity: medium -->
# The MCP tool describes itself without command-line flags

```scrut
$ comm -12 <(diffctx --help | grep -oE -- '--[a-z][a-z-]+' | sort -u) <(qa-mcp diffctx-mcp tools/list | grep -oE -- '--[a-z][a-z-]+' | sort -u)
```
