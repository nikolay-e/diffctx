"""The oracle's silent-loss candidates, read against real code in a real git range: a definition the answer names at another
grain than the oracle's is not lost, and one it never mentions still is."""

import subprocess
from pathlib import Path

import gitrepo
from changed import changed_definitions
from compare import make_resolver, missing_definition, moved_payments, parse_answer, unlisted_named
from enclosure import uncovered
from measure import Prepared, only_the_range_reads
from model import Relation
from scipindex import Index
from truth import Snapshot

SCHEMA = "diffctx.impact.v2"
ENV = {**gitrepo.git_env(), "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z", "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z"}
IDENTITY = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"]


def commit(repo: Path, files: dict[str, str | None]) -> str:
    for name, text in files.items():
        if text is None:
            (repo / name).unlink()
        else:
            (repo / name).parent.mkdir(parents=True, exist_ok=True)
            (repo / name).write_text(text)
    subprocess.run(["git", "add", "-A"], cwd=repo, env=ENV, check=True)
    subprocess.run(["git", *IDENTITY, "commit", "-q", "-m", "m"], cwd=repo, env=ENV, check=True)
    return subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=repo, env=ENV, check=True, capture_output=True, text=True
    ).stdout.strip()


def a_range(tmp_path: Path, base: dict, head: dict, language: str) -> Prepared:
    repo = tmp_path / "repo"
    repo.mkdir(parents=True)
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=repo, env=ENV, check=True)
    before, after = commit(repo, base), commit(repo, head)
    git_dir = repo / ".git"
    snapshots = [
        Snapshot(gitrepo.export_tree(git_dir, sha, tmp_path / "trees" / sha), Index(), language) for sha in (before, after)
    ]
    changes = gitrepo.diff_changes(git_dir, before, after)
    changed = changed_definitions(
        changes, snapshots[0].definitions, snapshots[1].definitions, snapshots[0].inert_lines, snapshots[1].inert_lines
    )
    return Prepared(snapshots[0], snapshots[1], changes, changed)


def silent_candidates(prepared: Prepared, definitions: list[dict], **extra) -> tuple[list[str], list[str]]:
    """The targets lost before and after the grains are reconciled, for an answer naming `definitions`."""
    data = {"schema": SCHEMA, "definitions": definitions, **extra}
    resolve = make_resolver(prepared.head.definitions, prepared.base.definitions)
    answer, filed = parse_answer(data, resolve), unlisted_named(data, resolve)
    paid = moved_payments(prepared.changed, answer)
    scored = [
        (item, missing_definition(item.target, answer, filed, paid)) for item in prepared.changed if item.status != "layout"
    ]
    return [r["target"] for _, r in scored if r], [r["target"] for r in uncovered(scored, answer, filed, prepared)]


def entry(path: str, symbol: str, lines: str, **change) -> dict:
    return {"path": path, "symbol": symbol, "lines": lines, "kind": "function", "change": {"kind": "edited", **change}}


def test_a_local_of_a_function_the_answer_names_is_the_functions_change_and_one_of_an_unnamed_function_is_lost(tmp_path: Path):
    """click 0b7a9acc63, got 1e157c43c4: the product holds no definition of its own for a local."""
    base = "def make():\n    def show():\n        return 1\n\n    return show\n"
    head = base.replace("return 1", "return 2")
    prepared = a_range(tmp_path, {"m.py": base}, {"m.py": head}, "python")

    assert silent_candidates(prepared, [entry("m.py", "make", "1-5")]) == (["m.py::make.show"], [])
    assert silent_candidates(prepared, []) == (["m.py::make.show"], ["m.py::make.show"])


def test_a_container_added_whole_is_named_by_naming_it_or_by_naming_every_member(tmp_path: Path):
    """click 948d7a707a: a TypedDict is added and the answer names it, not its fields; hyperfine c72a4c764a: the reverse."""
    head = "class Colour:\n    RED = 1\n    GREEN = 2\n"
    prepared = a_range(tmp_path, {"m.py": "X = 1\n"}, {"m.py": "X = 1\n" + head}, "python")
    members = ["m.py::Colour.GREEN", "m.py::Colour.RED"]

    assert silent_candidates(prepared, [entry("m.py", "Colour", "2-4")])[1] == []
    both = [entry("m.py", "Colour.RED", "3-3"), entry("m.py", "Colour.GREEN", "4-4")]
    assert silent_candidates(prepared, both)[1] == []
    one = silent_candidates(prepared, [entry("m.py", "Colour.RED", "3-3")])
    assert sorted(one[1]) == sorted(["m.py::Colour", "m.py::Colour.GREEN"])  # a member and the container it leaves out are lost
    assert sorted(silent_candidates(prepared, [])[1]) == sorted(["m.py::Colour", *members])


def test_a_member_of_a_container_that_is_not_added_whole_is_never_covered_by_naming_the_container(tmp_path: Path):
    base = "class Shop:\n    def total(self):\n        return 1\n\n    def tax(self):\n        return 2\n"
    head = base.replace("return 2", "return 3")
    prepared = a_range(tmp_path, {"m.py": base}, {"m.py": head}, "python")

    assert silent_candidates(prepared, [entry("m.py", "Shop", "1-6")]) == (["m.py::Shop.tax"], ["m.py::Shop.tax"])


def test_a_container_whose_changed_lines_all_lie_in_members_the_answer_names_changed_nothing_itself(tmp_path: Path):
    """express 323a38965a, jsoup f062a8abb0: the object or enum constant holds the changed method; the answer names it."""
    base = "var users = {\n  get: function(req, res){\n    res.send(req.uid);\n  },\n  list: 1\n};\n"
    head = base.replace("res.send(req.uid)", "res.send(escape(req.uid))")
    prepared = a_range(tmp_path, {"m.js": base}, {"m.js": head}, "javascript")

    assert silent_candidates(prepared, [entry("m.js", "get", "2-4")]) == (["m.js::users"], [])
    elsewhere = base.replace("list: 1", "list: 2")
    moved = a_range(tmp_path / "other", {"m.js": base}, {"m.js": elsewhere}, "javascript")
    assert silent_candidates(moved, [entry("m.js", "get", "2-4")]) == (["m.js::users"], ["m.js::users"])  # its own line moved


def test_a_container_whose_own_tokens_are_the_same_on_both_sides_changed_nothing_beyond_its_members(tmp_path: Path):
    """jsoup 91b5a56c63: a test is added and the file's last line gains its newline; the class itself is the same."""
    base = "class A {\n  void f() {}\n}"
    head = "class A {\n  void f() {}\n  void g() {}\n}\n"
    prepared = a_range(tmp_path / "same", {"A.java": base}, {"A.java": head}, "java")

    assert silent_candidates(prepared, [entry("A.java", "g", "3-3")]) == (["A.java::A"], [])
    renamed = head.replace("class A {", "class A extends B {")
    changed = a_range(tmp_path / "extends", {"A.java": base}, {"A.java": renamed}, "java")
    assert silent_candidates(changed, [entry("A.java", "g", "3-3")]) == (["A.java::A"], ["A.java::A"])


def test_a_renamed_entry_accounts_for_one_removed_definition_of_its_file_and_no_more(tmp_path: Path):
    """cli 596e7c5a1a: the answer states `origin: renamed` and never the old name."""
    base = "def old_name():\n    return 1\n\n\ndef gone():\n    return 9\n"
    head = "def new_name():\n    return 2\n"
    prepared = a_range(tmp_path, {"m.py": base}, {"m.py": head}, "python")

    before, after = silent_candidates(prepared, [entry("m.py", "new_name", "1-2", origin="renamed")])

    assert sorted(before) == ["m.py::gone", "m.py::old_name"]
    assert after == ["m.py::gone"]  # the nearest name is the rename; the other removal is lost


def test_a_renamed_entry_pays_the_removal_of_its_own_kind_and_shape_before_the_nearest_name(tmp_path: Path):
    base = "def read_item(x):\n    return x + 1\n\n\ndef write_item(x):\n    return x * 2\n"
    head = "def read_items(x):\n    return x * 2\n\n\ndef other(x):\n    return x * 2\n"  # two heads of write_item's shape
    prepared = a_range(tmp_path, {"m.py": base}, {"m.py": head}, "python")

    before, after = silent_candidates(prepared, [entry("m.py", "read_items", "1-2", origin="renamed")])

    assert sorted(before) == ["m.py::other", "m.py::read_item", "m.py::write_item"]
    assert sorted(after) == [
        "m.py::other",
        "m.py::read_item",
    ]  # write_item has the entry's shape and pays, not the nearer read_item


def test_each_renamed_entry_pays_one_removal_and_a_tie_goes_to_the_first_key(tmp_path: Path):
    base = "def old_a():\n    return 1\n\n\ndef old_b():\n    return 2\n\n\ndef old_c():\n    return 3\n"
    head = "def new():\n    return 4\n\n\ndef also():\n    return 5\n"
    prepared = a_range(tmp_path, {"m.py": base}, {"m.py": head}, "python")
    one = [entry("m.py", "new", "1-2", origin="renamed")]
    two = [*one, entry("m.py", "also", "5-6", origin="renamed")]

    assert sorted(silent_candidates(prepared, one)[1]) == ["m.py::also", "m.py::old_b", "m.py::old_c"]  # no name is near: old_a
    assert silent_candidates(prepared, list(reversed(two)))[1] == ["m.py::old_c"]
    assert silent_candidates(prepared, two) == silent_candidates(prepared, list(reversed(two)))


def test_a_renamed_entry_of_another_file_pays_no_removal_of_this_one(tmp_path: Path):
    base = {"m.py": "def old_name():\n    return 1\n"}
    head = {"m.py": "def other():\n    return 2\n"}
    prepared = a_range(tmp_path, base, head, "python")

    before, after = silent_candidates(prepared, [entry("n.py", "new_name", "1-2", origin="renamed")])

    assert after == before == ["m.py::old_name", "m.py::other"]  # nothing is paid, the added `other` is unnamed too


def three_classes_with_help(*, argument_keeps_it: bool) -> dict[str, str]:
    def klass(name: str, member: str) -> str:
        return f"class {name}:\n{member}"

    help_of = lambda text: f"    def help(self):\n        return {text!r}\n"  # noqa: E731
    argument = klass("Argument", help_of("a") if argument_keeps_it else "    pass\n")
    return {"m.py": "\n\n".join([argument, klass("Command", help_of("c")), klass("Parameter", help_of("p"))])}


def test_a_removed_member_is_never_paid_for_by_a_same_named_member_of_another_class(tmp_path: Path):
    """click: `Argument.help` removed while `Command.help` and `Parameter.help` changed; no entry of theirs speaks for it."""
    prepared = a_range(
        tmp_path,
        three_classes_with_help(argument_keeps_it=True),
        {"m.py": three_classes_with_help(argument_keeps_it=False)["m.py"].replace("'c'", "'cc'").replace("'p'", "'pp'")},
        "python",
    )
    siblings = [entry("m.py", "Command.help", "6-7"), entry("m.py", "Parameter.help", "10-11")]
    moved = [{**e, "change": {"kind": "edited", "origin": "moved"}} for e in siblings]

    lost = ["m.py::Argument", "m.py::Argument.help"]  # the shell that lost its member is unnamed too

    assert [sorted(side) for side in silent_candidates(prepared, siblings)] == [lost, lost]
    assert [sorted(side) for side in silent_candidates(prepared, moved)] == [lost, lost]
    assert silent_candidates(prepared, list(reversed(siblings))) == silent_candidates(prepared, siblings)


def test_a_loss_no_grain_explains_stays_silent(tmp_path: Path):
    """click 77bd81f3f0: assignments added beside a removal, named nowhere, are the engine's loss."""
    base = "Old = 1\n\n\ndef f():\n    return 1\n"
    head = "A = 3\nB = 2\n\n\ndef f():\n    return 2\n"
    prepared = a_range(tmp_path, {"m.py": base}, {"m.py": head}, "python")

    before, after = silent_candidates(prepared, [entry("m.py", "f", "5-6")])

    assert sorted(after) == sorted(before) == ["m.py::A", "m.py::B", "m.py::Old"]


def test_a_field_of_an_enum_variant_is_the_change_of_the_variant_the_answer_names(tmp_path: Path):
    base = "enum Command {\n    Mcp {\n        port: u16,\n    },\n    Serve {\n        port: u16,\n    },\n}\n"
    head = base.replace("port: u16,", "port: u16,\n        fonts: u8,")
    prepared = a_range(tmp_path, {"m.rs": base}, {"m.rs": head}, "rust")

    before, after = silent_candidates(prepared, [entry("m.rs", "Command.Mcp", "2-5")])

    assert {"m.rs::Command.Mcp.fonts", "m.rs::Command.Serve.fonts"} <= set(before)
    assert "m.rs::Command.Mcp.fonts" not in after
    assert "m.rs::Command.Serve.fonts" in after  # its variant is named nowhere


def test_a_container_that_only_lost_members_the_answer_names_as_removed_changed_nothing_itself(tmp_path: Path):
    """qmd c85889df12: `createStore` returns an object three methods of which went; the answer names each of the three."""
    base = (
        "function make() {\n  return {\n    keep: () => 1,\n    find: (x) => {\n      return x;\n    },\n    limit: 5,\n  };\n}\n"
    )
    without_find = base.replace("    find: (x) => {\n      return x;\n    },\n", "")
    gone = [{**entry("m.js", "find", "4-6"), "change": {"kind": "removed"}}]
    lost = a_range(tmp_path / "member", {"m.js": base}, {"m.js": without_find}, "javascript")
    more = a_range(tmp_path / "more", {"m.js": base}, {"m.js": without_find.replace("    limit: 5,\n", "")}, "javascript")

    assert "m.js::make" in silent_candidates(lost, gone)[0]
    assert "m.js::make" not in silent_candidates(lost, gone)[1]
    assert "m.js::make" in silent_candidates(lost, [])[1]
    assert "m.js::make" in silent_candidates(more, gone)[1]  # a line of its own went too


def test_python_data_the_range_adds_is_lost_only_when_something_outside_the_range_reads_it(tmp_path: Path):
    """strix 23f1d76d, `SECRET_FILE_MODE`: the answer says nothing of a constant a new file adds for itself (gh#647)."""
    lib = "LIMIT = 5\n\n\ndef top():\n    return LIMIT\n"
    prepared = a_range(tmp_path / "py", {"app.py": "import lib\n"}, {"lib.py": lib}, "python")
    items = {item.target.key: item for item in prepared.changed}
    constant, function = items["lib.py::LIMIT"], items["lib.py::top"]
    inside = Relation("lib.py::top", "lib.py::LIMIT", "reads", 5, in_diff=True)
    outside = Relation("app.py::<module>", "lib.py::LIMIT", "reads", 1)

    assert only_the_range_reads(constant, [inside])
    assert not only_the_range_reads(constant, [inside, outside])
    assert not only_the_range_reads(function, [])
    script = a_range(tmp_path / "ts", {"app.ts": "export {};\n"}, {"lib.ts": "export const LIMIT = 5;\n"}, "typescript")
    assert not any(only_the_range_reads(item, []) for item in script.changed)  # the answer names it there
