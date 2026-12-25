from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import uuid

try:
    import fcntl as _fcntl
except ImportError:
    _fcntl = None  # type: ignore[assignment]
from collections.abc import Generator
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import UTC
from pathlib import Path

WORKERS = int(os.environ.get("BENCH_WORKERS", "11"))
RESULTS_DIR = Path("results")

LINES_RE = re.compile(r"^(\d+)-(\d+)$")
_WORKSPACE_PREFIX_RE = re.compile(r"^/workspace/[^/]+/")

_LOCK_FILES = ("index.lock", "HEAD.lock", "refs/heads.lock")


def normalize_gold_path(path: str) -> str:
    return _WORKSPACE_PREFIX_RE.sub("", path)


def repos_dir(env_var: str = "CB_REPOS_DIR", suffix_var: str | None = None) -> Path:
    base = Path(os.environ.get(env_var, str(Path.home() / ".cache" / "contextbench_repos")))
    if suffix_var:
        sfx = os.environ.get(suffix_var, "")
        if sfx:
            base = base / sfx
    base.mkdir(parents=True, exist_ok=True)
    return base


def run_cmd(
    cmd: list[str], cwd: str | Path | None = None, check: bool = True, timeout: int = 120
) -> subprocess.CompletedProcess[str]:
    # check=False callers are written against returncode inspection; a raised
    # TimeoutExpired would bypass every one of their fallback paths (observed:
    # one `git clean` timeout in a worker's reused worktree escaped ensure_repo's
    # purge-and-recreate branch and poisoned every subsequent instance mapped to
    # that worktree — 5028/22968 results lost in the grid_p95_full run).
    try:
        return subprocess.run(cmd, cwd=cwd, text=True, capture_output=True, check=check, timeout=timeout)
    except subprocess.TimeoutExpired as e:
        if check:
            raise
        partial = e.stdout.decode(errors="replace") if isinstance(e.stdout, bytes) else (e.stdout or "")
        return subprocess.CompletedProcess(cmd, returncode=124, stdout=partial, stderr=f"run_cmd timeout after {timeout}s: {e}")


_C_ESCAPES = {"t": "\t", "n": "\n", "r": "\r", "b": "\b", "f": "\f", "v": "\v", "a": "\a", "\\": "\\", '"': '"'}


def _unquote_git_path(raw: str) -> str:
    # git's `core.quotepath` default wraps a path with bytes outside ASCII in
    # double quotes and writes those bytes as octal escapes; a literal reading
    # yields a path no repository has.
    if not (len(raw) >= 2 and raw.startswith('"') and raw.endswith('"')):
        return raw
    body = raw[1:-1]
    out = bytearray()
    i = 0
    while i < len(body):
        ch = body[i]
        if ch != "\\" or i + 1 >= len(body):
            out += ch.encode("utf-8")
            i += 1
        elif body[i + 1] in "01234567":
            digits = body[i + 1 : i + 4]
            span = len(digits) - len(digits.lstrip("01234567")) or len(digits)
            octal = "".join(c for c in digits[:span] if c in "01234567")
            out.append(int(octal, 8) & 0xFF)
            i += 1 + len(octal)
        else:
            out += _C_ESCAPES.get(body[i + 1], body[i + 1]).encode("utf-8")
            i += 2
    return out.decode("utf-8", errors="surrogateescape")


def _parse_diff_path(raw: str, prefix: str) -> str | None:
    if raw == "/dev/null":
        return None
    raw = _unquote_git_path(raw)
    return raw[len(prefix) :] if raw.startswith(prefix) else raw


def _classify_header_pair(cur_a: str | None, cur_b: str | None, added: set[str], deleted: set[str], modified: set[str]) -> None:
    if cur_a is None and cur_b is not None:
        added.add(cur_b)
    elif cur_a is not None and cur_b is None:
        deleted.add(cur_a)
    elif cur_a == cur_b and cur_a is not None:
        modified.add(cur_a)
    elif cur_a is not None and cur_b is not None:
        # Pure rename: old path is gone after the patch is applied,
        # only the new path exists on the post-patch worktree.
        deleted.add(cur_a)
        modified.add(cur_b)


def patch_files_detailed(patch: str) -> tuple[set[str], set[str], set[str]]:
    added: set[str] = set()
    deleted: set[str] = set()
    modified: set[str] = set()
    cur_a = cur_b = None
    rename_from: str | None = None
    for line in patch.splitlines():
        if line.startswith("diff --git "):
            cur_a = cur_b = None
            rename_from = None
        elif line.startswith("rename from "):
            rename_from = _unquote_git_path(line[len("rename from ") :])
        elif line.startswith("rename to "):
            # 100%-similarity renames carry no ---/+++ body; without this the
            # new path never enters the gold set and pure-rename instances
            # silently drop out of the sweep.
            target = _unquote_git_path(line[len("rename to ") :])
            if rename_from is not None:
                deleted.add(rename_from)
            modified.add(target)
            rename_from = None
        elif line.startswith("copy to "):
            added.add(_unquote_git_path(line[len("copy to ") :]))
        elif line.startswith("--- "):
            cur_a = _parse_diff_path(line[4:], "a/")
        elif line.startswith("+++ "):
            cur_b = _parse_diff_path(line[4:], "b/")
            _classify_header_pair(cur_a, cur_b, added, deleted, modified)
    return added, deleted, modified


def patch_files(patch: str) -> set[str]:
    added, deleted, modified = patch_files_detailed(patch)
    return added | deleted | modified


def patch_size_metrics(patch: str) -> dict[str, int]:
    """Lightweight per-instance descriptive numbers extracted from a unified diff.

    Used by the evaluator to stamp `n_changed_files`, `n_hunks`, and
    `diff_size_lines` into `EvalResult.extra` so cell aggregators can
    stratify recall by patch difficulty without re-parsing the diff.
    """
    added, deleted, modified = patch_files_detailed(patch)
    n_changed = len(added | deleted | modified)
    n_hunks = 0
    n_added_lines = 0
    n_removed_lines = 0
    for line in patch.splitlines():
        if line.startswith("@@ "):
            n_hunks += 1
        elif line.startswith("+") and not line.startswith("+++"):
            n_added_lines += 1
        elif line.startswith("-") and not line.startswith("---"):
            n_removed_lines += 1
    return {
        "n_changed_files": n_changed,
        "n_added_files": len(added),
        "n_deleted_files": len(deleted),
        "n_modified_files": len(modified),
        "n_hunks": n_hunks,
        "diff_added_lines": n_added_lines,
        "diff_removed_lines": n_removed_lines,
        "diff_size_lines": n_added_lines + n_removed_lines,
    }


def patch_files_at_head(patch: str) -> set[str]:
    """Files present on disk after the patch is applied — gold for file-recall metrics.

    Excludes pure deletions and old paths of pure renames, which no
    retrieval algorithm running against HEAD can return.
    """
    added, _, modified = patch_files_detailed(patch)
    return added | modified


def _shared_cache() -> Path:
    # Read per call, not at import: `--repos-dir` is applied after this module
    # is imported, and an import-time constant sent every bare clone to the
    # home directory while the disk probe measured the flag's volume.
    cache = Path(os.environ.get("CB_REPOS_DIR", str(Path.home() / ".cache" / "contextbench_repos")))
    cache.mkdir(parents=True, exist_ok=True)
    return cache


_PERF_CONFIG = (
    ("gc.auto", "0"),
    ("feature.manyFiles", "true"),
    ("index.version", "4"),
    ("core.untrackedCache", "true"),
    ("core.fsmonitor", "false"),
)


def _apply_perf_config(repo_dir: Path) -> None:
    for key, value in _PERF_CONFIG:
        run_cmd(["git", "-C", str(repo_dir), "config", key, value], check=False, timeout=10)


def _clone_one_repo(args: tuple[str, str]) -> None:
    repo, url = args
    safe_name = repo.replace("/", "__")
    cache_dir = _shared_cache() / safe_name
    if cache_dir.exists():
        _apply_perf_config(cache_dir)
        run_cmd(["git", "-C", str(cache_dir), "worktree", "prune"], check=False, timeout=30)
        return
    print(f"  Cloning {repo}...", flush=True)
    r = run_cmd(["git", "clone", "--quiet", "--bare", url, str(cache_dir)], check=False, timeout=600)
    if r.returncode != 0:
        print(f"  CLONE FAIL {repo}: {r.stderr}", flush=True)
        return
    _apply_perf_config(cache_dir)


def _fetch_one_commit(args: tuple[str, str]) -> None:
    repo, commit = args
    cache_dir = _shared_cache() / repo.replace("/", "__")
    if not cache_dir.exists():
        return
    r = run_cmd(["git", "-C", str(cache_dir), "cat-file", "-t", commit], check=False, timeout=30)
    if r.returncode != 0:
        print(f"  Fetching {commit[:12]} for {repo}...", flush=True)
        run_cmd(["git", "-C", str(cache_dir), "fetch", "--quiet", "origin", commit], check=False, timeout=600)


def warm_cache(instances: list[dict]) -> None:
    from concurrent.futures import ThreadPoolExecutor

    repos_to_clone: dict[str, str] = {}
    for inst in instances:
        repo = inst["repo"]
        if repo not in repos_to_clone:
            repos_to_clone[repo] = inst.get("repo_url") or f"https://github.com/{repo}.git"

    with ThreadPoolExecutor(max_workers=WORKERS) as pool:
        pool.map(_clone_one_repo, repos_to_clone.items())

    commits_to_fetch: dict[tuple[str, str], None] = {}
    for inst in instances:
        commits_to_fetch[(inst["repo"], inst["base_commit"])] = None

    with ThreadPoolExecutor(max_workers=WORKERS) as pool:
        pool.map(_fetch_one_commit, commits_to_fetch.keys())

    print(f"  Cache warm: {len(repos_to_clone)} repos", flush=True)


@contextmanager
def _cache_lock(cache_dir: Path) -> Generator[None, None, None]:
    lock_path = cache_dir.parent / f".{cache_dir.name}.lock"
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with open(lock_path, "w") as fd:
        if _fcntl is not None:
            _fcntl.flock(fd.fileno(), _fcntl.LOCK_EX)
        try:
            yield
        finally:
            if _fcntl is not None:
                _fcntl.flock(fd.fileno(), _fcntl.LOCK_UN)


def _purge_cache_dir(cache_dir: Path) -> None:
    shutil.rmtree(cache_dir, ignore_errors=True)


def _clone_bare(url: str, cache_dir: Path, attempts: int = 3, base_backoff: float = 5.0) -> bool:
    for attempt in range(1, attempts + 1):
        r = run_cmd(["git", "clone", "--quiet", "--bare", url, str(cache_dir)], check=False, timeout=900)
        if r.returncode == 0:
            return True
        _purge_cache_dir(cache_dir)
        if attempt < attempts:
            time.sleep(base_backoff * (2 ** (attempt - 1)))
        else:
            print(f"  CLONE FAIL {url}: {r.stderr}", flush=True)
    return False


def _is_bare_valid(cache_dir: Path) -> bool:
    r = subprocess.run(
        ["git", "-C", str(cache_dir), "rev-parse", "--verify", "HEAD"],
        capture_output=True,
        timeout=10,
    )
    return r.returncode == 0


def _ensure_bare_cache(repo_url: str, repo_name: str) -> Path | None:
    safe_name = repo_name.replace("/", "__")
    cache_dir = _shared_cache() / safe_name

    if cache_dir.exists() and _is_bare_valid(cache_dir):
        return cache_dir

    with _cache_lock(cache_dir):
        if cache_dir.exists():
            if _is_bare_valid(cache_dir):
                return cache_dir
            print(f"[ensure_repo] corrupt bare {cache_dir}, recloning", flush=True)
            _purge_cache_dir(cache_dir)
        url = repo_url or f"https://github.com/{repo_name}.git"
        if not _clone_bare(url, cache_dir):
            return None
        _apply_perf_config(cache_dir)
        return cache_dir


def _ensure_commit_present(cache_dir: Path, commit: str) -> bool:
    tree_ref = f"{commit}^{{tree}}"
    r = run_cmd(["git", "-C", str(cache_dir), "cat-file", "-e", tree_ref], check=False, timeout=30)
    if r.returncode == 0:
        return True
    with _cache_lock(cache_dir):
        r = run_cmd(["git", "-C", str(cache_dir), "cat-file", "-e", tree_ref], check=False, timeout=30)
        if r.returncode == 0:
            return True
        run_cmd(
            ["git", "-C", str(cache_dir), "fetch", "--quiet", "--depth=1", "origin", commit],
            check=False,
            timeout=600,
        )
        r = run_cmd(["git", "-C", str(cache_dir), "cat-file", "-e", tree_ref], check=False, timeout=30)
        return r.returncode == 0


def _remove_stale_locks(git_dir: Path) -> None:
    for lock_name in _LOCK_FILES:
        lock = git_dir / lock_name
        if lock.exists():
            try:
                lock.unlink()
            except OSError:
                pass


def _git_dir_for_repo(repo_dir: Path) -> Path:
    git_path = repo_dir / ".git"
    if git_path.is_file():
        content = git_path.read_text().strip()
        if content.startswith("gitdir: "):
            return Path(content[8:])
    return git_path


def _try_worktree_add(
    cache_dir: Path, repo_dir: Path, base_commit: str, checkout_timeout: int
) -> subprocess.CompletedProcess[str]:
    run_cmd(["git", "-C", str(cache_dir), "worktree", "prune", "--expire=now"], check=False, timeout=30)
    return run_cmd(
        ["git", "-C", str(cache_dir), "worktree", "add", "--detach", "--force", str(repo_dir), base_commit],
        check=False,
        timeout=checkout_timeout,
    )


def _worktree_state_verified(repo_dir: Path, base_commit: str) -> bool:
    head = run_cmd(["git", "-C", str(repo_dir), "rev-parse", "HEAD"], check=False, timeout=10)
    want = run_cmd(
        ["git", "-C", str(repo_dir), "rev-parse", f"{base_commit}^{{commit}}"],
        check=False,
        timeout=10,
    )
    if head.returncode != 0 or want.returncode != 0 or head.stdout.strip() != want.stdout.strip():
        return False
    status = run_cmd(["git", "-C", str(repo_dir), "status", "--porcelain"], check=False, timeout=30)
    return status.returncode == 0 and not status.stdout.strip()


def _try_reuse_worktree(repo_dir: Path, repo_name: str, base_commit: str, checkout_timeout: int) -> bool:
    """Per-worker isolated worktree reuse. The parent dir is already
    per-worker (UUID-keyed via `worker_dir`), so reusing the deterministic
    path across instances of the same repo is safe and saves a worktree add.
    Reuse is trusted ONLY after verifying HEAD == base_commit and a clean
    status — a checkout that "succeeds" against a stale/dirty tree used to
    be scored silently, producing run-to-run metric drift on a fully
    deterministic engine. On verification failure the dir is purged so the
    caller falls through to a fresh worktree add.
    """
    if not repo_dir.exists():
        return False
    _remove_stale_locks(_git_dir_for_repo(repo_dir))
    # 30s was too tight for vscode/mui-scale worktrees: the clean timed
    # out on every reuse, and (before run_cmd returned 124 instead of
    # raising) the escaped exception poisoned the worktree for all
    # subsequent instances. A timeout here now degrades to purge +
    # fresh worktree add via the verification below.
    run_cmd(["git", "-C", str(repo_dir), "clean", "-fd"], check=False, timeout=120)
    r = run_cmd(
        ["git", "-C", str(repo_dir), "checkout", "--force", base_commit],
        check=False,
        timeout=checkout_timeout,
    )
    if r.returncode == 0 and _worktree_state_verified(repo_dir, base_commit):
        return True
    reason = r.stderr.strip() if r.returncode != 0 else "stale HEAD or dirty tree after checkout"
    print(f"  RESET worktree {repo_name} ({reason})", flush=True)
    _purge_cache_dir(repo_dir)
    return False


def ensure_repo(
    repo_url: str,
    repo_name: str,
    base_commit: str,
    target_dir: Path,
    checkout_timeout: int = 120,
) -> Path | None:
    cache_dir = _ensure_bare_cache(repo_url, repo_name)
    if not cache_dir:
        return None

    # Unconditional cleanup of orphan worktrees from previously killed processes.
    # No-op on a clean cache; rescues worktree/<name>/locked after SIGKILL/OOM.
    run_cmd(["git", "-C", str(cache_dir), "worktree", "prune", "--expire=now"], check=False, timeout=30)

    if not _ensure_commit_present(cache_dir, base_commit):
        print(f"  WORKTREE/CHECKOUT FAIL {base_commit[:12]}: unreachable_commit (not in cache and fetch failed)", flush=True)
        return None

    repo_dir = target_dir / repo_name.replace("/", "__")
    if _try_reuse_worktree(repo_dir, repo_name, base_commit, checkout_timeout):
        return repo_dir

    r = _try_worktree_add(cache_dir, repo_dir, base_commit, checkout_timeout)
    if r.returncode != 0:
        time.sleep(1)
        _purge_cache_dir(repo_dir)
        repo_dir = target_dir / f"{repo_name.replace('/', '__')}__{uuid.uuid4().hex[:8]}"
        r = _try_worktree_add(cache_dir, repo_dir, base_commit, checkout_timeout)
    if r.returncode != 0:
        print(f"  worktree add failed for {repo_name}, retrying via _ensure_bare_cache: {r.stderr}", flush=True)
        cache_dir = _ensure_bare_cache(repo_url, repo_name)
        if not cache_dir:
            return None
        if not _ensure_commit_present(cache_dir, base_commit):
            print(f"  WORKTREE/CHECKOUT FAIL {base_commit[:12]}: unreachable_commit after retry", flush=True)
            return None
        _purge_cache_dir(repo_dir)
        r = _try_worktree_add(cache_dir, repo_dir, base_commit, checkout_timeout)
        if r.returncode != 0:
            print(f"  WORKTREE/CHECKOUT FAIL {base_commit[:12]}: {r.stderr}", flush=True)
            return None
    _apply_perf_config(repo_dir)
    return repo_dir


def prune_dead_worker_worktrees(repos_dir: Path) -> int:
    """Delete worktree checkouts owned by workers that no longer exist.

    Worker dirs are keyed `worktrees/w<pid>` (or `w<runner>_<pid>`); nothing
    removed them when a worker exited, so every cell of a sweep left its full
    checkouts behind — 606 stale trees / ~200 GB filled the disk mid-sweep.
    A dir is deleted only when its embedded pid is not alive AND the dir was
    minted in this process's own pid namespace: four containerized runners
    share the cache mount, and a peer's live pid looks dead from here, so
    only dirs carrying our own runner slug (or bare `w<pid>` dirs when no
    slug is set) are candidates. Pid reuse merely defers a dir to the next
    sweep. Returns the number of dirs removed.
    """
    root = repos_dir / "worktrees"
    if not root.exists():
        return 0
    runner = os.environ.get("RUNNER_NAME", "").replace("-", "_").replace(" ", "_")
    removed = 0
    for d in root.iterdir():
        if _is_prunable_worker_dir(d.name, runner):
            shutil.rmtree(d, ignore_errors=True)
            removed += 1
    if removed:
        print(f"pruned {removed} dead worker worktree dirs under {root}", flush=True)
    return removed


def _is_prunable_worker_dir(name: str, runner: str) -> bool:
    if not name.startswith("w"):
        return False
    if runner:
        if not name.startswith(f"w{runner}_"):
            return False
    elif "_" in name:
        return False
    try:
        pid = int(name.rsplit("_", 1)[-1].lstrip("w"))
    except ValueError:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return True  # dead in our namespace
    except PermissionError:
        return False  # alive, other user
    return False  # alive


STRICT_APPLY = "strict"
TOLERANT_APPLY = "ignore_whitespace"


@dataclass(frozen=True)
class ApplyOutcome:
    """Whether the gold patch landed, and under which apply gate.

    ``mode`` is ``None`` when nothing was applied, ``"strict"`` for the exact
    ``git apply --index``, and ``"ignore_whitespace"`` for the tolerant retry.
    Callers stamp it into the instance record so a tolerantly-applied row stays
    distinguishable from a strictly-applied one in the evaluation artifacts.
    """

    applied: bool
    mode: str | None = None

    def __bool__(self) -> bool:
        return self.applied


def _apply_patch_to_index(repo_dir: Path, patch_path: str) -> str | None:
    """Strict apply first, whitespace-tolerant retry only on failure.

    ``git apply`` is atomic (a rejected hunk leaves the worktree and index
    untouched), so the retry starts from the same state as the strict attempt.

    ``--ignore-whitespace`` relaxes whitespace-only context mismatches, never
    content: it absorbs the dataset class of LF-normalized gold patches over
    CRLF repository blobs (5 deterministic PolyBench-500 apply failures,
    issues #96 / #171). ``--3way`` is deliberately NOT used as a further
    fallback -- it fuzzy-merges and silently produces wrong-content commits.
    """
    strict = run_cmd(["git", "-C", str(repo_dir), "apply", "--index", patch_path], check=False)
    if strict.returncode == 0:
        return STRICT_APPLY
    tolerant = run_cmd(["git", "-C", str(repo_dir), "apply", "--index", "--ignore-whitespace", patch_path], check=False)
    if tolerant.returncode == 0:
        print(f"  APPLY TOLERANT (--ignore-whitespace): strict apply said {strict.stderr[:200]}")
        return TOLERANT_APPLY
    print(f"  APPLY FAIL: {tolerant.stderr[:300]}")
    return None


def apply_gold_patch(repo_dir: Path, patch_text: str, message: str = "bench") -> ApplyOutcome:
    """Apply ``patch_text`` as a real commit on top of HEAD.

    Two failure modes were observed in production and are now defended:

    1. **`git commit` silently fails when no `user.email` / `user.name`
       is configured.** Subprocess returncode is non-zero but the
       previous code passed `check=False`, so HEAD never advanced. The
       worktree's existing HEAD is then a `base_commit` -- often a
       merge commit from SWE-bench data -- and any downstream
       ``HEAD~1..HEAD`` query returns the merge's own diff (against an
       arbitrary first-parent), which has nothing to do with the gold
       patch. This corrupted ~53% of swebench_verified measurements.
       Fix: pass `-c user.name=... -c user.email=...` inline, and
       check the commit's exit code explicitly.

    2. **A whitespace-tolerant apply must not be the default gate.**
       See `_apply_patch_to_index`: exact apply runs first and the
       relaxed one only as a recorded fallback, so the artifact keeps
       the distinction instead of silently loosening the gate.

    Returns a falsy outcome on apply error, commit error, or empty commit
    (HEAD didn't advance). Caller should flag these as
    ``status="apply_fail"`` and exclude from metrics.
    """
    with tempfile.NamedTemporaryFile(mode="w", suffix=".patch", delete=False, newline="", encoding="utf-8") as f:
        f.write(patch_text)
        patch_path = f.name
    try:
        mode = _apply_patch_to_index(repo_dir, patch_path)
        if mode is None:
            return ApplyOutcome(False)

        before = run_cmd(
            ["git", "-C", str(repo_dir), "rev-parse", "HEAD"],
            check=False,
        ).stdout.strip()

        commit_r = run_cmd(
            [
                "git",
                "-c",
                "user.name=diffctx-bench",
                "-c",
                "user.email=bench@diffctx.local",
                "-C",
                str(repo_dir),
                "commit",
                "-m",
                message,
                "--no-verify",
            ],
            check=False,
        )
        if commit_r.returncode != 0:
            print(f"  COMMIT FAIL: {commit_r.stderr[:300]}")
            return ApplyOutcome(False)

        after = run_cmd(
            ["git", "-C", str(repo_dir), "rev-parse", "HEAD"],
            check=False,
        ).stdout.strip()
        if before == after:
            # HEAD didn't move -- commit silently no-op'd. Treat as failure.
            print(f"  COMMIT NOOP: HEAD still at {before[:12]}")
            return ApplyOutcome(False)
        return ApplyOutcome(True, mode)
    finally:
        os.unlink(patch_path)


def apply_as_commit(repo_dir: Path, patch_text: str, message: str = "bench") -> bool:
    """Boolean view of `apply_gold_patch` for callers that do not record the
    apply mode (leave-one-out partial patches, forensic diagnostics)."""
    return apply_gold_patch(repo_dir, patch_text, message).applied


def reset_to_parent(repo_dir: Path) -> None:
    expected = run_cmd(["git", "-C", str(repo_dir), "rev-parse", "HEAD~1"], check=False, timeout=10)
    r = run_cmd(["git", "-C", str(repo_dir), "reset", "--hard", "HEAD~1"], check=False, timeout=30)
    after = run_cmd(["git", "-C", str(repo_dir), "rev-parse", "HEAD"], check=False, timeout=10)
    restored = (
        expected.returncode == 0
        and r.returncode == 0
        and after.returncode == 0
        and expected.stdout.strip() == after.stdout.strip()
    )
    if not restored:
        # The reuse path in ensure_repo re-verifies HEAD + cleanliness and
        # recreates the worktree, so a failed reset degrades to one extra
        # worktree add instead of silently scoring the next instance on a
        # stale tree.
        print(f"  RESET FAIL {repo_dir.name}: HEAD not restored ({r.stderr.strip()})", flush=True)


def parse_lines_field(lines_str: str) -> tuple[int, int] | None:
    m = LINES_RE.match(lines_str.strip())
    if not m:
        return None
    s, e = int(m.group(1)), int(m.group(2))
    if s < 1 or e < s:
        return None
    return (s, e)


def load_results(path: Path) -> list[dict]:
    data = json.loads(path.read_text())
    if isinstance(data, dict) and "results" in data:
        return list(data["results"])
    if isinstance(data, list):
        return data
    raise ValueError(f"unexpected results shape in {path}: {type(data).__name__}")


def _git_commit_sha() -> str:
    try:
        r = subprocess.run(
            ["git", "rev-parse", "--short=7", "HEAD"],
            capture_output=True,
            text=True,
            timeout=5,
        )
        return r.stdout.strip() or "unknown"
    except Exception:
        return "unknown"


def save_results(results: list, tag: str, output_dir: Path = RESULTS_DIR, **meta) -> Path:
    import platform
    import sys
    from datetime import datetime

    envelope = {
        "meta": {
            "timestamp": datetime.now(UTC).isoformat(),
            "command": " ".join(sys.argv),
            "python_version": sys.version.split()[0],
            "platform": platform.platform(),
            "git_commit": _git_commit_sha(),
            **meta,
        },
        "results": results,
    }
    output_dir.mkdir(parents=True, exist_ok=True)
    path = output_dir / f"{tag}.json"
    path.write_text(json.dumps(envelope, indent=2))
    print(f"\nResults saved to {path}")
    return path


_worker_id: str = ""


def _init_worker() -> None:
    global _worker_id
    import importlib
    import warnings

    warnings.filterwarnings("ignore", category=SyntaxWarning)

    # Explicit assignment, not setdefault: parent may have inherited a
    # different value (e.g. ambient RAYON_NUM_THREADS=24 from a shell
    # profile) which would defeat the cap. With N workers each running
    # Rayon at full core count, we get N x cores threads contending for
    # the same cores — the calibration timeout breaks before the
    # algorithm finishes.
    os.environ["RAYON_NUM_THREADS"] = os.environ.get("BENCH_RAYON_THREADS", "1")
    os.environ["OMP_NUM_THREADS"] = "1"
    os.environ["MKL_NUM_THREADS"] = "1"
    os.environ["OPENBLAS_NUM_THREADS"] = "1"
    os.environ["TOKENIZERS_PARALLELISM"] = "false"

    for mod in (
        "diffctx._diffctx",
        "diffctx._native.pipeline",
        "tiktoken",
    ):
        try:
            importlib.import_module(mod)
        except ImportError:
            pass

    _worker_id = uuid.uuid4().hex[:12]


def worker_dir(base: Path) -> Path:
    wid = _worker_id or uuid.uuid4().hex[:12]
    d = base / f"w{wid}"
    d.mkdir(exist_ok=True)
    return d


def _collect_result(results: list, r, collect: str) -> None:
    if collect == "extend":
        results.extend(r)
    elif r:
        results.append(r)


def _run_serial(worker_fn, run_args: list, collect: str) -> list:
    results: list = []
    for a in run_args:
        _collect_result(results, worker_fn(a), collect)
    return results


def _run_pool(worker_fn, run_args: list, workers: int, collect: str) -> list:
    import traceback
    from concurrent.futures import ProcessPoolExecutor, as_completed
    from concurrent.futures.process import BrokenProcessPool

    batch_size = int(os.environ.get("BENCH_BATCH_SIZE", str(max(workers * 4, 20))))
    results: list = []
    dropped = 0
    for batch_start in range(0, len(run_args), batch_size):
        batch = run_args[batch_start : batch_start + batch_size]
        try:
            with ProcessPoolExecutor(max_workers=workers, initializer=_init_worker) as pool:
                futures = {pool.submit(worker_fn, a): a[0] for a in batch}
                for future in as_completed(futures):
                    try:
                        _collect_result(results, future.result(), collect)
                    except BrokenProcessPool as e:
                        dropped += 1
                        print(f"  WORKER CRASH [{futures[future]}]: {type(e).__name__}", flush=True)
                    except Exception as e:
                        dropped += 1
                        print(
                            f"  WORKER CRASH [{futures[future]}]: {type(e).__name__}: {e}\n{traceback.format_exc()}", flush=True
                        )
        except BrokenProcessPool as e:
            dropped += len(batch)
            print(f"  POOL CRASH batch {batch_start}-{batch_start + len(batch)}: {e}", flush=True)
    if dropped:
        # Dropped items produce NO result row — they vanish from every
        # denominator downstream. Make the shrinkage impossible to miss.
        print(f"  WARNING: {dropped}/{len(run_args)} tasks produced no result (worker/pool crashes above)", flush=True)
    return results


def run_parallel(worker_fn, run_args: list, workers: int, collect: str = "append") -> list:
    if workers > 1:
        return _run_pool(worker_fn, run_args, workers, collect)
    return _run_serial(worker_fn, run_args, collect)
