"""Starts the locked diffctx in the user's project: uv runs it from the plugin folder."""

import os

from diffctx.cli import main

if __name__ == "__main__":
    os.chdir(os.environ.get("CLAUDE_PROJECT_DIR") or ".")
    main()
