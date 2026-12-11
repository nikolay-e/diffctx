"""The pack's YAML is the same document as its JSON, whatever strings the repository holds.

YAML is emitted by hand (crates/diffctx-native/src/artifact.rs), so a path, commit message or
fragment text a YAML reader would resolve to another type, or read as a line break, comes back
changed. The oracle is the JSON of the same run, read by PyYAML.
"""

import json

import yaml

from tests.framework.pygit2_backend import Pygit2Repo

from .conftest import run_diffctx_subprocess

# Names YAML 1.1 resolves to a bool, null or date when bare, and ones that open a YAML construct.
PATHS = ["on", "yes.py", "null", "2026-10-15", "# hash.py", "- dash.py", "it's.py", "x y.py", "{brace}.py", "ünïcode.py"]

MESSAGE = (
    "fix: on\n\n  indented line\n\ttabbed\n- bullet # not a comment\n"
    "\"quoted\" and 'single' \\ backslash\nünïcode — dash\nlast line, no colon"
)

HOSTILE = "def h():\n    s = 'a\u2028b'\n    t = 'c\u0085d'\n    u = 'e\ufffef'\n    v = 'g\rh'\n    return s{extra}\n\n\n\n"
INDENTED = "def f{i}(a):\n    '''doc\n      indented  \n\n    '''\n    return a{extra}\n"


def _document(repo_path, fmt):
    result = run_diffctx_subprocess([".", "--diff", "HEAD~1..HEAD", "--budget", "20000", "-f", fmt], cwd=repo_path)
    assert result.returncode == 0, result.stderr
    return result.stdout


def test_the_yaml_pack_reads_back_as_the_json_pack_of_the_same_run(tmp_path):
    repo = Pygit2Repo(tmp_path / "repo")
    for i, name in enumerate(PATHS):
        repo.add_file(name, INDENTED.format(i=i, extra=""))
    repo.add_file("hostile.py", HOSTILE.format(extra=""))
    repo.commit("base")
    for i, name in enumerate(PATHS):
        repo.add_file(name, INDENTED.format(i=i, extra=" + 1"))
    repo.add_file("hostile.py", HOSTILE.format(extra=" + t"))
    repo.commit(MESSAGE)

    as_json = json.loads(_document(repo.path, "json"))
    as_yaml = yaml.safe_load(_document(repo.path, "yaml"))

    assert set(PATHS) <= set(as_json["inventory"]["changed"]["items"])
    assert as_json["range"]["messages"] == [MESSAGE]
    assert any("\u2028" in (f.get("content") or "") for f in as_json["fragments"])
    # What the run needs to fit is counted in the format's own tokens.
    as_json.pop("fit", None)
    as_yaml.pop("fit", None)
    assert as_yaml == as_json
