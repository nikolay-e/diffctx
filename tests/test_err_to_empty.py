"""An error never becomes an empty answer unseen: the forms clippy cannot name, listed and held by baselines.

Rust: `let _ = <expr>;`, `Err(_) => <empty>` and `if let Ok(..) = .. { }` without an else, outside test code;
an `if let Ok(..) = <expr>.inspect_err(|e| <run>.note(..))` records its failure and is not a site.
Python: an `except` handler under `src/diffctx` that ends in nothing (`pass`, `continue`, `return []/{}/None/0`, an empty assignment).
Each baseline (`tests/err_to_empty/`) lists today's sites and is read both ways: a new site fails, and so does a listed
site that is gone. Fix a site by making its failure a named gap, then delete its row; regenerate with
`python tests/test_err_to_empty.py --write` only after reading what changed.
"""

import ast
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).parent.parent
BASELINES = Path(__file__).parent / "err_to_empty"

LITERALS = re.compile(r"""r(?P<h>\#*)"(?:.|\n)*?"(?P=h)|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])'|//[^\n]*|/\*(?:.|\n)*?\*/""")
LET_DISCARD = re.compile(r"\blet\s+_\s*(?::[^=;]+)?=(?!=)")
ERR_ARM = re.compile(r"\bErr\(\s*\w*\s*\)\s*=>")
IF_LET_OK = re.compile(r"\bif\s+let\s+Ok\(")
NOTED_ERR = re.compile(r"\.inspect_err\(\s*\|[^|]*\|[^;{}]*\.note\(")
CFG_TEST = re.compile(r"#\[cfg\((?:test|all\(test)")
FN_NAME = re.compile(r"\bfn\s+(\w+)")
EMPTY_VALUE = re.compile(
    r"(?:return\b\s*)?(?:Ok\(\s*)?(?:Vec::new\(\)|vec!\[\]|None|false|0|String::new\(\)|\(\)|[\w:]*::default\(\)|Default::default\(\)|continue|break|)\s*\)?\s*;?",
)
OPEN, CLOSE = "([{", ")]}"


def _blank(source: str) -> str:
    """Strings and comments become spaces: offsets stay, so a hit maps back to the original line."""
    return LITERALS.sub(lambda m: re.sub(r"[^\n]", " ", m.group()), source)


def _match(text: str, start: int) -> int:
    """Offset just past the bracket that closes the one opening at `start`."""
    depth = 0
    for i in range(start, len(text)):
        if text[i] in OPEN:
            depth += 1
        elif text[i] in CLOSE:
            depth -= 1
            if depth == 0:
                return i + 1
    return len(text)


def _first_block(text: str, start: int) -> int:
    """Offset of the first `{` at bracket depth zero from `start`."""
    depth = 0
    for i in range(start, len(text)):
        if text[i] in "([":
            depth += 1
        elif text[i] in ")]":
            depth -= 1
        elif text[i] == "{" and depth == 0:
            return i
    return len(text)


def _test_spans(text: str) -> list[tuple[int, int]]:
    spans = []
    for m in CFG_TEST.finditer(text):
        item = re.compile(r"[{;]").search(text, m.end())
        if item:
            spans.append((m.start(), _match(text, item.start()) if item.group() == "{" else item.end()))
    return spans


def _arm_body(text: str, start: int) -> str:
    rest = text[start:]
    stripped = rest.lstrip()
    if stripped.startswith("{"):
        offset = start + len(rest) - len(stripped)
        return text[offset + 1 : _match(text, offset) - 1].strip()
    depth = 0
    end = len(rest)
    for i, c in enumerate(rest):
        if c in OPEN:
            depth += 1
        elif c in CLOSE:
            depth -= 1
            if depth < 0:
                end = i
                break
        elif c == "," and depth == 0:
            end = i
            break
    return rest[:end].strip()


def rust_sites(path: str, source: str) -> list[str]:
    text = _blank(source)
    tests = _test_spans(text)
    fns = [(m.start(), m.group(1)) for m in FN_NAME.finditer(text)]
    sites = []

    def add(form: str, at: int) -> None:
        if any(a <= at < b for a, b in tests):
            return
        fn = next((name for pos, name in reversed(fns) if pos < at), "")
        end = source.find("\n", at)
        line = " ".join(source[source.rfind("\n", 0, at) + 1 : end if end >= 0 else len(source)].split())
        sites.append(f"{path}\t{fn}\t{form}\t{line[:120]}")

    for m in LET_DISCARD.finditer(text):
        add("let-discard", m.start())
    for m in ERR_ARM.finditer(text):
        if EMPTY_VALUE.fullmatch(_arm_body(text, m.end())):
            add("err-arm-empty", m.start())
    for m in IF_LET_OK.finditer(text):
        block = _first_block(text, m.end() - 1)
        noted = NOTED_ERR.search(text, m.end(), block)
        if not noted and not text[_match(text, block) :].lstrip().startswith("else"):
            add("if-let-ok-no-else", m.start())
    return sites


def _empty(node: ast.expr | None) -> bool:
    if node is None:
        return True
    if isinstance(node, ast.Constant):
        return node.value in (None, False, 0, "", b"")
    if isinstance(node, (ast.List, ast.Tuple, ast.Set)):
        return not node.elts
    if isinstance(node, ast.Dict):
        return not node.keys
    return (
        isinstance(node, ast.Call)
        and isinstance(node.func, ast.Name)
        and node.func.id in ("list", "dict", "set", "tuple", "str")
        and not node.args
    )


def _handler_kind(handler: ast.ExceptHandler) -> str | None:
    body = [b for b in handler.body if not (isinstance(b, ast.Expr) and isinstance(b.value, ast.Constant))]
    if all(isinstance(b, ast.Pass) for b in body):
        return "except-pass"
    if len(body) == 1 and isinstance(body[0], ast.Return) and _empty(body[0].value):
        return "except-return-empty"
    if len(body) == 1 and isinstance(body[0], (ast.Continue, ast.Break)):
        return "except-continue"
    if any(isinstance(b, ast.Raise) for b in body):
        return None
    if any(isinstance(b, ast.Assign) and _empty(b.value) for b in body):
        return "except-assign-empty"
    if len(body) == 2 and isinstance(body[-1], ast.Return) and _empty(body[-1].value):
        return "except-log-return-empty"
    return None


def python_sites(path: str, source: str) -> list[str]:
    sites = []

    class Visitor(ast.NodeVisitor):
        fn = ""

        def visit_FunctionDef(self, node: ast.FunctionDef) -> None:
            outer, self.fn = self.fn, node.name
            self.generic_visit(node)
            self.fn = outer

        visit_AsyncFunctionDef = visit_FunctionDef  # noqa: N815 (the ast visitor protocol names it)

        def visit_ExceptHandler(self, node: ast.ExceptHandler) -> None:
            kind = _handler_kind(node)
            if kind:
                caught = ast.unparse(node.type) if node.type else "bare"
                sites.append(f"{path}\t{self.fn}\t{kind}\texcept {caught}")
            self.generic_visit(node)

    Visitor().visit(ast.parse(source))
    return sites


def _all_rust() -> list[str]:
    return [
        site
        for p in sorted(ROOT.glob("crates/*/src/**/*.rs"))
        for site in rust_sites(p.relative_to(ROOT).as_posix(), p.read_text(encoding="utf-8"))
    ]


def _all_python() -> list[str]:
    return [
        site
        for p in sorted((ROOT / "src" / "diffctx").rglob("*.py"))
        for site in python_sites(p.relative_to(ROOT).as_posix(), p.read_text(encoding="utf-8"))
    ]


def _baseline(name: str) -> list[str]:
    lines = (BASELINES / name).read_text(encoding="utf-8").splitlines()
    return [line for line in lines if line and not line.startswith("#")]


def _drift(found: list[str], baseline: list[str]) -> str:
    new, gone = Counter(found) - Counter(baseline), Counter(baseline) - Counter(found)
    return "".join(
        [f"\n  new, not in the baseline: {s!r}" for s in sorted(new.elements())]
        + [f"\n  listed but gone (delete the row): {s!r}" for s in sorted(gone.elements())]
    )


def test_rust_error_to_empty_forms_are_exactly_the_baseline():
    found = _all_rust()
    assert found, "no site found: the scan has stopped seeing the tree"
    assert not _drift(found, _baseline("rust.tsv")), _drift(found, _baseline("rust.tsv"))


def test_python_error_to_empty_handlers_are_exactly_the_baseline():
    found = _all_python()
    assert found, "no handler found: the scan has stopped seeing the tree"
    assert not _drift(found, _baseline("python.tsv")), _drift(found, _baseline("python.tsv"))


def test_planted_rust_forms_are_found_and_their_safe_twins_are_not():
    planted = """
fn read(p: &Path) -> Vec<u8> {
    let _ = std::fs::remove_file(p);
    let bytes = match std::fs::read(p) {
        Ok(b) => b,
        Err(_) => Vec::new(),
    };
    let more = match load() {
        Ok(b) => b,
        Err(e) => { None }
    };
    if let Ok(meta) = std::fs::metadata(p) {
        touch(meta);
    }
    bytes
}
"""
    forms = [s.split("\t")[2] for s in rust_sites("a.rs", planted)]
    assert sorted(forms) == ["err-arm-empty", "err-arm-empty", "if-let-ok-no-else", "let-discard"]
    unnoted = "fn f(p: &Path) { if let Ok(m) = std::fs::metadata(p).inspect_err(|e| drop(e)) { touch(m); } }"
    assert [s.split("\t")[2] for s in rust_sites("c.rs", unnoted)] == ["if-let-ok-no-else"]
    safe = """
fn read(p: &Path) -> Result<Vec<u8>, Error> {
    let bytes = match std::fs::read(p) {
        Ok(b) => b,
        Err(_) => return Err(Error::Unread),
    };
    if let Ok(meta) = std::fs::metadata(p) { touch(meta); } else { note_gap(p); }
    if let Ok(meta) = std::fs::metadata(p).inspect_err(|e| run.note(reason_for(e))) { touch(meta); }
    // let _ = commented(p);
    let text = "let _ = quoted(p);";
    let _x = 1;
    bytes
}
#[cfg(test)]
mod tests {
    fn t() { let _ = std::fs::read("x"); }
}
"""
    assert rust_sites("b.rs", safe) == []


def test_planted_python_handlers_are_found_and_their_safe_twins_are_not():
    planted = """
def a():
    try:
        run()
    except OSError:
        return []
def b():
    for x in xs:
        try:
            run(x)
        except (ValueError, KeyError):
            continue
def c():
    try:
        run()
    except Exception:
        pass
def d():
    try:
        return run()
    except OSError as e:
        log(e)
        return None
"""
    kinds = [s.split("\t")[2] for s in python_sites("a.py", planted)]
    assert kinds == ["except-return-empty", "except-continue", "except-pass", "except-log-return-empty"]
    safe = """
def e():
    try:
        run()
    except OSError:
        raise
def f():
    try:
        run()
    except OSError as e:
        return str(e)
"""
    assert python_sites("b.py", safe) == []


if __name__ == "__main__" and sys.argv[1:] == ["--write"]:
    header = "# path\tfunction\tform\tcode; a multiset, read both ways by tests/test_err_to_empty.py\n"
    for name, sites in (("rust.tsv", _all_rust()), ("python.tsv", _all_python())):
        (BASELINES / name).write_text(header + "\n".join(sorted(sites)) + "\n", encoding="utf-8")
