"""Smoke check of a released diffctx: a few real invocations of the CLI and the MCP server.

Builds a tiny synthetic git repository (two files, one function calling another, one
pending edit to the callee), runs the released artifact on it and writes `smoke.json`.
The artifact is the PyPI release through `uvx`, or `--bin PATH` (the CLI at PATH and the
`diffctx-mcp` beside it). A hung call fails its check after a generous timeout; no
assertion depends on how long anything took.
"""

from __future__ import annotations

import argparse
import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
from dataclasses import dataclass
from pathlib import Path

TIMEOUT_SECONDS = 600
CALLEE, CALLER, CALLER_FILE, CALLEE_FILE = "helper", "run", "app.py", "lib.py"
FILES = {
    CALLEE_FILE: f"def {CALLEE}(x):\n    return x + 1\n",
    CALLER_FILE: f"from lib import {CALLEE}\n\n\ndef {CALLER}():\n    return {CALLEE}(1)\n",
}
EDITED_CALLEE = f"def {CALLEE}(x):\n    return x + 2\n"
GIT_IDENTITY = ("-c", "user.name=smoke", "-c", "user.email=smoke@example.invalid")


@dataclass
class Check:
    name: str
    passed: bool
    detail: str


def run_checked(argv: list[str], cwd: Path, env: dict[str, str]) -> None:
    subprocess.run(argv, cwd=cwd, env=env, check=True, capture_output=True, timeout=TIMEOUT_SECONDS)


def build_repository(root: Path, env: dict[str, str]) -> None:
    run_checked(["git", "init", "-q", "-b", "main"], root, env)
    for name, text in FILES.items():
        (root / name).write_text(text)
    run_checked(["git", "add", *FILES], root, env)
    run_checked(["git", *GIT_IDENTITY, "commit", "-q", "-m", "init"], root, env)
    (root / CALLEE_FILE).write_text(EDITED_CALLEE)


def run_cli(argv: list[str], cwd: Path, env: dict[str, str]) -> tuple[int, str, str]:
    try:
        done = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, text=True, timeout=TIMEOUT_SECONDS)
    except subprocess.TimeoutExpired:
        return -1, "", f"no answer within {TIMEOUT_SECONDS} s"
    return done.returncode, done.stdout, done.stderr


def check_cli(cli: list[str], version: str, repo: Path, env: dict[str, str]) -> list[Check]:
    checks = []
    code, out, err = run_cli([*cli, "--version"], repo, env)
    printed = out.strip().removeprefix("diffctx").strip()
    checks.append(Check("cli_version", code == 0 and printed == version, f"exit {code}, printed {out.strip()!r}"))

    code, out, err = run_cli([*cli, ".", "--diff", "-f", "md"], repo, env)
    checks.append(Check("cli_diff", code == 0 and CALLEE_FILE in out, f"exit {code}, names {CALLEE_FILE}: {CALLEE_FILE in out}"))

    code, out, err = run_cli([*cli, ".", "--diff", "--mode", "impact", "-f", "md"], repo, env)
    named = CALLER_FILE in out and CALLER in out
    checks.append(Check("cli_impact", code == 0 and named, f"exit {code}, names {CALLER_FILE}::{CALLER}: {named}"))

    code, out, err = run_cli([*cli, ".", "--symbol", CALLEE, "-f", "json"], repo, env)
    try:
        document = json.loads(out)
    except ValueError:
        checks.append(Check("cli_symbol", False, f"exit {code}, stdout is not JSON: {out[:200]!r} {err[:200]!r}"))
        return checks
    named = CALLER_FILE in json.dumps(document) and CALLER in json.dumps(document)
    checks.append(Check("cli_symbol", code == 0 and named, f"exit {code}, JSON names {CALLER_FILE}::{CALLER}: {named}"))
    return checks


class Stdio:
    """A JSON-RPC conversation over a child's stdio: one JSON message per line."""

    def __init__(self, argv: list[str], env: dict[str, str]) -> None:
        self.process = subprocess.Popen(
            argv, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
        )
        self.lines: queue.Queue[str | None] = queue.Queue()
        self.errors: list[str] = []
        threading.Thread(target=self._pump, args=(self.process.stdout, self.lines), daemon=True).start()
        threading.Thread(target=self._drain, daemon=True).start()
        self.next_id = 0

    def _pump(self, stream, sink: queue.Queue[str | None]) -> None:
        for line in stream:
            sink.put(line)
        sink.put(None)

    def _drain(self) -> None:
        self.errors.extend(self.process.stderr)

    def send(self, message: dict) -> None:
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def notify(self, method: str) -> None:
        self.send({"jsonrpc": "2.0", "method": method})

    def request(self, method: str, params: dict) -> dict:
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        while True:
            try:
                line = self.lines.get(timeout=TIMEOUT_SECONDS)
            except queue.Empty:
                raise TimeoutError(f"{method}: no answer within {TIMEOUT_SECONDS} s") from None
            if line is None:
                raise EOFError(f"{method}: the server closed its output; stderr: {''.join(self.errors)[-300:]!r}")
            message = json.loads(line)
            if message.get("id") == self.next_id:
                return message

    def close(self) -> None:
        self.process.stdin.close()
        try:
            self.process.wait(timeout=30)
        except subprocess.TimeoutExpired:
            self.process.terminate()
            self.process.wait()


def check_mcp(server: list[str], repo: Path, env: dict[str, str]) -> list[Check]:
    checks: list[Check] = []
    try:
        conversation = Stdio(server, env)
    except OSError as error:
        return [Check(name, False, f"server did not start: {error}") for name in ("mcp_initialize", "mcp_tools_list", "mcp_call")]
    stage = "mcp_initialize"
    try:
        reply = conversation.request(
            "initialize",
            {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "0"}},
        )
        info = reply.get("result", {}).get("serverInfo")
        checks.append(Check(stage, "result" in reply and info is not None, f"serverInfo {info}"))
        conversation.notify("notifications/initialized")

        stage = "mcp_tools_list"
        reply = conversation.request("tools/list", {})
        names = [tool.get("name") for tool in reply.get("result", {}).get("tools", [])]
        checks.append(Check(stage, "diffctx_context" in names, f"tools {names}"))

        stage = "mcp_call"
        reply = conversation.request(
            "tools/call", {"name": "diffctx_context", "arguments": {"repo_path": str(repo), "mode": "impact"}}
        )
        result = reply.get("result", {})
        text = "".join(part.get("text", "") for part in result.get("content", []))
        named = CALLER_FILE in text and CALLER in text
        failed = "error" in reply or result.get("isError", False)
        checks.append(Check(stage, not failed and named, f"error: {failed}, names {CALLER_FILE}::{CALLER}: {named}"))
    except (TimeoutError, EOFError, ValueError, OSError) as error:
        done = {check.name for check in checks}
        for name in ("mcp_initialize", "mcp_tools_list", "mcp_call"):
            if name not in done:
                checks.append(Check(name, False, str(error) if name == stage else "not reached"))
    finally:
        conversation.close()
    return checks


def commands(version: str, binary: str | None) -> tuple[list[str], list[str], str]:
    if binary:
        path = Path(binary).expanduser().resolve()
        return [str(path)], [str(path.with_name("diffctx-mcp"))], "bin"
    # --isolated: a `uv tool install`ed diffctx of the same version would otherwise answer in place of the release.
    spec = f"diffctx=={version}"
    return (
        ["uvx", "--isolated", "--from", spec, "diffctx"],
        ["uvx", "--isolated", "--from", f"diffctx[mcp]=={version}", "diffctx-mcp"],
        "pypi",
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--bin")
    parser.add_argument("--sha")
    parser.add_argument("--out", default="smoke.json")
    args = parser.parse_args()
    cli, server, channel = commands(args.version, args.bin)
    with tempfile.TemporaryDirectory(prefix="diffctx-smoke-") as scratch:
        repo = Path(scratch) / "repo"
        repo.mkdir()
        env = {k: v for k, v in os.environ.items() if k != "DIFFCTX_HOOK_BIN"}
        env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull, DIFFCTX_CACHE_DIR=str(Path(scratch) / "cache"))
        build_repository(repo, env)
        checks = check_cli(cli, args.version, repo, env) + check_mcp(server, repo, env)
    report = {
        "sha": args.sha,
        "version": args.version,
        "channel": channel,
        "checks": [check.__dict__ for check in checks],
        "passed": all(check.passed for check in checks),
    }
    Path(args.out).write_text(json.dumps(report, indent=2) + "\n")
    for check in checks:
        print(f"{'ok  ' if check.passed else 'FAIL'} {check.name}: {check.detail}", file=sys.stderr)
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
