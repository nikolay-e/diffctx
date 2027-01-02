from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path
from typing import ClassVar

import pytest
import yaml

PROJECT_ROOT = Path(__file__).parent.parent

UVX_ARGS = ["--from", "diffctx[mcp]", "diffctx-mcp"]


def _load(name: str) -> dict:
    return json.loads((PROJECT_ROOT / name).read_text(encoding="utf-8"))


# The last release, which is what every manifest below pins; the tree itself is
# a development version after it (tests/test_version_consistency.py).
RELEASED = _load("server.json")["version"]


PLUGIN_LAUNCH = [
    "run",
    "--directory",
    "${CLAUDE_PLUGIN_ROOT}",
    "--project",
    "${CLAUDE_PLUGIN_ROOT}",
    "--frozen",
    "--isolated",
    "--no-dev",
    "--no-build",
    "--no-config",
    "--no-python-downloads",
    "${CLAUDE_PLUGIN_ROOT}/run.py",
]


class TestSuiteTiming:
    def test_no_test_is_cut_short_by_the_wall_clock(self):
        # #529: Windows has no SIGALRM, so pytest-timeout's thread method
        # os._exit()s the xdist worker past the limit, and a slow test on a
        # loaded runner reads as an anonymous "worker crashed". A hang fails
        # the CI job's timeout-minutes instead.
        pytest_options = tomllib.loads((PROJECT_ROOT / "pyproject.toml").read_text(encoding="utf-8"))["tool"]["pytest"]
        assert "timeout" not in pytest_options["ini_options"]
        marker = re.compile(r"^\s*@pytest\.mark\.timeout\(", re.MULTILINE)
        timed = [p.name for p in (PROJECT_ROOT / "tests").rglob("*.py") if marker.search(p.read_text(encoding="utf-8"))]
        assert timed == []


class TestRegistryManifest:
    """server.json is the immutable source for the official MCP registry:
    a bad version or an over-long description fails the publish AFTER the
    PyPI release already shipped, burning the version number."""

    def test_name_is_the_verified_namespace(self):
        assert _load("server.json")["name"] == "io.github.nikolay-e/diffctx"

    def test_description_within_registry_schema_cap(self):
        assert len(_load("server.json")["description"]) <= 100

    def test_package_invocation_is_the_documented_uvx_command(self):
        pkg = _load("server.json")["packages"][0]
        assert pkg["identifier"] == "diffctx"
        assert pkg["transport"]["type"] == "stdio"
        args = []
        for arg in pkg["runtimeArguments"]:
            if arg["type"] == "named":
                args += [arg["name"], arg["value"]]
            else:
                args.append(arg["value"])
        assert args == UVX_ARGS

    def test_pypi_readme_carries_the_ownership_marker(self):
        """The registry proves PyPI package ownership by finding this exact
        literal (one space after the colon, case-sensitive) in the published
        description. Dropping it from README.md breaks every future publish."""
        readme = (PROJECT_ROOT / "README.md").read_text(encoding="utf-8")
        assert "mcp-name: io.github.nikolay-e/diffctx" in readme


class TestClaudePlugin:
    def test_manifest_version_matches_package(self):
        assert _load("plugin/.claude-plugin/plugin.json")["version"] == RELEASED

    def test_marketplace_lists_the_plugin_folder(self):
        [entry] = _load(".claude-plugin/marketplace.json")["plugins"]
        assert entry["name"] == _load("plugin/.claude-plugin/plugin.json")["name"]
        assert (PROJECT_ROOT / entry["source"] / ".claude-plugin" / "plugin.json").is_file()

    def test_plugin_mcp_json_starts_the_locked_package(self):
        """Anthropic's plugin directory takes Python code only from a uv.lock,
        with these options in this order and no `UV_*` in the server's env
        (claude.com/docs/plugins/pre-submission-checklist, "Pin the packages")."""
        server = _load("plugin/.mcp.json")["mcpServers"]["diffctx"]
        assert server == {"command": "uv", "args": [*PLUGIN_LAUNCH, "mcp"]}

    def test_plugin_uv_lock_pins_the_launcher_tree_from_pypi(self):
        """The directory takes the uv.lock beside .mcp.json as the launcher's
        dependency tree: exact versions, a registry source and hashes for every
        package, the launched one at the version the launcher names."""

        plugin = PROJECT_ROOT / "plugin"
        manifest = tomllib.loads((plugin / "pyproject.toml").read_text(encoding="utf-8"))
        # The directory refuses a [tool] or [build-system] table and a dynamic field beside the lock.
        assert set(manifest) == {"project"}
        project = manifest["project"]
        assert "dynamic" not in project
        assert project["dependencies"] == [f"diffctx[mcp]=={RELEASED}"]

        lock_path = plugin / "uv.lock"
        # Past 256 KiB the directory does not read a file and holds the version.
        assert lock_path.stat().st_size < 256 * 1024
        packages = tomllib.loads(lock_path.read_text(encoding="utf-8"))["package"]
        [root] = [p for p in packages if p["source"] == {"virtual": "."}]
        assert root["name"] == project["name"]
        locked = [p for p in packages if p is not root]
        assert {"diffctx", "mcp", "pathspec", "pydantic", "anyio"} <= {p["name"] for p in locked}
        for package in locked:
            assert package["source"] == {"registry": "https://pypi.org/simple"}, package["name"]
            assert package.get("wheels"), f"{package['name']}: --no-build installs wheels alone"
            artifacts = package["wheels"] + ([package["sdist"]] if "sdist" in package else [])
            assert all(a["hash"].startswith("sha256:") for a in artifacts), package["name"]
        [diffctx] = [p for p in locked if p["name"] == "diffctx"]
        assert diffctx["version"] == RELEASED

    def test_mcp_json_is_self_bootstrapping(self):
        server = _load(".mcp.json")["mcpServers"]["diffctx"]
        assert server["command"] == "uvx"
        assert server["env"]["UV_ISOLATED"] == "1"
        assert server["args"] == UVX_ARGS

    @pytest.mark.parametrize("command", ["diffctx", "impact", "commit"])
    def test_skill_has_frontmatter_and_a_real_tool(self, command):
        """Plugin commands instruct the model to call an MCP tool by name;
        a tool rename that skips these files ships a plugin whose commands
        reference nothing."""
        text = (PROJECT_ROOT / "plugin" / "skills" / command / "SKILL.md").read_text(encoding="utf-8")
        front = re.match(r"\A---\n(.*?)\n---\n", text, re.DOTALL)
        assert front
        assert "description:" in front.group(1)

        # Tool-name-shaped references, not every backticked word: the commands
        # also name parameters (`diff_ref`, `fragment_ids`) and values
        # (`"locate"`). The pattern was `get_[a-z_]+` until #127 renamed the tool,
        # at which point it matched nothing and the assertion below was the only
        # thing that noticed.
        referenced = set(re.findall(r"`(diffctx_[a-z_]+|get_[a-z_]+)`", text))
        assert referenced

        pytest.importorskip("mcp")
        from diffctx.mcp import server as mcp_server

        exported = {t.name for t in mcp_server.mcp._tool_manager.list_tools()}
        assert referenced <= exported, f"unknown tools referenced: {referenced - exported}"


class TestPluginEvalMock:
    def test_the_eval_tool_listing_is_the_server_s_own(self):
        """#320: the plugin evals serve `diffctx_context` from a mock, and a
        listing that drifted from the server measured a tool nobody ships
        (an old description, `mode` defaulting to locate, no `symbol`).

        `plugin/` follows the published engine, and the post-publish finalize
        moves it: the mock is the server's own listing only
        while the plugin pins this tree's engine version."""
        pytest.importorskip("mcp")
        import asyncio

        from diffctx import __version__
        from diffctx.mcp.server import mcp as server

        pin = re.search(r"diffctx\[mcp\]==([^\"\s]+)", (PROJECT_ROOT / "plugin" / "pyproject.toml").read_text(encoding="utf-8"))
        pinned = pin.group(1) if pin else None
        if pinned != __version__:
            pytest.skip(
                f"plugin/ pins engine {pinned}, this tree is {__version__}: the mock follows the published engine "
                "and the post-publish finalize moves it"
            )

        live = {
            t.name: {
                k: v
                for k, v in t.model_dump(by_alias=True, exclude_none=True, mode="json").items()
                if k in ("name", "description", "inputSchema")
            }
            for t in asyncio.run(server.list_tools())
        }
        mocked = _load("plugin/evals/mocks/diffctx/_tools.json")["tools"]
        assert [t["name"] for t in mocked] == ["diffctx_context"]
        assert all(t == live[t["name"]] for t in mocked)

    @pytest.mark.skipif(sys.platform == "win32", reason="the case fixture is a bash script")
    @pytest.mark.parametrize("mode", ["impact", "pack"])
    def test_the_eval_answers_are_the_server_s_own(self, tmp_path, mode):
        """#320: `review-last-commit` scores whether the review reached these
        answers, so they must be what the server says on the case's fixture.
        The impact mock had gone stale: it said `is_slow` had no static test
        link after the engine had learned it is reachable from its test."""
        pytest.importorskip("mcp")
        import asyncio
        import subprocess

        from diffctx.mcp.server import mcp as server

        case = PROJECT_ROOT / "plugin" / "evals" / "review-last-commit"
        repo = tmp_path / "cwd"
        repo.mkdir()
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        subprocess.run(["bash", str(case / "fixture.sh")], cwd=repo, env=env, check=True, capture_output=True)
        answer = asyncio.run(
            server.call_tool("diffctx_context", {"repo_path": str(repo), "diff_ref": "HEAD~1..HEAD", "mode": mode})
        )
        mocked = (case / "mocks" / "diffctx" / f"{mode}.txt").read_text(encoding="utf-8")
        # The end-of-file hook keeps one final newline in the stored copy.
        assert answer.content[0].text.rstrip("\n") == mocked.rstrip("\n")


class TestPluginHook:
    HOOKS = PROJECT_ROOT / "plugin" / "hooks"

    def test_hooks_json_wires_the_session_start_and_impact_around_git(self):
        hooks = _load("plugin/hooks/hooks.json")["hooks"]
        [start] = hooks["SessionStart"]
        [session] = start["hooks"]
        assert session["command"].endswith("/hooks/diffctx-session.sh")
        # Shown 45 times, used never: no host hands the line to a subagent.
        assert "SubagentStart" not in hooks
        assert "SubagentStart" not in _load("plugins/diffctx/com.openai/hooks/hooks.json")["hooks"]
        # A line that exits non-zero comes as PostToolUseFailure, and its commit landed all the same (#532).
        for event in ("PreToolUse", "PostToolUse", "PostToolUseFailure"):
            [entry] = hooks[event]
            # A Grep-tool search is answered after it ran (#337); the gate stays on Bash.
            assert entry["matcher"] == ("Bash" if event == "PreToolUse" else "Bash|Grep")
            [hook] = entry["hooks"]
            assert hook["command"].endswith("/hooks/diffctx-impact.sh")
            assert hook["timeout"] > _diffctx_hook_deadline()
        assert sorted(p.name for p in self.HOOKS.glob("*.sh")) == ["diffctx-impact.sh", "diffctx-session.sh"]
        for script in self.HOOKS.glob("*.sh"):
            assert os.access(script, os.X_OK)
            assert script.read_text(encoding="utf-8").splitlines()[-1] == "exit 0"

    def test_the_hooks_run_only_the_locked_package(self):
        """The directory runs code from the reviewed repository or a locked
        package, written plainly in the command (1.18.1 was refused for
        downloading the release binary). Both scripts launch as the MCP server
        does, so the packages its start cached are the ones the git hook finds
        offline."""
        launch = " ".join(["uv", *(f'"{a}"' if "$" in a else a for a in PLUGIN_LAUNCH)])
        for name in ("diffctx-impact.sh", "diffctx-session.sh"):
            text = (self.HOOKS / name).read_text(encoding="utf-8")
            assert text.count(launch) == 1, name
            for fetcher in ("curl", "wget", "releases/download", "checksums", "constraints"):
                assert fetcher not in text, (name, fetcher)
        impact = (self.HOOKS / "diffctx-impact.sh").read_text(encoding="utf-8")
        assert "export UV_OFFLINE=1" in impact
        assert f'spec="diffctx[mcp]=={RELEASED}"' in impact
        assert '"${args[@]}"' in impact
        session = (self.HOOKS / "diffctx-session.sh").read_text(encoding="utf-8")
        assert f"({launch} --version </dev/null" in session
        assert f"uvx diffctx=={RELEASED} . --diff --mode impact -f md" in session
        assert f"uvx diffctx=={RELEASED} . --symbol NAME -f md" in session
        assert "&)" in session
        assert _load("plugin/hooks/hooks.json")["hooks"]["SessionStart"][0]["hooks"][0]["timeout"] <= 10

    def test_the_skills_name_the_pinned_package(self):
        """The no-MCP fallback in each skill is a command the model runs, so it
        carries the exact version too; cd.yml bumps it with the hooks."""
        for skill in sorted((PROJECT_ROOT / "plugin" / "skills").glob("*/SKILL.md")):
            text = skill.read_text(encoding="utf-8")
            specs = re.findall(r"uvx (diffctx\S*)", text)
            assert specs, skill
            assert all(spec == f"diffctx=={RELEASED}" for spec in specs), (skill, specs)

    def test_the_hook_options_are_declared(self):
        options = _load("plugin/.claude-plugin/plugin.json")["userConfig"]
        assert options["impact_hook"]["type"] == "boolean"
        assert options["impact_hook"]["default"] is True
        assert options["impact_gate"]["type"] == "boolean"
        assert options["impact_gate"]["default"] is False

    @pytest.mark.parametrize("command", ["diffctx", "impact", "commit"])
    def test_skill_descriptions_fit_the_trigger_cap(self, command):
        text = (PROJECT_ROOT / "plugin" / "skills" / command / "SKILL.md").read_text(encoding="utf-8")
        front = re.match(r"\A---\n(.*?)\n---\n", text, re.DOTALL).group(1)
        description = re.search(r"^description:\s*(.*)$", front, re.MULTILINE).group(1)
        assert len(description) < 1536


def _diffctx_hook_deadline() -> int:
    source = (PROJECT_ROOT / "crates" / "diffctx-native" / "src" / "hook.rs").read_text(encoding="utf-8")
    return int(re.search(r"HOOK_DEADLINE_SECS: u64 = (\d+)", source).group(1))


class TestAgentPlugin:
    """plugins/diffctx/ is the shared Agent Plugins 1.0 + Antigravity + Gemini CLI
    bundle: Antigravity (`agy plugin install`), Codex (`.agents/plugins/marketplace.json`)
    and Gemini CLI (`gemini-extension.json`) all read this directory."""

    PLUGIN = PROJECT_ROOT / "plugins" / "diffctx"

    def test_manifest_conforms_to_antigravity_and_agent_plugins_contracts(self):
        manifest = _load("plugins/diffctx/plugin.json")
        assert manifest["$schema"] == "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json"
        assert re.fullmatch(r"^[a-z0-9]+(-[a-z0-9]+)*$", manifest["name"])
        assert manifest["name"] == "diffctx"
        assert manifest["displayName"] == "diffctx"
        assert manifest["version"] == RELEASED
        assert manifest["license"] == "LicenseRef-PolyForm-Shield-1.0.0"
        assert (self.PLUGIN / manifest["logo"]).is_file()
        assert 1 <= len(manifest["suggestedPrompts"]) <= 3
        assert all(p.strip() for p in manifest["suggestedPrompts"])

        ui = manifest["extensions"]["com.openai"]["interface"]
        assert len(ui["shortDescription"]) <= 30
        assert ui["category"] == "Developer Tools"
        assert (self.PLUGIN / ui["logo"]).is_file()
        assert (self.PLUGIN / ui["composerIcon"]).is_file()

        [entry] = _load(".agents/plugins/marketplace.json")["plugins"]
        assert entry["name"] == manifest["name"]
        assert entry["source"] == {"source": "local", "path": "./plugins/diffctx"}
        assert (PROJECT_ROOT / entry["source"]["path"] / "plugin.json").is_file()

    @pytest.mark.parametrize(
        "rel",
        [
            "plugins/diffctx/mcp_config.json",
            "plugins/diffctx/mcp.json",
            "plugins/diffctx/gemini-extension.json",
        ],
    )
    def test_mcp_configs_pin_the_released_package(self, rel):
        doc = _load(rel)
        if "version" in doc:
            assert doc["version"] == RELEASED
        server = doc["mcpServers"]["diffctx"]
        assert server["command"] == "uvx"
        assert server["env"]["UV_ISOLATED"] == "1"
        assert server["args"] == [f"diffctx[mcp]=={RELEASED}", "mcp"]

    # Each host reads its own hook file; all of them run the one bridge with that host's row.
    HOOK_FILES: ClassVar[dict[str, tuple[str, str, str]]] = {
        "agy": ("hooks.json", "python3 ./scripts/diffctx-hook.py agy", "run_command"),
        "codex": ("com.openai/hooks/hooks.json", 'python3 "${PLUGIN_ROOT}/scripts/diffctx-hook.py" codex', "Bash"),
        "gemini": ("hooks/hooks.json", 'python3 "${extensionPath}${/}scripts${/}diffctx-hook.py" gemini', "run_shell_command"),
    }

    @pytest.mark.parametrize("host", sorted(HOOK_FILES))
    def test_each_host_hook_file_runs_the_bridge_as_that_host(self, host):
        rel, command, shell = self.HOOK_FILES[host]
        doc = _load(f"plugins/diffctx/{rel}")
        events = doc["diffctx-impact"] if host == "agy" else doc["hooks"]
        handlers = []
        for event, entries in events.items():
            for entry in entries:
                group = entry.get("hooks", [entry])
                if "matcher" in entry and event not in ("SessionStart",):
                    assert shell in entry["matcher"].split("|"), (host, event)
                    assert all(h["timeout"] > _diffctx_hook_deadline() * (1000 if host == "gemini" else 1) for h in group)
                handlers.extend(group)
        assert handlers, host
        assert all(h["command"] == command for h in handlers), host
        if host == "codex":
            assert _load("plugins/diffctx/plugin.json")["extensions"]["com.openai"]["hooks"] == f"./{rel}"

    def test_bridge_script_pins_the_release_and_carries_no_host_paths(self):
        script = self.PLUGIN / "scripts" / "diffctx-hook.py"
        if sys.platform != "win32":
            assert os.access(script, os.X_OK)
        text = script.read_text(encoding="utf-8")
        assert f'"diffctx[mcp]=={RELEASED}"' in text
        assert f"uvx diffctx=={RELEASED} . --diff --mode impact -f md" in text
        assert f"uvx diffctx=={RELEASED} . --symbol NAME -f md" in text
        assert "import fcntl" not in text, "fcntl does not exist on Windows"
        for forbidden in ("curl", "wget", "releases/download", "/Users/", "/home/"):
            assert forbidden not in text, forbidden

    def test_rule_and_gemini_context_match_and_carry_no_host_paths(self):
        gemini = _load("plugins/diffctx/gemini-extension.json")
        rule = self.PLUGIN / gemini["contextFileName"]
        assert rule.is_file()
        text = rule.read_text(encoding="utf-8")
        assert text.startswith("---\ntrigger: always_on\n")
        assert "`diffctx_context`" in text
        assert not re.search("/Users/|/home/", text)

    @pytest.mark.parametrize("skill_name", ["diffctx", "diffctx-impact", "diffctx-commit"])
    def test_skills_match_folder_name_pin_release_and_reference_exported_tools(self, skill_name):
        path = self.PLUGIN / "skills" / skill_name / "SKILL.md"
        text = path.read_text(encoding="utf-8")
        front = re.match(r"\A---\n(.*?)\n---\n", text, re.DOTALL)
        assert front, skill_name
        name_match = re.search(r"^name:\s*(\S+)\s*$", front.group(1), re.MULTILINE)
        desc_match = re.search(r"^description:\s*(.+)$", front.group(1), re.MULTILINE)
        assert name_match.group(1) == skill_name
        assert len(desc_match.group(1)) <= 1024
        assert not re.search("/Users/|/home/", text)

        specs = re.findall(r"uvx (diffctx\S*)", text)
        assert specs, skill_name
        assert all(spec == f"diffctx=={RELEASED}" for spec in specs), (skill_name, specs)

        referenced = set(re.findall(r"`(diffctx_[a-z_]+|get_[a-z_]+)`", text))
        assert referenced
        pytest.importorskip("mcp")
        from diffctx.mcp import server as mcp_server

        exported = {t.name for t in mcp_server.mcp._tool_manager.list_tools()}
        assert referenced <= exported, f"unknown tools referenced: {referenced - exported}"


class TestDistributionPins:
    def test_glama_manifest_names_the_maintainer(self):
        assert "nikolay-e" in _load("glama.json")["maintainers"]

    def test_action_default_version_matches_package(self):
        action = (PROJECT_ROOT / "action.yml").read_text(encoding="utf-8")
        m = re.search(r"diffctx-version:.*?default:\s*([\d.]+)", action, re.DOTALL)
        assert m
        assert m.group(1) == RELEASED

    def test_action_says_what_a_prerelease_tag_installs(self):
        """A pin on `v2.0.0-rc.3` installed 1.20.0 and nothing said so (fj#493)."""
        action = yaml.safe_load((PROJECT_ROOT / "action.yml").read_text(encoding="utf-8"))
        said = " ".join(action["inputs"]["diffctx-version"]["description"].split())
        assert "A prerelease tag of this Action installs the last stable release unless this names the prerelease" in said

    def test_action_docs_pin_a_tag_that_carries_the_action(self):
        """v1.12.2 and older tags predate action.yml — `uses: @<tag>` on them
        fails to resolve. The docs pin must never point below 1.12.3."""
        docs = (PROJECT_ROOT / "docs/product/github-action.md").read_text(encoding="utf-8")
        pins = {tuple(map(int, v.split("."))) for v in re.findall(r"nikolay-e/diffctx@v([\d.]+)", docs)}
        assert pins
        release = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", RELEASED)
        assert release, f"non-release version string: {RELEASED}"
        current = tuple(map(int, release.groups()))
        for pin in pins:
            assert (1, 12, 3) <= pin <= current

    def test_every_installer_platform_is_built_and_checksummed(self, tmp_path):
        """#288: install.js mapped six platforms while the release built four, so
        `npx diffctx` failed on Intel macOS and Windows on ARM until a release
        caught up; publish-extras only notices once the release is out."""
        install = (PROJECT_ROOT / "packaging/npm/install.js").read_text(encoding="utf-8")
        installer = dict(re.findall(r"target: '([\w-]+)', archive: '([\w.]+)'", install))
        jobs = yaml.safe_load((PROJECT_ROOT / ".github/workflows/cd.yml").read_text(encoding="utf-8"))["jobs"]
        built = {e["target"]: e["archive"] for e in jobs["build-binaries"]["strategy"]["matrix"]["include"]}
        wheels = {e["target"] for e in jobs["build-wheels"]["strategy"]["matrix"]["include"]}
        assert len(installer) == 6
        assert installer == built
        assert wheels == set(built)
        spec = importlib.util.spec_from_file_location("render_packaging", PROJECT_ROOT / "scripts" / "render_packaging.py")
        render = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(render)
        assets = {f"diffctx-1.0.0-{target}.{archive}" for target, archive in installer.items()}
        for name in assets:
            (tmp_path / name).write_bytes(b"x")
        assert set(render.collect_checksums(tmp_path, "1.0.0")) == assets

    @pytest.mark.skipif(shutil.which("node") is None or sys.platform == "win32", reason="needs node and a POSIX shell")
    def test_the_first_run_installs_what_no_install_script_did(self, tmp_path):
        """npm 12 runs no install script by default, so `npx diffctx` had no binary (fj#589).
        Only GitHub is replaced: `served.js` answers the download from a local archive."""
        package = tmp_path / "diffctx"
        shutil.copytree(PROJECT_ROOT / "packaging/npm", package, ignore=shutil.ignore_patterns("diffctx"))
        manifest = json.loads((package / "package.json").read_text(encoding="utf-8"))
        (package / "package.json").write_text(json.dumps({**manifest, "version": "9.9.9"}), encoding="utf-8")
        binary = tmp_path / "diffctx-binary"
        binary.write_text('#!/bin/sh\necho "ran $1"\n', encoding="utf-8")
        binary.chmod(0o755)
        archive = tmp_path / "served.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(binary, arcname="diffctx")
        targets = re.findall(r"target: '([\w-]+)', archive: 'tar.gz'", (package / "install.js").read_text(encoding="utf-8"))
        served = tmp_path / "served.js"
        served.write_text(
            "const { Readable } = require('node:stream'); const fs = require('node:fs');\n"
            "require('node:https').get = (url, options, answer) => {\n"
            f"  fs.appendFileSync({str(tmp_path / 'asked')!r}, url + '\\n');\n"
            f"  const body = Readable.from([fs.readFileSync({str(archive)!r})]);\n"
            "  answer(Object.assign(body, { statusCode: 200, headers: {} }));\n"
            "  return { on() {} };\n"
            "};\n",
            encoding="utf-8",
        )

        def run(checksum: str) -> subprocess.CompletedProcess[str]:
            sums = {f"diffctx-9.9.9-{target}.tar.gz": checksum for target in targets}
            (package / "checksums.json").write_text(json.dumps(sums), encoding="utf-8")
            command = ["node", str(package / "bin/diffctx.js"), "--version"]
            env = {**os.environ, "NODE_OPTIONS": f"--require {served}"}
            return subprocess.run(command, env=env, capture_output=True, text=True, check=False)

        refused = run("0" * 64)
        assert refused.returncode == 1
        assert "checksum mismatch" in refused.stderr
        assert not (package / "bin/diffctx").exists()

        good = hashlib.sha256(archive.read_bytes()).hexdigest()
        for _ in range(2):
            assert run(good).stdout == "ran --version\n"
        assert len((tmp_path / "asked").read_text(encoding="utf-8").splitlines()) == 2, "the second run downloads nothing"

    def test_every_workflow_rust_pin_is_the_toolchain_file(self):
        """A pin that missed a bump (maturin-action's rust-toolchain stayed at
        1.92.0 under a 1.100.0 toolchain file) adds the cross target to a
        toolchain the build never uses: the Intel-Mac wheel failed with
        "can't find crate for core" only at release time."""
        channel = tomllib.loads((PROJECT_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]
        pins = {
            (wf.name, v)
            for wf in (PROJECT_ROOT / ".github/workflows").glob("*.yml")
            for v in re.findall(r"(?m)^\s*(?:rust-)?toolchain:\s*['\"]?(\d+\.\d+(?:\.\d+)?)", wf.read_text(encoding="utf-8"))
        }
        assert pins
        assert {pin for pin in pins if pin[1] != channel} == set()

    def test_cd_republishes_the_registry_with_oidc(self):
        """The registry version must track releases; the job doing that needs
        the OIDC grant or it fails only at release time."""
        cd = (PROJECT_ROOT / ".github/workflows/cd.yml").read_text(encoding="utf-8")
        job = re.search(r"publish-mcp-registry:.*?(?=\n  [a-z-]+:\n)", cd, re.DOTALL)
        assert job
        assert "id-token: write" in job.group(0)
        assert "login github-oidc" in job.group(0)

    def test_mcp_publisher_download_is_pinned_and_verified(self):
        """The release assets are named linux_amd64 (Go convention), not the
        uname -m x86_64 — and an unpinned binary download in a publishing job
        is a supply-chain hole. Both invariants live or die together here."""
        cd = (PROJECT_ROOT / ".github/workflows/cd.yml").read_text(encoding="utf-8")
        job = re.search(r"publish-mcp-registry:.*?(?=\n  [a-z-]+:\n)", cd, re.DOTALL)
        assert job
        assert "mcp-publisher_linux_amd64.tar.gz" in job.group(0)
        assert "sha256sum -c" in job.group(0)
        assert re.search(r"PUBLISHER_SHA256=[0-9a-f]{64}", job.group(0))


class TestNativeModuleStub:
    def test_stub_names_match_the_runtime_module(self):
        """diffctx._diffctx ships a .pyi so editor type-checkers see the
        native surface; a stub that drifts from the module is worse than
        none. Names must match exactly in both directions."""
        import ast

        import diffctx._diffctx as native

        runtime = {n for n in dir(native) if not n.startswith("_")}
        tree = ast.parse((PROJECT_ROOT / "src/diffctx/_diffctx.pyi").read_text(encoding="utf-8"))
        stubbed = {node.name for node in tree.body if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))}
        # Module-level constants are part of the surface too: the engine exports
        # the shipped defaults so the Python layers stop restating them (#175),
        # and a stub that omits them hides exactly the names callers should be
        # reading instead of hardcoding.
        stubbed |= {
            target.id for node in tree.body if isinstance(node, ast.AnnAssign) and isinstance(target := node.target, ast.Name)
        }
        assert stubbed == runtime, f"stub-only: {stubbed - runtime}; runtime-only: {runtime - stubbed}"


class TestLandingPageClaims:
    """The landing page is where a stranger decides whether to adopt the tool.

    Its headline comparison shipped for months as `48,210 -> 6,930 tokens, 7x`
    with no source anywhere — not on the page, not in the repository. Three
    independent first-visit probes all reached the same verdict: the one number
    meant to justify adoption could not be checked. A figure a reader cannot
    reproduce is worth less than no figure, so the gate is provenance, not the
    value: the stat block must name a public commit and the command that
    produces it. The numbers themselves are deliberately NOT pinned here — they
    move with the engine, and a test that froze them would only teach the next
    author to edit the test.
    """

    @staticmethod
    def _ratio_block() -> str:
        html = (PROJECT_ROOT / "docs" / "index.html").read_text(encoding="utf-8")
        start = html.index('<div class="ratio">')
        return html[start : html.index("</div>", html.index('class="source"'))]

    def test_the_headline_comparison_names_its_source(self):
        block = self._ratio_block()
        assert re.search(r'href="https://github\.com/[^"]+/commit/[0-9a-f]{7,40}"', block), (
            "the headline stat must link the commit it was measured on"
        )
        assert "diffctx . --diff" in block, "the headline stat must show the command that reproduces it"
        assert "o200k" in block, "the headline stat must name the tokenizer it counted with"

    def test_every_demo_dial_names_the_flag_it_stands_for(self):
        html = (PROJECT_ROOT / "docs" / "index.html").read_text(encoding="utf-8")
        from diffctx.cli import _build_main_parser

        flags = {o for a in _build_main_parser(prog="diffctx", version="x")._actions for o in a.option_strings}
        for dial in ("alpha", "tau", "budget"):
            start = html.index(f'<label for="{dial}"')
            label = html[start : html.index("</label", start)]
            named = re.findall(r"--[a-z][a-z-]*", label)
            assert named, f"the {dial} dial does not say which flag it is"
            assert set(named) <= flags, f"the {dial} dial names a flag the CLI does not have: {named}"


class TestLandingPagePwa:
    """The Pages site installs and opens offline: a manifest whose icons are
    real PNGs of the declared size, and a service worker the page registers
    whose precache names only files that exist."""

    DOCS = PROJECT_ROOT / "docs"

    @staticmethod
    def _png_size(path: Path) -> tuple[int, int]:
        header = path.read_bytes()[:24]
        assert header[:8] == b"\x89PNG\r\n\x1a\n", path
        return int.from_bytes(header[16:20], "big"), int.from_bytes(header[20:24], "big")

    def test_manifest_icons_exist_at_their_declared_sizes(self):
        manifest = json.loads((self.DOCS / "manifest.webmanifest").read_text(encoding="utf-8"))
        purposes = set()
        for icon in manifest["icons"]:
            path = self.DOCS / icon["src"].removeprefix("/")
            width, height = self._png_size(path)
            assert icon["sizes"] == f"{width}x{height}", path
            purposes.add(icon["purpose"])
        assert purposes == {"any", "maskable"}
        assert manifest["display"] == "standalone"
        assert manifest["theme_color"] == manifest["background_color"]

    def test_page_links_the_manifest_and_registers_the_worker(self):
        page = (self.DOCS / "index.html").read_text(encoding="utf-8")
        assert 'rel="manifest" href="/manifest.webmanifest"' in page
        assert 'rel="apple-touch-icon" href="/icons/apple-touch-icon.png"' in page
        assert (self.DOCS / "icons/apple-touch-icon.png").is_file()
        assert 'serviceWorker.register("/sw.js")' in page

    def test_the_site_root_serves_a_favicon(self):
        # Chrome requests /favicon.ico on its own whatever the page declares;
        # a 404 there is the console error every first visit logged.
        assert (self.DOCS / "favicon.ico").read_bytes()[:4] == b"\x00\x00\x01\x00"

    @staticmethod
    def _precached() -> list[str]:
        worker = (PROJECT_ROOT / "docs" / "sw.js").read_text(encoding="utf-8")
        shell = re.search(r"SHELL_FILES = \[([^\]]+)\]", worker)
        assert shell is not None
        return re.findall(r'"([^"]+)"', shell.group(1))

    def test_worker_precache_names_only_files_that_exist(self):
        for entry in self._precached():
            target = self.DOCS / (entry.removeprefix("./") or "index.html")
            # Pages renders product/*.md to *.html; the source is what the
            # repository holds.
            assert target.is_file() or target.with_suffix(".md").is_file(), entry

    def test_every_manifest_shortcut_is_precached(self):
        manifest = json.loads((self.DOCS / "manifest.webmanifest").read_text(encoding="utf-8"))
        precached = {entry.removeprefix("./") for entry in self._precached()}
        for shortcut in manifest["shortcuts"]:
            assert shortcut["url"].removeprefix("/") in precached, shortcut


class TestLandingPageDiscoverability:
    """Search engines index the host docs/CNAME names: every absolute URL the
    site publishes lives on it, and the sitemap lists only pages that exist."""

    DOCS = PROJECT_ROOT / "docs"

    def _origin(self) -> str:
        return "https://" + (self.DOCS / "CNAME").read_text(encoding="utf-8").strip()

    def test_canonical_urls_name_the_custom_domain(self):
        page = (self.DOCS / "index.html").read_text(encoding="utf-8")
        origin = self._origin()
        assert f'<link rel="canonical" href="{origin}/" />' in page
        assert f'property="og:url" content="{origin}/"' in page
        assert "github.io" not in page
        card = re.search(r'property="og:image" content="([^"]+)"', page)
        assert card is not None
        assert card.group(1).startswith(origin + "/"), card.group(1)
        image = self.DOCS / card.group(1).removeprefix(origin + "/")
        assert TestLandingPagePwa._png_size(image) == (1200, 630)

    def test_robots_points_at_the_sitemap(self):
        robots = (self.DOCS / "robots.txt").read_text(encoding="utf-8")
        assert f"Sitemap: {self._origin()}/sitemap.xml" in robots.splitlines()

    def test_sitemap_lists_only_published_pages(self):
        origin = self._origin()
        locs = re.findall(r"<loc>([^<]+)</loc>", (self.DOCS / "sitemap.xml").read_text(encoding="utf-8"))
        assert f"{origin}/" in locs
        for loc in locs:
            assert loc.startswith(origin + "/"), loc
            target = self.DOCS / (loc.removeprefix(origin + "/") or "index.html")
            assert target.is_file() or target.with_suffix(".md").is_file(), loc

    def test_sitemap_lists_every_product_page(self):
        locs = set(re.findall(r"<loc>([^<]+)</loc>", (self.DOCS / "sitemap.xml").read_text(encoding="utf-8")))
        for page in (self.DOCS / "product").glob("*.md"):
            assert f"{self._origin()}/product/{page.stem}.html" in locs, page.name

    def test_every_product_page_has_its_own_description(self):
        seen: dict[str, str] = {}
        for page in sorted((self.DOCS / "product").glob("*.md")):
            front = re.match(r'---\ndescription: "([^"]{50,170})"\n---\n', page.read_text(encoding="utf-8"))
            assert front is not None, page.name
            assert front.group(1) not in seen, (page.name, seen.get(front.group(1)))
            seen[front.group(1)] = page.name

    def test_no_page_loads_from_another_origin(self):
        # A font CDN or a script host learns the address of every reader; the
        # Jekyll theme's own layout loads anchor-js from one, hence ours.
        loaded = re.compile(
            r'<(?:script|link|img|iframe)\b(?![^>]*rel="canonical")[^>]*\b(?:src|href)="(?:https?:)?//[^"]+"', re.I
        )
        for page in [self.DOCS / "index.html", self.DOCS / "_layouts" / "default.html"]:
            assert loaded.findall(page.read_text(encoding="utf-8")) == [], page.name


class TestLicenseSurfaces:
    """Every distribution surface declares PolyForm Shield 1.0.0 and preserves
    the required attribution and line-of-business notices."""

    def test_license_file_carries_shield_terms_and_required_notices(self):
        assert not (PROJECT_ROOT / "LICENSE").exists()
        text = (PROJECT_ROOT / "LICENSE.md").read_text(encoding="utf-8")
        assert text.startswith("# PolyForm Shield License 1.0.0\n")
        assert "\nRequired Notice: Copyright (c) 2024-2026 Nikolay Eremeev (https://diffctx.com)\n" in text
        assert "\nLicensor Line of Business: " in text

    def test_every_package_and_doc_surface_matches_the_license(self):
        project = tomllib.loads((PROJECT_ROOT / "pyproject.toml").read_text(encoding="utf-8"))["project"]
        assert project["license"] == "LicenseRef-PolyForm-Shield-1.0.0"
        assert project["license-files"] == ["LICENSE.md"]

        ws_cargo = tomllib.loads((PROJECT_ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]
        assert "license" not in ws_cargo
        assert ws_cargo["license-file"] == "LICENSE.md"
        for crate_toml in sorted((PROJECT_ROOT / "crates").glob("*/Cargo.toml")):
            pkg = tomllib.loads(crate_toml.read_text(encoding="utf-8"))["package"]
            assert "license" not in pkg, crate_toml
            assert pkg["license-file"] == {"workspace": True}, crate_toml

        assert _load("packaging/npm/package.json")["license"] == "SEE LICENSE IN LICENSE.md"
        assert "!LICENSE.md" in (PROJECT_ROOT / ".dockerignore").read_text(encoding="utf-8").splitlines()
        assert "LICENSE.md" in (PROJECT_ROOT / ".markdownlintignore").read_text(encoding="utf-8").splitlines()
        for wf in (".github/workflows/cd.yml", ".github/workflows/publish-extras.yml"):
            wf_text = (PROJECT_ROOT / wf).read_text(encoding="utf-8")
            assert "LICENSE.md" in wf_text, wf
            assert "LICENSE " not in wf_text, wf
        assert _load("plugin/.claude-plugin/plugin.json")["license"] == "LicenseRef-PolyForm-Shield-1.0.0"
        assert _load("plugins/diffctx/plugin.json")["license"] == "LicenseRef-PolyForm-Shield-1.0.0"
        assert _load("bucket/diffctx.json")["license"] == {
            "identifier": "PolyForm-Shield-1.0.0",
            "url": "https://polyformproject.org/licenses/shield/1.0.0",
        }
        cff = yaml.safe_load((PROJECT_ROOT / "CITATION.cff").read_text(encoding="utf-8"))
        assert "license" not in cff
        assert cff["license-url"] == "https://polyformproject.org/licenses/shield/1.0.0"

        for rel in (
            "Dockerfile",
            "Dockerfile.eval",
            "README.md",
            "plugin/README.md",
            "plugins/diffctx/README.md",
            "docs/index.html",
            "docs/llms.txt",
            "scripts/render_packaging.py",
        ):
            content = (PROJECT_ROOT / rel).read_text(encoding="utf-8")
            assert "Apache" not in content, f"{rel} still names Apache"
            assert "PolyForm" in content, f"{rel} does not name PolyForm"


class TestReportingChannels:
    # gh#560: the policy files once printed the maintainer's personal mailbox.
    # Reports go through GitHub's private channel, which keeps no address public.
    POLICY_FILES = ("SECURITY.md", "CODE_OF_CONDUCT.md")
    MAILBOX = re.compile(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+")

    @pytest.mark.parametrize("name", POLICY_FILES)
    def test_policy_file_prints_no_mailbox(self, name):
        text = (PROJECT_ROOT / name).read_text(encoding="utf-8")
        assert self.MAILBOX.findall(text) == []

    @pytest.mark.parametrize("name", POLICY_FILES)
    def test_policy_file_points_at_private_reporting(self, name):
        text = (PROJECT_ROOT / name).read_text(encoding="utf-8")
        assert "/security/advisories/new" in text
