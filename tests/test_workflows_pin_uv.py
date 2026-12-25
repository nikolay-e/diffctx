import re
from pathlib import Path

import yaml

WORKFLOWS = Path(__file__).parent.parent / ".github" / "workflows"


def _setup_uv_steps() -> list[tuple[str, dict]]:
    steps = []
    for path in sorted(WORKFLOWS.glob("*.yml")):
        doc = yaml.safe_load(path.read_text(encoding="utf-8"))
        for job in (doc.get("jobs") or {}).values():
            for step in job.get("steps") or []:
                if str(step.get("uses", "")).startswith("astral-sh/setup-uv@"):
                    steps.append((path.name, step))
    return steps


def test_every_setup_uv_step_pins_one_release():
    steps = _setup_uv_steps()
    assert steps
    versions = {(name, (step.get("with") or {}).get("version")) for name, step in steps}
    unpinned = sorted(name for name, version in versions if not re.fullmatch(r"\d+\.\d+\.\d+", str(version)))
    assert not unpinned, f"setup-uv without an exact version: {unpinned}"
    assert len({version for _, version in versions}) == 1, f"setup-uv pins differ: {sorted(versions)}"


def test_no_workflow_installs_an_unpinned_uv_from_pip():
    loose = [
        path.name
        for path in sorted(WORKFLOWS.glob("*.yml"))
        if re.search(r"pip install[^\n]*\buv(?![=\w-])", path.read_text(encoding="utf-8"))
    ]
    assert not loose, f"pip install uv without ==: {loose}"
