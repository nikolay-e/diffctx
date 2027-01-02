import os
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts/epoch-push.sh"


def _git_mux(tmp_path, script):
    stub = tmp_path / "bin" / "git-mux"
    stub.parent.mkdir(exist_ok=True)
    stub.write_text(f"#!/bin/sh\n{script}\n")
    stub.chmod(0o755)


def _guarding_git_mux(tmp_path, env):
    env["HOME"] = str(tmp_path)
    _git_mux(
        tmp_path,
        '[ "$1" = --version ] && exit\necho "$@" >"$HOME/mux"\nfor ref; do :; done\n'
        '[ "$4" != --replace ] || force=-f\ngit push -q $force "$3" "$ref"',
    )


def _work_repo(tmp_path):
    # The script calls python3 by name; give it the interpreter running the suite (Argo has none on PATH).
    # The machine's own git-mux stays out of it.
    _git_mux(tmp_path, "exit 1")
    path = os.pathsep.join([str(tmp_path / "bin"), str(Path(sys.executable).parent), os.environ.get("PATH", "")])
    env = {**os.environ, "PATH": path, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
    work = tmp_path / "work"

    def git(*args, **kwargs):
        cwd = work if work.exists() else tmp_path
        return subprocess.check_output(["git", *args], cwd=cwd, env=env, text=True, **kwargs).strip()

    git("init", "--bare", "-b", "main", "remote.git")
    git("init", "-b", "main", "work")
    git("remote", "add", "origin", "../remote.git")
    git("config", "user.name", "Maintainer")
    git("config", "user.email", "maintainer@example.com")
    git("commit", "--allow-empty", "-m", "initial")
    git("push", "origin", "main")
    git("switch", "-c", "next")
    return git, work, env


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
@pytest.mark.parametrize("contribution", ["body", "author", "coauthor"])
def test_epoch_preserves_commit_evidence_and_contributors(tmp_path, contribution):
    git, work, env = _work_repo(tmp_path)
    git("commit", "--allow-empty", "-m", "fix: first")
    message = "fix: second\n\nPreserve the measured gate and its reason.\n\nRefs #123"
    args = ["commit", "--allow-empty", "-m", message]
    if contribution == "coauthor":
        args += ["-m", "Co-authored-by: Contributor <contributor@example.com>"]
    if contribution == "author":
        args += ["--author=Contributor <contributor@example.com>"]
    git(*args)
    before = git("rev-parse", "HEAD")
    result = subprocess.run(["bash", str(SCRIPT)], cwd=work, env=env, text=True, capture_output=True)
    if contribution == "body":
        assert result.returncode == 0, result.stderr
        assert message in git("log", "-1", "--format=%B")
        assert git("rev-list", "--count", "origin/main..HEAD") == "1"
        assert git("rev-parse", "HEAD") == git("rev-parse", "origin/next")
    else:
        assert result.returncode != 0, result.stdout
        assert git("rev-parse", "HEAD") == before
        assert not git("branch", "-r", "--list", "origin/next")


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
def test_last_folds_every_commit_under_the_last_message(tmp_path):
    git, work, env = _work_repo(tmp_path)
    for name in ("first", "second"):
        (work / f"{name}.txt").write_text("1\n")
        git("add", f"{name}.txt")
        git("commit", "-m", f"fix: {name}")
    result = subprocess.run(["bash", str(SCRIPT), "last"], cwd=work, env=env, text=True, capture_output=True)
    assert result.returncode == 0, result.stderr
    assert git("log", "--format=%s", "origin/main..origin/next") == "fix: second"
    assert git("diff", "--name-only", "origin/main", "origin/next").split() == ["first.txt", "second.txt"]
    (work / "third.txt").write_text("1\n")
    git("add", "third.txt")
    git("commit", "-m", "fix: third")
    again = subprocess.run(["bash", str(SCRIPT)], cwd=work, env=env, text=True, capture_output=True)
    assert again.returncode == 0, again.stderr
    git("fetch", "-q", "origin")
    assert git("rev-parse", "origin/next") == git("rev-parse", "HEAD")
    assert git("rev-list", "--count", "origin/main..origin/next") == "1"


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
@pytest.mark.parametrize("preflight_exit", [0, 1])
def test_a_failing_pins_preflight_stops_the_push(tmp_path, preflight_exit):
    git, work, env = _work_repo(tmp_path)
    (work / "scripts").mkdir()
    preflight = work / "scripts" / "pins-preflight.sh"
    base = tmp_path / "preflight-base"
    preflight.write_text(f'#!/usr/bin/env bash\necho "$1" > "{base}"\nexit {preflight_exit}\n')
    preflight.chmod(0o755)
    git("add", "scripts/pins-preflight.sh")
    git("commit", "-m", "fix: change")
    # Another session's edit of the script itself: the commit's own is the one that judges.
    preflight.write_text(f"#!/usr/bin/env bash\nexit {1 - preflight_exit}\n")
    result = subprocess.run(["bash", str(SCRIPT)], cwd=work, env=env, text=True, capture_output=True)
    assert base.read_text().strip() == "origin/main"
    assert len(git("worktree", "list").splitlines()) == 1
    pushed = bool(git("branch", "-r", "--list", "origin/next"))
    assert (result.returncode == 0) == (preflight_exit == 0), result.stderr
    assert pushed == (preflight_exit == 0)


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
@pytest.mark.parametrize("manifest_exit", [0, 1, 75])
def test_an_issue_no_commit_names_stops_the_landing(tmp_path, manifest_exit):
    git, work, env = _work_repo(tmp_path)
    git("tag", "v1.0.0")
    (work / "scripts/release").mkdir(parents=True)
    (work / "scripts/release/manifest.py").write_text(
        f"import sys\nopen('manifest-args', 'w').write(' '.join(sys.argv[1:]))\nsys.exit({manifest_exit})\n"
    )
    git("add", "scripts/release/manifest.py")
    git("commit", "-m", "fix: change")
    git("tag", "v2.0.0-rc.1")
    before = git("rev-parse", "origin/main")
    for step in ([], ["land"]):
        result = subprocess.run(["bash", str(SCRIPT), *step], cwd=work, env=env, text=True, capture_output=True)
    assert (work / "manifest-args").read_text() == "--gate --from v1.0.0 --to HEAD"
    assert (result.returncode == 0) == (manifest_exit == 0), result.stderr
    assert ("name the issues above" in result.stderr) == (manifest_exit == 1)
    assert ("the trackers could not be read" in result.stderr) == (manifest_exit == 75)
    landed = git("ls-remote", "origin", "refs/heads/main").split()[0]
    assert landed == (git("rev-parse", "HEAD") if manifest_exit == 0 else before)


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
def test_where_git_mux_guards_the_checkout_it_makes_the_landing(tmp_path):
    git, work, env = _work_repo(tmp_path)
    git("commit", "--allow-empty", "-m", "fix: change")
    git("push", "origin", "next")
    _guarding_git_mux(tmp_path, env)
    (work / "scripts/release").mkdir(parents=True)
    (work / "scripts/release/manifest.py").write_text("")
    git("tag", "v1.0.0", "main")
    result = subprocess.run(["bash", str(SCRIPT), "land"], cwd=work, env=env, text=True, capture_output=True)
    assert result.returncode == 0, result.stderr
    assert (tmp_path / "mux").read_text() == "push --to origin next:main\n"
    assert git("ls-remote", "origin", "refs/heads/main").split()[0] == git("rev-parse", "HEAD")


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
def test_git_mux_also_pushes_an_epoch_to_a_remote_that_dropped_next(tmp_path):
    git, work, env = _work_repo(tmp_path)
    git("push", "origin", "main:next")
    for replaces in ("--replace ", ""):
        git("commit", "--allow-empty", "-m", "fix: change")
        _guarding_git_mux(tmp_path, env)
        result = subprocess.run(["bash", str(SCRIPT)], cwd=work, env=env, text=True, capture_output=True)
        assert result.returncode == 0, result.stderr
        assert (tmp_path / "mux").read_text() == f"push --to origin {replaces}next:next\n"
        git("push", "origin", "--delete", "next")


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
def test_the_fold_leaves_another_sessions_uncommitted_work_as_it_is(tmp_path):
    git, work, env = _work_repo(tmp_path)
    (work / "shared.txt").write_text("base\n")
    git("add", "shared.txt")
    git("commit", "-m", "fix: first")
    (work / "shared.txt").write_text("another session's edit\n")
    (work / "staged.txt").write_text("another session's new file\n")
    git("add", "staged.txt")
    hooks = work / ".git" / "hooks"
    (hooks / "commit-msg").write_text("#!/bin/sh\necho 'shared checkout guard' >&2\nexit 1\n")
    (hooks / "post-commit").write_text('#!/bin/sh\necho "$GIT_MUX" >"$(git rev-parse --git-dir)/post-commit-ran"\n')
    for hook in ("commit-msg", "post-commit"):
        (hooks / hook).chmod(0o755)
    status = git("status", "--porcelain")
    result = subprocess.run(["bash", str(SCRIPT)], cwd=work, env=env, text=True, capture_output=True)
    assert result.returncode == 0, result.stderr
    assert (work / ".git" / "post-commit-ran").read_text() == "1\n"
    assert git("rev-list", "--count", "origin/main..HEAD") == "1"
    assert git("rev-parse", "HEAD") == git("rev-parse", "origin/next")
    assert git("status", "--porcelain") == status
    assert (work / "shared.txt").read_text() == "another session's edit\n"


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
@pytest.mark.parametrize("brought_in", [False, True])
def test_main_moved_underneath_is_folded_only_once_this_tree_carries_it(tmp_path, brought_in):
    git, work, env = _work_repo(tmp_path)
    git("commit", "--allow-empty", "-m", "fix: ours")
    other = tmp_path / "other"
    subprocess.check_call(["git", "clone", "-q", "-b", "main", str(tmp_path / "remote.git"), str(other)], env=env)
    (other / "bump.txt").write_text("1\n")
    for args in (
        ["add", "bump.txt"],
        ["-c", "user.name=Bot", "-c", "user.email=bot@example.com", "commit", "-qm", "chore: bump"],
        ["push", "-q", "origin", "main"],
    ):
        subprocess.check_call(["git", *args], cwd=other, env=env)
    git("fetch", "origin")
    if brought_in:
        git("cherry-pick", "origin/main")
    result = subprocess.run(["bash", str(SCRIPT)], cwd=work, env=env, text=True, capture_output=True)
    assert (result.returncode == 0) == brought_in, result.stderr
    if brought_in:
        assert git("rev-parse", "HEAD^") == git("rev-parse", "origin/main")
        assert git("log", "-1", "--format=%an") == "Maintainer"
        assert "chore: bump" not in git("log", "-1", "--format=%B")
    else:
        assert not git("branch", "-r", "--list", "origin/next")


@pytest.mark.skipif(os.name == "nt", reason="epoch delivery runs under POSIX bash")
@pytest.mark.parametrize("guarded", [False, True])
def test_a_remote_begun_anew_receives_the_epoch_and_none_of_our_history(tmp_path, guarded):
    git, work, env = _work_repo(tmp_path)
    git("init", "--bare", "-b", "main", str(tmp_path / "public.git"))
    git("remote", "add", "public", "../public.git")
    reworded = git("mktree", input=f"100644 blob {git('hash-object', '-w', '--stdin', input='reworded')}\tREADME\n")
    released = git("commit-tree", reworded, "-m", "release")
    git("tag", "public-base", released)
    git("push", "public", f"{released}:refs/heads/main")
    if guarded:
        _guarding_git_mux(tmp_path, env)

    def epoch_push(*step):
        return subprocess.run(["bash", str(SCRIPT), *step], cwd=work, env=env, text=True, capture_output=True)

    def public(branch):
        return git("--git-dir", "../public.git", "log", "--format=%s", branch).splitlines()

    for name, landed in (("first", ["release"]), ("second", ["fix: first", "release"])):
        for part in ("a", "b"):
            (work / f"{name}-{part}.txt").write_text("1\n")
            git("add", f"{name}-{part}.txt")
            git("commit", "-m", f"fix: {name}", "-m", "Why it is so.", "-m", "Refs fj#1")
            folded = epoch_push("last")
            assert folded.returncode == 0, folded.stderr
            assert "Refs fj#1" in git("log", "-1", "--format=%b")
            assert git("--git-dir", "../public.git", "log", "-1", "--format=%b", "next") == "Why it is so."
            assert public("main") == landed
            assert public("next") == [f"fix: {name}", *landed]
        done = epoch_push("land")
        assert done.returncode == 0, done.stderr
        assert public("main") == [f"fix: {name}", *landed]
        for remote in ("origin", "public"):
            assert git("rev-parse", f"{remote}/main^{{tree}}") == git("rev-parse", "HEAD^{tree}")
    assert git("rev-parse", "origin/main") == git("rev-parse", "HEAD")

    blob = git("hash-object", "-w", "--stdin", input="theirs")
    tree = git("mktree", input=f"100644 blob {blob}\tbump.txt\n")
    stray = git("commit-tree", tree, "-p", "public/main", "-m", "theirs")
    git("push", "public", f"{stray}:refs/heads/main")
    (work / "third.txt").write_text("1\n")
    git("add", "third.txt")
    git("commit", "-m", "fix: third")
    refused = epoch_push()
    assert refused.returncode != 0 and "never had" in refused.stderr
    assert public("main")[0] == "theirs"
