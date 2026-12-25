"""Starts the locked diffctx in the user's project: uv runs it from the plugin folder."""

import os
import sys

from diffctx.cli import main

if __name__ == "__main__":
    os.chdir(os.environ.get("CLAUDE_PROJECT_DIR") or ".")
    sys.exit(main())
