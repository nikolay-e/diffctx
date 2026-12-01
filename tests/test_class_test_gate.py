"""The class-test gate: a fix ships with a test that is red on the base and
green on the head, or says in the PR body why it needs none.

Real git repositories and the real script. Only `cargo` is replaced: building
the engine is outside this test's reach, so a stand-in answers the way cargo
would for a tree whose engine is fixed (`src/lib.rs` holds `v2`) or not
(`v1`): a case or suite that reads `needs_fix` fails on a tree that is not, and
a case that reads `awaits_engine` fails on every tree. Like the corpus harness,
it honours the tree's two lists unless DIFFCTX_YAML_IGNORE_BASELINE is set. The
identity corpus runs only with `--ignored` and fails on a `tests/cases/identity`
case that reads `needs_fix` while the tree's engine is not fixed and its
identity_without_account.txt does not list the case. A pytest witness is not
stubbed: the script runs the real pytest on a scratch tree, and the test files
read the engine source of the tree they run in.
"""

import os
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPT = Path(__file__).parent.parent / ".github" / "scripts" / "class-test.sh"
TEMPLATE = Path(__file__).parent.parent / ".github" / "PULL_REQUEST_TEMPLATE.md"
CRATE = "crates/diffctx-native"
ENGINE = f"{CRATE}/src/lib.rs"

pytestmark = pytest.mark.skipif(
    sys.platform == "win32", reason="bash on a Windows runner may resolve to WSL's; the gate runs on Linux"
)

FAKE_CARGO = """#!{python}
import os, pathlib, sys

args = sys.argv[1:]
crate = pathlib.Path.cwd()
root = crate.parent.parent
engine = (crate / "src" / "lib.rs").read_text()
MARKER = "diffctx-case: assertion failed"

if args[0] == "build":
    if "nobuild" in engine:
        sys.exit(1)
    if "nobinary" not in engine:
        binary = pathlib.Path(os.environ["CARGO_TARGET_DIR"]) / "release" / "diffctx"
        binary.parent.mkdir(parents=True, exist_ok=True)
        binary.write_text(engine)
        binary.chmod(0o755)
    sys.exit(0)
if "--no-run" in args:
    harness = (crate / "tests" / "yaml_cases.rs").read_text()
    sys.exit(1 if "yaml_cases" in args and "uses_new_api" in harness and "v2" not in engine else 0)
cases = sorted(p for p in (root / "tests" / "cases").rglob("*.yaml"))

def trial(path):
    parts = path.relative_to(root / "tests" / "cases").with_suffix("").parts
    return "/".join(parts[1:] if parts[0] == "diff" else parts)

if "--list" in args:
    for path in cases:
        print(f"[yaml] {{trial(path)}}: test")
    sys.exit(0)
if "--exact" in args:
    [path] = [p for p in cases if trial(p) == args[args.index("--exact") + 1]]
    text = path.read_text()
    # An impact or symbol case asks the binary DIFFCTX_BIN names; a selection
    # case asks the engine its own tree carries.
    engine = pathlib.Path(os.environ["DIFFCTX_BIN"]).read_text() if "DIFFCTX_BIN" in os.environ else engine
    if "crash" in engine or "setup_error" in text:
        print("thread panicked before any assertion")
        sys.exit(101)
    red = ("needs_fix" in text and "v2" not in engine) or "awaits_engine" in text
    listed = set()
    if "DIFFCTX_YAML_IGNORE_BASELINE" not in os.environ:
        for name in ("known_below_threshold.txt", "known_false_hedges.txt"):
            rows = crate / "tests" / name
            if rows.exists():
                listed |= {{line.split("#", 1)[0].strip() for line in rows.read_text().splitlines()}}
    if args[args.index("--exact") + 1] in listed:
        if red:
            sys.exit(0)
        print(MARKER)
        print("case now passes but is still listed")
        sys.exit(101)
    if red:
        print(MARKER)
        sys.exit(101)
    sys.exit(0)
suite = args[args.index("--test") + 1]
text = (crate / "tests" / f"{{suite}}.rs").read_text()
if suite == "identity_corpus":
    if "--ignored" not in args:
        sys.exit(0)
    rows = crate / "tests" / "identity_without_account.txt"
    listed = {{line.split("#", 1)[0].strip() for line in rows.read_text().splitlines()}} if rows.exists() else set()
    for path in sorted((root / "tests" / "cases" / "identity").glob("*.yaml")):
        if "needs_fix" in path.read_text() and "v2" not in engine and f"identity/{{path.stem}}" not in listed:
            print("test result: FAILED. 0 passed; 1 failed")
            sys.exit(101)
    sys.exit(0)
if "crash" in text:
    print("process aborted")
    sys.exit(134)
if "needs_fix" in text and "v2" not in engine:
    print("test result: FAILED. 0 passed; 1 failed")
    sys.exit(101)
sys.exit(0)
"""


def _env(tmp_path: Path) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_NOSYSTEM="1",
        GIT_AUTHOR_NAME="t",
        GIT_AUTHOR_EMAIL="t@example.com",
        GIT_COMMITTER_NAME="t",
        GIT_COMMITTER_EMAIL="t@example.com",
    )
    return env


def _git(repo: Path, env: dict[str, str], *args: str) -> str:
    return subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True, text=True, env=env).stdout.strip()


def _commit(repo: Path, env: dict[str, str], subject: str, files: dict[str, str | None]) -> str:
    for name, content in files.items():
        path = repo / name
        if content is None:
            path.unlink()
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
    _git(repo, env, "add", "-A")
    _git(repo, env, "commit", "-q", "-m", subject)
    return _git(repo, env, "rev-parse", "HEAD")


def _run_gate(
    tmp_path: Path,
    commits: list[tuple[str, dict[str, str | None]]],
    body: str = "",
    base_engine: str = "v1\n",
    base_files: dict[str, str] | None = None,
    extension: bool = True,
) -> subprocess.CompletedProcess:
    env = _env(tmp_path)
    repo = tmp_path / "repo"
    repo.mkdir()
    _git(repo, env, "init", "-q", "-b", "main")
    base = _commit(
        repo,
        env,
        "chore: base",
        {
            ENGINE: base_engine,
            f"{CRATE}/tests/yaml_cases.rs": "harness\n",
            f"{CRATE}/tests/metamorphic.rs": "// no property yet\n",
            "tests/cases/impact/python/existing.yaml": "always_green\n",
            "tests/cases/diff/algorithm/legacy.yaml": "always_green\n",
            "docs/notes.md": "notes\n",
            f"{CRATE}/tests/identity_corpus.rs": "// the identity corpus\n",
            "src/diffctx/__init__.py": "",
            **(base_files or {}),
        },
    )
    _git(repo, env, "checkout", "-q", "-b", "pr")
    head = base
    for subject, files in commits:
        head = _commit(repo, env, subject, files)
    if extension:
        (repo / "src" / "diffctx" / "_diffctx.abi3.so").write_bytes(b"")
    stub = tmp_path / "bin"
    stub.mkdir()
    cargo = stub / "cargo"
    cargo.write_text(FAKE_CARGO.format(python=sys.executable), encoding="utf-8")
    cargo.chmod(0o755)
    env.update(
        PATH=f"{stub}{os.pathsep}{os.environ['PATH']}",
        BASE_SHA=base,
        HEAD_SHA=head,
        PR_BODY=body,
        CLASS_TEST_WORK=str(tmp_path / "work"),
        CLASS_TEST_PYTHON=sys.executable,
    )
    return subprocess.run(["bash", str(SCRIPT)], cwd=repo, capture_output=True, text=True, env=env, check=False)


FIX = ("fix: stop the false clean", {ENGINE: "v2\n"})
RED_CASE = {"tests/cases/impact/python/body_only.yaml": "needs_fix\n"}
GREEN_CASE = {"tests/cases/impact/python/unrelated.yaml": "always_green\n"}


class TestAFixNeedsItsClassTest:
    def test_a_case_red_on_the_base_and_green_on_the_head_passes(self, tmp_path):
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **RED_CASE})])
        assert result.returncode == 0, result.stdout + result.stderr
        assert "case impact/python/body_only is red on the base" in result.stdout
        assert "case impact/python/body_only is green on the head" in result.stdout

    def test_a_legacy_diff_case_is_found_by_its_name_inside_the_diff_directory(self, tmp_path):
        case = {"tests/cases/diff/algorithm/shape.yaml": "needs_fix\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **case})])
        assert result.returncode == 0, result.stdout + result.stderr
        assert "case algorithm/shape is red on the base" in result.stdout

    def test_a_suite_red_on_the_base_and_green_on_the_head_passes(self, tmp_path):
        suite = {f"{CRATE}/tests/metamorphic.rs": "needs_fix\n"}
        result = _run_gate(tmp_path, [("fix(impact): the property", {ENGINE: "v2\n", **suite})])
        assert result.returncode == 0, result.stdout + result.stderr
        assert "suite metamorphic is red on the base" in result.stdout

    def test_a_fix_with_no_test_at_all_is_refused(self, tmp_path):
        result = _run_gate(tmp_path, [FIX])
        assert result.returncode == 1
        assert "no class test was added or changed" in result.stdout + result.stderr

    def test_an_unrelated_test_change_does_not_satisfy_it(self, tmp_path):
        """The case is green on the base: it would have passed without the fix."""
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **GREEN_CASE})])
        assert result.returncode == 1
        assert "no class test is red on the base" in result.stdout + result.stderr

    def test_a_guard_case_beside_a_red_one_passes(self, tmp_path):
        """A guard keeps a right answer: green on the base by design."""
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **RED_CASE, **GREEN_CASE})])
        assert result.returncode == 0, result.stdout + result.stderr
        assert "case impact/python/unrelated is green on the base" in result.stdout
        assert "case impact/python/body_only is red on the base" in result.stdout

    def test_a_case_the_fix_does_not_turn_green_is_refused(self, tmp_path):
        result = _run_gate(tmp_path, [("fix: a fix that fixes nothing", {ENGINE: "v1 again\n", **RED_CASE})])
        assert result.returncode == 1
        assert "expected green on the head" in result.stdout + result.stderr

    def test_a_deleted_case_is_no_class_test(self, tmp_path):
        result = _run_gate(
            tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", "tests/cases/impact/python/existing.yaml": None})]
        )
        assert result.returncode == 1


MOVED_CASE = {"tests/cases/impact/python/moved.yaml": "awaits_engine\n"}
FALSE_HEDGES = f"{CRATE}/tests/known_false_hedges.txt"
BASELINE = f"{CRATE}/tests/known_below_threshold.txt"


class TestACaseTheHeadLists:
    """An expectation lands before the engine change that meets it, listed until then (D2)."""

    def test_it_is_judged_with_the_lists_and_another_case_is_the_witness(self, tmp_path):
        lists = {FALSE_HEDGES: "impact/python/moved  # the engine fix lands later\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **RED_CASE, **MOVED_CASE, **lists})])
        assert result.returncode == 0, result.stdout + result.stderr
        assert "case impact/python/moved (listed on the head) is green on the head" in result.stdout
        assert "case impact/python/body_only is red on the base" in result.stdout

    def test_it_is_never_the_witness_red_on_the_base(self, tmp_path):
        lists = {BASELINE: "  impact/python/moved#fj#1\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **MOVED_CASE, **lists})])
        assert result.returncode == 1
        assert "case impact/python/moved (listed on the head) is red on the base" in result.stdout
        assert "no class test is red on the base" in result.stdout + result.stderr

    def test_it_excuses_no_unlisted_case_red_on_the_head(self, tmp_path):
        unlisted = {"tests/cases/impact/python/unlisted.yaml": "awaits_engine\n"}
        lists = {FALSE_HEDGES: "impact/python/moved\n# impact/python/unlisted\nimpact/python/unlisted_too\n"}
        result = _run_gate(
            tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **RED_CASE, **MOVED_CASE, **unlisted, **lists})]
        )
        assert result.returncode == 1
        assert "case impact/python/moved (listed on the head) is green on the head" in result.stdout
        assert "case impact/python/unlisted: expected green on the head" in result.stdout + result.stderr

    def test_a_stale_entry_is_red_on_the_head_not_a_gate_error(self, tmp_path):
        fixed = {"tests/cases/impact/python/fixed.yaml": "needs_fix\n"}
        lists = {FALSE_HEDGES: "impact/python/fixed\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **RED_CASE, **fixed, **lists})])
        assert result.returncode == 1, result.stdout + result.stderr
        assert "case impact/python/fixed (listed on the head): expected green on the head" in result.stdout + result.stderr
        assert "without a failed assertion" not in result.stdout + result.stderr


LISTED_CASE = {"tests/cases/impact/python/listed.yaml": "needs_fix\n"}


class TestARowTheRangeTakesOff:
    """A case the base lists and the head no longer does is the fix's witness, though its file is unchanged."""

    def test_it_is_red_on_the_base_and_green_on_the_head(self, tmp_path):
        base = {**LISTED_CASE, BASELINE: "impact/python/listed  # wrong until the fix\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", BASELINE: ""})], base_files=base)
        assert result.returncode == 0, result.stdout + result.stderr
        assert "case impact/python/listed is red on the base" in result.stdout
        assert "case impact/python/listed is green on the head" in result.stdout

    def test_a_false_hedge_row_counts_as_well(self, tmp_path):
        base = {**LISTED_CASE, FALSE_HEDGES: "impact/python/listed\n"}
        result = _run_gate(tmp_path, [("fix: stop the false hedge", {ENGINE: "v2\n", FALSE_HEDGES: ""})], base_files=base)
        assert result.returncode == 0, result.stdout + result.stderr
        assert "case impact/python/listed is red on the base" in result.stdout

    def test_a_row_taken_off_without_the_fix_is_refused(self, tmp_path):
        base = {**LISTED_CASE, BASELINE: "impact/python/listed\n"}
        result = _run_gate(tmp_path, [("fix: a fix that fixes nothing", {ENGINE: "v1 again\n", BASELINE: ""})], base_files=base)
        assert result.returncode == 1
        assert "case impact/python/listed: expected green on the head" in result.stdout + result.stderr

    def test_a_row_whose_case_the_range_deletes_is_no_witness(self, tmp_path):
        base = {**LISTED_CASE, BASELINE: "impact/python/listed\n"}
        commit = {ENGINE: "v2\n", BASELINE: "", "tests/cases/impact/python/listed.yaml": None}
        result = _run_gate(tmp_path, [("fix: stop the false clean", commit)], base_files=base)
        assert result.returncode == 1
        assert "no class test was added or changed" in result.stdout + result.stderr

    def test_a_row_of_a_case_green_on_the_base_is_no_witness(self, tmp_path):
        base = {BASELINE: "impact/python/existing\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", BASELINE: ""})], base_files=base)
        assert result.returncode == 1
        assert "no class test is red on the base" in result.stdout + result.stderr


IDENTITY_LIST = f"{CRATE}/tests/identity_without_account.txt"
IDENTITY_CASE = {"tests/cases/identity/accountless.yaml": "needs_fix\n"}
IDENTITY_ROW = {**IDENTITY_CASE, IDENTITY_LIST: "identity/accountless  # no account yet\nidentity/other\n"}


class TestAnIdentityRowTheRangeTakesOff:
    """The case gained an account: the identity corpus is red on the base without the row, green on the head."""

    def test_it_is_red_on_the_base_and_green_on_the_head(self, tmp_path):
        commit = {ENGINE: "v2\n", IDENTITY_LIST: "identity/other\n"}
        result = _run_gate(tmp_path, [("fix: give the case an account", commit)], base_files=IDENTITY_ROW)
        assert result.returncode == 0, result.stdout + result.stderr
        assert "suite identity_corpus is red on the base" in result.stdout
        assert "suite identity_corpus is green on the head" in result.stdout

    def test_a_row_taken_off_while_the_head_is_still_red_is_refused(self, tmp_path):
        commit = {ENGINE: "v1 again\n", IDENTITY_LIST: "identity/other\n"}
        result = _run_gate(tmp_path, [("fix: a fix that fixes nothing", commit)], base_files=IDENTITY_ROW)
        assert result.returncode == 1
        assert "suite identity_corpus is red on the base" in result.stdout
        assert "suite identity_corpus: expected green on the head" in result.stdout + result.stderr

    def test_a_row_whose_case_the_head_does_not_have_is_no_witness(self, tmp_path):
        commit = {ENGINE: "v2\n", IDENTITY_LIST: "identity/other\n", "tests/cases/identity/accountless.yaml": None}
        result = _run_gate(tmp_path, [("fix: give the case an account", commit)], base_files=IDENTITY_ROW)
        assert result.returncode == 1
        assert "no class test was added or changed" in result.stdout + result.stderr

    def test_a_row_the_head_keeps_is_no_witness(self, tmp_path):
        result = _run_gate(tmp_path, [FIX], base_files=IDENTITY_ROW)
        assert result.returncode == 1
        assert "no class test was added or changed" in result.stdout + result.stderr


PYTEST_NODE = "tests/test_witness.py::test_the_engine_is_fixed"
PYTEST_RED_ON_BASE = {
    "tests/test_witness.py": (
        "from pathlib import Path\n\n\n"
        "def test_the_engine_is_fixed():\n"
        f"    assert 'v2' in (Path(__file__).parent.parent / '{ENGINE}').read_text()\n"
    )
}
PYTEST_GREEN_ON_BASE = {"tests/test_witness.py": "def test_the_engine_is_fixed():\n    assert True\n"}


class TestAPytestNodeTheBodyNames:
    def test_a_node_red_on_the_base_and_green_on_the_head_passes(self, tmp_path):
        result = _run_gate(
            tmp_path,
            [("fix: stop the false clean", {ENGINE: "v2\n", **PYTEST_RED_ON_BASE})],
            body=f"Summary\n\nClass test: {PYTEST_NODE}\n",
        )
        assert result.returncode == 0, result.stdout + result.stderr
        assert f"pytest {PYTEST_NODE} is red on the base" in result.stdout
        assert f"pytest {PYTEST_NODE} is green on the head" in result.stdout

    def test_a_node_green_on_the_base_is_no_class_test(self, tmp_path):
        result = _run_gate(
            tmp_path,
            [("fix: stop the false clean", {ENGINE: "v2\n", **PYTEST_GREEN_ON_BASE})],
            body=f"Class test: {PYTEST_NODE}\n",
        )
        assert result.returncode == 1
        assert f"pytest {PYTEST_NODE} is green on the base" in result.stdout
        assert "no class test is red on the base" in result.stdout + result.stderr

    def test_a_node_the_fix_does_not_turn_green_is_refused(self, tmp_path):
        result = _run_gate(
            tmp_path,
            [("fix: a fix that fixes nothing", {ENGINE: "v1 again\n", **PYTEST_RED_ON_BASE})],
            body=f"Class test: {PYTEST_NODE}\n",
        )
        assert result.returncode == 1
        assert f"pytest {PYTEST_NODE}: expected green on the head" in result.stdout + result.stderr

    def test_a_node_beside_a_case_red_on_the_base_may_be_a_guard(self, tmp_path):
        files = {ENGINE: "v2\n", **RED_CASE, **PYTEST_GREEN_ON_BASE}
        result = _run_gate(tmp_path, [("fix: stop the false clean", files)], body=f"Class test: {PYTEST_NODE}\n")
        assert result.returncode == 0, result.stdout + result.stderr
        assert f"pytest {PYTEST_NODE} is green on the base" in result.stdout

    def test_a_node_named_outside_the_class_test_field_is_not_a_witness(self, tmp_path):
        result = _run_gate(
            tmp_path,
            [("fix: stop the false clean", {ENGINE: "v2\n", **PYTEST_RED_ON_BASE})],
            body=f"See {PYTEST_NODE} for the regression.\n",
        )
        assert result.returncode == 1
        assert "no class test was added or changed" in result.stdout + result.stderr

    def test_a_node_of_a_file_the_head_does_not_have_is_refused(self, tmp_path):
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n"})], body=f"Class test: {PYTEST_NODE}\n")
        assert result.returncode == 1
        assert "names a test file the head does not have" in result.stdout + result.stderr

    def test_a_node_that_does_not_exist_is_a_gate_error_not_a_red_test(self, tmp_path):
        result = _run_gate(
            tmp_path,
            [("fix: stop the false clean", {ENGINE: "v2\n", **PYTEST_GREEN_ON_BASE})],
            body="Class test: tests/test_witness.py::test_no_such_node\n",
        )
        assert result.returncode == 2, result.stdout + result.stderr
        assert "without a failed assertion" in result.stdout + result.stderr
        assert "is red on the base" not in result.stdout

    def test_a_file_that_does_not_collect_is_a_gate_error_not_a_red_test(self, tmp_path):
        broken = {"tests/test_witness.py": "import no_such_module_anywhere\n\n\ndef test_the_engine_is_fixed():\n    pass\n"}
        result = _run_gate(
            tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **broken})], body=f"Class test: {PYTEST_NODE}\n"
        )
        assert result.returncode == 2, result.stdout + result.stderr
        assert "without a failed assertion" in result.stdout + result.stderr
        assert "is red on the base" not in result.stdout

    def test_a_head_without_the_built_extension_is_a_gate_error(self, tmp_path):
        result = _run_gate(
            tmp_path,
            [("fix: stop the false clean", {ENGINE: "v2\n", **PYTEST_RED_ON_BASE})],
            body=f"Class test: {PYTEST_NODE}\n",
            extension=False,
        )
        assert result.returncode == 2, result.stdout + result.stderr
        assert "no built extension" in result.stdout + result.stderr


class TestTheDeliveryException:
    def test_it_passes_though_the_identity_row_it_took_off_is_still_red(self, tmp_path):
        commit = {ENGINE: "v1 again\n", IDENTITY_LIST: "identity/other\n"}
        result = _run_gate(
            tmp_path,
            [("fix: a delivery fix", commit)],
            body="Class test: none — delivery gh#1053\n",
            base_files=IDENTITY_ROW,
        )
        assert result.returncode == 0, result.stdout + result.stderr
        assert "reviewed" in result.stdout
        assert "suite identity_corpus" not in result.stdout

    def test_it_passes_though_the_node_the_body_also_names_is_green_on_the_base(self, tmp_path):
        result = _run_gate(
            tmp_path,
            [("fix: a delivery fix", {ENGINE: "v2\n", **PYTEST_GREEN_ON_BASE})],
            body=f"Class test: {PYTEST_NODE}\nClass test: none — delivery gh#1053\n",
        )
        assert result.returncode == 0, result.stdout + result.stderr
        assert "reviewed" in result.stdout


class TestWhereEachKindOfTestRuns:
    def test_an_impact_case_runs_the_heads_harness_against_a_binary_built_from_the_base(self, tmp_path):
        """A harness that needs what only the head has still reads the case: the base is a process."""
        harness = {f"{CRATE}/tests/yaml_cases.rs": "uses_new_api\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **harness, **RED_CASE})])
        assert result.returncode == 0, result.stdout + result.stderr
        assert "case impact/python/body_only is red on the base" in result.stdout

    def test_a_selection_case_runs_on_the_bases_own_harness(self, tmp_path):
        """The case file is the pull request's; a harness change of its own never reaches the base."""
        harness = {f"{CRATE}/tests/yaml_cases.rs": "uses_new_api\n"}
        case = {"tests/cases/diff/algorithm/shape.yaml": "needs_fix\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **harness, **case})])
        assert result.returncode == 0, result.stdout + result.stderr
        assert "case algorithm/shape is red on the base" in result.stdout


class TestRedMeansAFailedAssertion:
    """Anything else that stops a test on the base is an error of the gate (exit 2): it proves nothing."""

    def _gate_error(self, result):
        assert result.returncode == 2, result.stdout + result.stderr
        assert "without a failed assertion" in result.stdout + result.stderr
        assert "is red on the base" not in result.stdout

    def test_a_base_binary_that_crashes_is_no_red_case(self, tmp_path):
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **RED_CASE})], base_engine="v1 crash\n")
        self._gate_error(result)

    def test_a_case_whose_setup_fails_is_no_red_case(self, tmp_path):
        case = {"tests/cases/impact/python/body_only.yaml": "needs_fix setup_error\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **case})])
        self._gate_error(result)

    def test_a_selection_case_that_dies_on_the_base_is_no_red_case(self, tmp_path):
        case = {"tests/cases/diff/algorithm/shape.yaml": "needs_fix setup_error\n"}
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **case})])
        self._gate_error(result)

    def test_a_suite_that_aborts_on_the_base_is_no_red_suite(self, tmp_path):
        suite = {f"{CRATE}/tests/metamorphic.rs": "needs_fix crash\n"}
        result = _run_gate(tmp_path, [("fix: the property", {ENGINE: "v2\n", **suite})])
        self._gate_error(result)

    def test_a_base_that_leaves_no_binary_is_a_gate_error(self, tmp_path):
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **RED_CASE})], base_engine="v1 nobinary\n")
        assert result.returncode == 2, result.stdout + result.stderr
        assert "left no binary" in result.stdout + result.stderr

    def test_a_base_that_does_not_build_is_a_gate_error(self, tmp_path):
        result = _run_gate(tmp_path, [("fix: stop the false clean", {ENGINE: "v2\n", **RED_CASE})], base_engine="v1 nobuild\n")
        assert result.returncode == 2, result.stdout + result.stderr
        assert "does not build its binary" in result.stdout + result.stderr


class TestWhereTheGateDoesNotApply:
    def test_a_fix_that_touches_no_engine_source_is_not_gated(self, tmp_path):
        result = _run_gate(tmp_path, [("fix: a typo in the notes", {"docs/notes.md": "better notes\n"})])
        assert result.returncode == 0, result.stdout + result.stderr
        assert "nothing to gate" in result.stdout

    def test_a_commit_that_is_not_a_fix_is_not_gated(self, tmp_path):
        result = _run_gate(tmp_path, [("feat: a new flag", {ENGINE: "v2\n"})])
        assert result.returncode == 0, result.stdout + result.stderr

    def test_a_fix_among_commits_gates_the_whole_pull_request(self, tmp_path):
        result = _run_gate(tmp_path, [FIX, ("test: tidy", GREEN_CASE)])
        assert result.returncode == 1


class TestTheReviewedException:
    @pytest.mark.parametrize(
        "line",
        [
            "Class test: none — truth gh#12",
            "Class test: none - leak fj#7",
            "Class test: none -- delivery gh#340",
            "  Class test: none — truth gh#12  ",
        ],
    )
    def test_a_stated_reason_and_issue_pass_the_gate_for_the_orchestrator_to_read(self, tmp_path, line):
        result = _run_gate(tmp_path, [FIX], body=f"## Summary\n\nfixes it\n\n{line}\n\n## Testing\n")
        assert result.returncode == 0, result.stdout + result.stderr
        assert "reviewed" in result.stdout

    @pytest.mark.parametrize(
        "line",
        [
            "Class test: none",
            "Class test: none — style gh#12",
            "Class test: none — truth",
            "Class test: none — truth #12",
            "Class test:",
            "I wrote a Class test: none — truth gh#12 somewhere",
        ],
    )
    def test_anything_less_does_not(self, tmp_path, line):
        result = _run_gate(tmp_path, [FIX], body=line)
        assert result.returncode == 1

    def test_the_template_left_as_it_is_exempts_nothing(self, tmp_path):
        result = _run_gate(tmp_path, [FIX], body=TEMPLATE.read_text(encoding="utf-8"))
        assert result.returncode == 1
