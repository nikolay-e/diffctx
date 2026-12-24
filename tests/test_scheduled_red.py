"""A scheduled workflow's red reaches the tracker (fj#526)."""

import os
import subprocess
from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).parent.parent
WORKFLOWS = ROOT / ".github" / "workflows"
FILES_ITS_OWN_ISSUE = {"Release channel parity"}

FAKE_GH = """#!/bin/sh
echo "$2" >> calls
case "$2" in
  list) [ ! -f issue ] || echo 7;;
  view) [ ! -f last ] || cat last;;
  create) touch issue;;
  comment) while [ "$1" != --body ]; do shift; done; echo "$2" > last;;
esac
"""


def _scheduled() -> set[str]:
    loaded = [yaml.safe_load(path.read_text(encoding="utf-8")) for path in WORKFLOWS.glob("*.yml")]
    # YAML reads an unquoted `on` as true.
    return {flow["name"] for flow in loaded if "schedule" in flow.get("on", flow.get(True))}


def test_every_scheduled_workflow_is_reported():
    watcher = yaml.safe_load((WORKFLOWS / "scheduled-red.yml").read_text(encoding="utf-8"))
    assert set(watcher["on"]["workflow_run"]["workflows"]) == _scheduled() - FILES_ITS_OWN_ISSUE


@pytest.mark.skipif(os.name == "nt", reason="the job runs on Linux")
def test_a_red_opens_one_issue_and_the_first_green_answers_it(tmp_path):
    gh = tmp_path / "gh"
    gh.write_text(FAKE_GH, encoding="utf-8")
    gh.chmod(0o755)

    def ended(conclusion: str) -> list[str]:
        (tmp_path / "calls").write_text("", encoding="utf-8")
        env = {
            "PATH": f"{tmp_path}:{os.environ['PATH']}",
            "REPO": "o/r",
            "WORKFLOW": "w",
            "CONCLUSION": conclusion,
            "RUN_URL": "https://example.com/1",
        }
        subprocess.run(["bash", str(ROOT / ".github/scripts/scheduled-red.sh")], cwd=tmp_path, env=env, check=True)
        return [call for call in (tmp_path / "calls").read_text(encoding="utf-8").split() if call not in ("list", "view")]

    assert ended("success") == []
    assert ended("cancelled") == ["create"]
    assert ended("failure") == ["comment"]
    assert ended("success") == ["comment"]
    assert ended("success") == []
    assert ended("failure") == ["comment"]
