import dataclasses
import gzip
import json
import os
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

import pytest

import gitrepo
import indexing
import runners
from corpus import Tool, load_corpus
from indexing import scrubbed_env
from toolbin import _place


def context(tmp_path: Path, language: str, name: str = "x") -> runners.Context:
    corpus = load_corpus()
    repo = next(r for r in corpus.repos if r.language == language)
    return runners.Context(
        corpus, repo, "a" * 40, tmp_path / name, tmp_path / "index.scip", tmp_path, scrubbed_env(tmp_path), True, 5
    )


def test_the_environment_handed_to_indexers_carries_no_tokens_and_two_distinct_npm_configs(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setenv("GITHUB_TOKEN", "secret")
    monkeypatch.setenv("NPM_TOKEN", "secret")

    env = scrubbed_env(tmp_path)

    assert not any("TOKEN" in key or key.startswith("AWS_") for key in env)
    assert env["npm_config_ignore_scripts"] == "true"
    assert env["npm_config_userconfig"] != env["npm_config_globalconfig"]
    assert env["HOME"] == str(tmp_path)


def test_build_output_directories_are_not_code_files_of_the_snapshot(tmp_path: Path):
    for directory in ("src", "target", "node_modules", "build", "vendor", ".gradle"):
        (tmp_path / directory / "pkg").mkdir(parents=True)
        (tmp_path / directory / "pkg" / "A.kt").write_text("class A\n")

    assert indexing.present_code_files(tmp_path, "kotlin") == {"src/pkg/A.kt"}


def test_release_archives_are_unpacked_to_the_binary(tmp_path: Path):
    def tool(archive: str) -> Tool:
        return Tool("scip", "1", "https://x/{version}", "any", archive, {"any": "0" * 64})

    packed = tmp_path / "in"
    packed.mkdir()
    (packed / "scip").write_bytes(b"binary")
    with tarfile.open(tmp_path / "a.tar.gz", "w:gz") as archive:
        archive.add(packed / "scip", arcname="release/scip")
    (tmp_path / "a.gz").write_bytes(gzip.compress(b"binary"))
    (tmp_path / "plain").write_bytes(b"binary")

    for kind, payload in (("tar.gz", "a.tar.gz"), ("gz", "a.gz"), ("file", "plain")):
        target = tmp_path / kind / "scip"
        target.parent.mkdir()
        _place(tool(kind), tmp_path / payload, tmp_path / kind, target)
        assert target.read_bytes() == b"binary"


def test_a_container_is_detected_by_its_marker_file_or_its_cgroup(tmp_path: Path):
    marker, cgroup = tmp_path / "dockerenv", tmp_path / "cgroup"
    cgroup.write_text("0::/user.slice/session-3.scope\n")
    assert not runners.in_container(marker, cgroup)

    cgroup.write_text("12:cpu:/docker/3f2a\n")
    assert runners.in_container(marker, cgroup)

    cgroup.write_text("0::/\n")
    marker.write_text("")
    assert runners.in_container(marker, cgroup)
    assert not runners.in_container(tmp_path / "none", tmp_path / "also-none")


def test_a_kubernetes_pod_is_a_container_even_under_a_cgroup_namespace(tmp_path: Path):
    cgroup = tmp_path / "cgroup"
    cgroup.write_text("0::/\n")
    mount = tmp_path / "serviceaccount"
    assert not runners.in_container(tmp_path / "none", cgroup, mount)
    mount.mkdir()
    assert runners.in_container(tmp_path / "none", cgroup, mount)


def test_a_variable_named_like_the_kubelets_is_not_a_container(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    cgroup = tmp_path / "cgroup"
    cgroup.write_text("0::/\n")
    monkeypatch.setenv("KUBERNETES_SERVICE_HOST", "192.0.2.1")
    assert not runners.in_container(tmp_path / "none", cgroup, tmp_path / "no-mount")


def test_the_sandbox_variable_alone_vouches_for_nothing(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    monkeypatch.setattr(runners, "in_container", lambda: False)
    monkeypatch.setenv(runners.SANDBOX_VARIABLE, "1")

    assert not runners.sandboxed()
    with pytest.raises(SystemExit, match="no container is detected"):
        runners.refuse_unfounded_sandbox_claim()

    monkeypatch.setattr(runners, "in_container", lambda: True)
    assert runners.sandboxed()
    runners.refuse_unfounded_sandbox_claim()
    monkeypatch.delenv(runners.SANDBOX_VARIABLE)
    assert not runners.sandboxed()


def test_gradle_never_runs_on_the_host_not_even_when_the_variable_is_set(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    ctx = context(tmp_path, "kotlin")
    launcher = tmp_path / "scip-java"
    launcher.write_bytes(b"#!/bin/sh\n")
    monkeypatch.setattr(runners, "tool_path", lambda tool: launcher)
    monkeypatch.setattr(runners, "CACHE", tmp_path / "cache")  # nothing of the shared cache is trimmed or created
    monkeypatch.setattr(runners, "in_container", lambda: False)
    monkeypatch.setenv(runners.SANDBOX_VARIABLE, "1")
    monkeypatch.setattr(runners.shutil, "which", lambda name: "/usr/bin/docker")
    contained = runners.plan_kotlin(ctx)
    monkeypatch.setattr(runners.shutil, "which", lambda name: None)
    blocked = runners.plan_kotlin(ctx)
    monkeypatch.setattr(runners, "in_container", lambda: True)
    in_place = runners.plan_kotlin(ctx)

    assert (
        contained.command and contained.command[:2] == ["/usr/bin/docker", "run"] and runners.SANDBOX_IMAGE in contained.command
    )
    assert not contained.runs_third_party_code
    mounts = [arg for arg in contained.command if ":" in arg and arg.startswith("/")]
    assert not any(str(Path.home()) == arg.split(":")[0] for arg in mounts)
    assert set(contained.env) <= {"PATH", "HOME", "DOCKER_HOST", "DOCKER_CONTEXT"}
    assert blocked.command is None and blocked.blocked.startswith(runners.NEEDS_SANDBOX)
    assert in_place.command and in_place.command[0] != "/usr/bin/docker" and in_place.runs_third_party_code


def test_a_plan_that_runs_third_party_code_here_is_refused_outside_a_container(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    corpus = load_corpus()
    repo = next(r for r in corpus.repos if r.language == "kotlin")
    ran = tmp_path / "ran"
    plan = runners.Plan(["touch", str(ran)], {"PATH": os.environ["PATH"]}, runs_third_party_code=True)
    monkeypatch.setitem(runners.PLANNERS, "kotlin", lambda ctx: plan)
    monkeypatch.setattr(runners, "sandboxed", lambda: False)
    monkeypatch.setattr(indexing, "sandboxed", lambda: False)

    refused = indexing._run_indexer(corpus, repo, "a" * 40, tmp_path, tmp_path / "x.scip", tmp_path, {}, False)

    assert not refused.ok and refused.reason.startswith(runners.NEEDS_SANDBOX) and not ran.exists()


def test_run_py_refuses_the_sandbox_variable_where_no_container_is_detected():
    here = Path(__file__).resolve().parents[1]
    env = {"PATH": os.environ["PATH"], "ORACLE_SANDBOX": "1"}
    done = subprocess.run(
        [sys.executable, str(here / "run.py"), "report", "--help"], cwd=here, env=env, capture_output=True, text=True
    )
    in_container = runners.in_container()

    assert (done.returncode == 0) == in_container
    assert in_container or "no container is detected" in done.stderr


def test_gradle_outputs_are_dropped_from_a_snapshot_but_a_source_directory_named_build_is_kept(tmp_path: Path):
    (tmp_path / ".gradle").mkdir()
    (tmp_path / "mod" / "build").mkdir(parents=True)
    (tmp_path / "mod" / "build.gradle.kts").write_text("", encoding="utf-8")
    (tmp_path / "tools" / "build").mkdir(parents=True)
    (tmp_path / "tools" / "build" / "Main.kt").write_text("", encoding="utf-8")

    runners.clean_gradle_outputs(tmp_path)

    assert not (tmp_path / ".gradle").exists() and not (tmp_path / "mod" / "build").exists()
    assert (tmp_path / "tools" / "build" / "Main.kt").exists()


def test_a_missing_tsconfig_is_replaced_by_one_that_includes_javascript(tmp_path: Path):
    runners.cover_everything(tmp_path)

    written = json.loads((tmp_path / "tsconfig.json").read_text())
    assert written["compilerOptions"]["allowJs"] is True and written["include"] == ["**/*"] and "extends" not in written
    assert written["compilerOptions"]["moduleResolution"] == "bundler"


def test_a_narrow_tsconfig_is_kept_beside_the_oracles_and_extended(tmp_path: Path):
    (tmp_path / "tsconfig.json").write_text('{"compilerOptions": {"jsx": "react"}, "include": ["src"]}')

    runners.cover_everything(tmp_path)
    runners.cover_everything(tmp_path)  # a second run leaves the first one's files alone

    assert json.loads((tmp_path / "tsconfig.repo.json").read_text())["include"] == ["src"]
    written = json.loads((tmp_path / "tsconfig.json").read_text())
    assert written["extends"] == "./tsconfig.repo.json" and written["include"] == ["**/*"]
    assert "moduleResolution" not in written["compilerOptions"]


def test_a_solution_style_tsconfig_is_not_extended(tmp_path: Path):
    (tmp_path / "tsconfig.json").write_text('{"files": [], "references": [{"path": "./tsconfig.build.json"}]}')

    runners.cover_everything(tmp_path)

    written = json.loads((tmp_path / "tsconfig.json").read_text())
    assert "extends" not in written and written["compilerOptions"]["moduleResolution"] == "bundler"
    assert (tmp_path / "tsconfig.repo.json").exists()


def test_python_is_indexed_under_a_pyright_config_that_includes_every_file(tmp_path: Path):
    ctx = context(tmp_path, "python")
    ctx.tree.mkdir()
    (ctx.tree / "pyproject.toml").write_text('[tool.pyright]\ninclude = ["src/click"]\n')

    plan = runners.plan_python(ctx)

    assert json.loads((ctx.tree / "pyrightconfig.json").read_text()) == {"include": ["."]}
    assert plan.command is not None and "--environment=" + str(tmp_path / "environment.json") in plan.command


def test_planning_an_index_writes_into_the_exported_tree_and_never_into_the_repository(tmp_path: Path):
    source = tmp_path / "source"
    source.mkdir()
    env = {"PATH": os.environ["PATH"], "GIT_CONFIG_GLOBAL": "/dev/null"}
    for args in (
        ["init", "-q", "-b", "main"],
        ["add", "m.py"],
        ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "c"],
    ):
        if args[0] == "add":
            (source / "m.py").write_text("a = 1\n")
        subprocess.run(["git", *args], cwd=source, env=env, check=True)
    sha = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=source, env=env, capture_output=True, text=True, check=True
    ).stdout.strip()
    mirror = source / ".git"
    tree = gitrepo.export_tree(mirror, sha, tmp_path / "trees" / sha)
    ctx = context(tmp_path, "python", name="trees/" + sha)

    runners.plan_python(ctx)

    assert (tree / "pyrightconfig.json").exists()
    listed = subprocess.run(
        ["git", "--git-dir", str(mirror), "ls-tree", "-r", "--name-only", sha],
        env=env,
        capture_output=True,
        text=True,
        check=True,
    )
    assert listed.stdout.split() == ["m.py"]


def test_per_version_gradle_files_are_dropped_past_the_budget_and_the_dependency_cache_stays(tmp_path: Path):
    for path in ("wrapper/dists/gradle-9.1-bin/x", "caches/9.1/y", "caches/modules-2/z", "jdks/j"):
        (tmp_path / path).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / path).write_bytes(b"0" * 100)

    runners.trim_gradle_home(tmp_path, budget=1000)
    assert (tmp_path / "wrapper/dists/gradle-9.1-bin/x").exists()

    runners.trim_gradle_home(tmp_path, budget=150)
    assert not (tmp_path / "wrapper/dists/gradle-9.1-bin").exists() and not (tmp_path / "caches/9.1").exists()
    assert (tmp_path / "caches/modules-2/z").exists() and (tmp_path / "jdks/j").exists()


@pytest.mark.skipif(shutil.which("go") is None, reason="needs the Go toolchain")
def test_go_fetches_modules_offline_of_the_repository_code_and_indexes_with_the_proxy_off(tmp_path: Path, monkeypatch):
    monkeypatch.setattr(runners, "CACHE", tmp_path / "cache")
    ctx = context(tmp_path, "go")
    ctx.tree.mkdir()
    (ctx.tree / "go.mod").write_text("module example.invalid/m\n\ngo 1.21\n")
    (ctx.tree / "m.go").write_text("package m\n\nfunc F() {}\n")

    plan = runners.plan_go(ctx)

    assert plan.command is not None and plan.command[1] == "index" and "--module-version" in plan.command
    assert plan.env["GOPROXY"] == "off" and plan.env["CGO_ENABLED"] == "0" and plan.env["GOFLAGS"] == "-mod=readonly"
    assert not plan.runs_third_party_code
    broken = context(tmp_path, "go", name="broken")
    broken.tree.mkdir()
    (broken.tree / "go.mod").write_text("module example.invalid/b\n\ngo 1.21\n\nrequire example.invalid/missing v1.0.0\n")
    refused = runners.plan_go(broken)
    assert refused.command is None and refused.blocked.startswith("dependency fetch failed: go mod download")


def test_a_java_project_is_built_by_maven_in_the_maven_image_and_by_gradle_in_the_jdk_image_never_on_the_host(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    launcher = tmp_path / "scip-java"
    launcher.write_bytes(b"#!/bin/sh\n")
    monkeypatch.setattr(runners, "tool_path", lambda tool: launcher)
    monkeypatch.setattr(runners, "CACHE", tmp_path / "cache")
    monkeypatch.setattr(runners, "in_container", lambda: False)
    monkeypatch.setattr(runners.shutil, "which", lambda name: "/usr/bin/docker")
    plans = {}
    for name, files in (("maven", ["pom.xml"]), ("gradle", ["build.gradle.kts"]), ("both", ["pom.xml", "settings.gradle"])):
        ctx = context(tmp_path, "java", name=name)
        ctx.tree.mkdir()
        for file in files:
            (ctx.tree / file).write_text("")
        plans[name] = runners.plan_java(ctx)

    assert runners.MAVEN_IMAGE in plans["maven"].command and "--build-tool=maven" in plans["maven"].command
    for name in ("gradle", "both"):
        assert runners.SANDBOX_IMAGE in plans[name].command and "--build-tool=gradle" in plans[name].command
    assert all(plan.command[:2] == ["/usr/bin/docker", "run"] and not plan.runs_third_party_code for plan in plans.values())


@pytest.mark.skipif(shutil.which("go") is None, reason="needs the Go toolchain")
def test_a_go_module_with_no_requirement_has_nothing_to_download_and_is_not_a_failed_fetch(tmp_path: Path, monkeypatch):
    monkeypatch.setattr(runners, "CACHE", tmp_path / "cache")
    ctx = context(tmp_path, "go", name="bare")
    ctx.tree.mkdir()
    (ctx.tree / "go.mod").write_text("module example.invalid/bare\n\ngo 1.21\n")
    (ctx.tree / "m.go").write_text("package m\n")

    assert runners.plan_go(ctx).command is not None


def test_go_files_in_directories_the_go_tool_ignores_are_not_present_code_files(tmp_path: Path):
    from indexing import present_code_files

    for path in ("a.go", "pkg/b.go", "_examples/main.go", "pkg/_gen/c.go", "testdata/d.go", ".hidden/e.go", "pkg/_x.go"):
        (tmp_path / path).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / path).write_text("package a\n")

    assert present_code_files(tmp_path, "go") == {"a.go", "pkg/b.go", "pkg/_x.go"}


def test_a_failed_indexer_leaves_its_output_beside_the_slot_not_only_the_last_400_characters(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    corpus = load_corpus()
    repo = next(r for r in corpus.repos if r.language == "go")
    script = "echo first-line >&2; i=0; while [ $i -lt 100 ]; do echo padding-$i; i=$((i+1)); done; echo last-line >&2; exit 3"
    plan = runners.Plan(["sh", "-c", script], {"PATH": os.environ["PATH"]})
    monkeypatch.setitem(runners.PLANNERS, "go", lambda ctx: plan)
    slot = tmp_path / "slot"

    failed = indexing._run_indexer(corpus, repo, "a" * 40, tmp_path, slot / "index.scip", tmp_path, {}, False)

    assert not failed.ok and failed.reason.startswith("indexer exited 3") and "first-line" not in failed.reason
    assert "first-line" in (slot / indexing.FAILURE_LOG).read_text()


def maven_and_gradle_plans(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, sandboxed: bool) -> dict[str, runners.Plan]:
    launcher = tmp_path / "scip-java"
    launcher.write_bytes(b"#!/bin/sh\n")
    monkeypatch.setattr(runners, "tool_path", lambda tool: launcher)
    monkeypatch.setattr(runners, "CACHE", tmp_path / "cache")
    monkeypatch.setattr(runners, "sandboxed", lambda: sandboxed)
    monkeypatch.setattr(runners.shutil, "which", lambda name: "/usr/bin/docker")
    plans = {}
    for name, file in (("maven", "pom.xml"), ("gradle", "build.gradle.kts")):
        ctx = context(tmp_path, "java", name=name)
        ctx.tree.mkdir()
        (ctx.tree / file).write_text("")
        plans[name] = runners.plan_java(ctx)
    return plans


@pytest.mark.parametrize("sandboxed", [False, True], ids=["container", "in place"])
def test_a_maven_index_build_compiles_the_tests_and_runs_no_test_and_no_docker_plugin(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, sandboxed: bool
):
    plans = maven_and_gradle_plans(tmp_path, monkeypatch, sandboxed)

    command = plans["maven"].command
    build = command[command.index("--") + 1 :]
    assert command[command.index("index") + 1].startswith("--build-tool=maven")
    assert build == [
        "--batch-mode",
        "clean",
        "verify",
        "-DskipTests",
        "-Dmaven.test.skip.exec=true",
        "-Ddocker.skip=true",
        "-Dspotless.check.skip=true",
        "-Dspotbugs.skip=true",
        "-Dgpg.skip=true",
        "-Dmaven.gitcommitid.skip=true",
        "-Dskip.npm=true",
        "-Dskip.installnodenpm=true",
        "-Dskip.yarn=true",
        "-Dskip.installnodeyarn=true",
        "-Dskip.pnpm=true",
        "-Dskip.installnodepnpm=true",
    ]
    assert not any(argument.startswith("-Dmaven.test.skip=") for argument in command)  # that one drops the test sources
    assert "--" not in plans["gradle"].command  # scip-java's own Gradle tasks compile every source set and run no test


JVM_FAILURES = Path(__file__).parent / "fixtures"


@pytest.mark.parametrize(
    ("log", "first"),
    [
        (
            "maven_test_compile_failure.log",
            "[ERROR] /work/src/test/java/org/jsoup/integration/SafelistExtensionTest.java:[36,26] error: "
            "isSafeAttribute(String,Element,Attribute) in OpenSafelist cannot override isSafeAttribute(String,Element,Attribute) in Safelist",
        ),
        (
            "gradle_toolchain_failure.log",
            "Could not determine the dependencies of task ':action-binding-generator:compileJava'.",
        ),
        (
            "gradle_init_script_failure.log",
            "Could not open cp_init generic class cache for initialization script "
            "'/tmp/scip-java2631621415897954966/init-script.gradle' (/gradle-home/caches/8.0.2/scripts/90nywrykl89ijznmqdejry25k).",
        ),
    ],
    ids=["maven", "gradle", "gradle build script"],
)
def test_a_failed_jvm_build_names_the_first_error_not_the_banner_at_the_end_of_its_output(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, log: str, first: str
):
    corpus = load_corpus()
    repo = next(r for r in corpus.repos if r.language == "java")
    plan = runners.Plan(["sh", "-c", 'cat "$0" >&2; exit 1', str(JVM_FAILURES / log)], {"PATH": os.environ["PATH"]})
    monkeypatch.setitem(runners.PLANNERS, "java", lambda ctx: plan)
    slot = tmp_path / "slot"

    failed = indexing._run_indexer(corpus, repo, "a" * 40, tmp_path, slot / "index.scip", tmp_path, {}, False)

    assert not failed.ok and failed.reason == f"indexer exited 1: {first}"
    assert (slot / indexing.FAILURE_LOG).read_text() == (JVM_FAILURES / log).read_text()  # the whole log stays


def test_a_kotlin_compiler_error_is_the_first_error_ahead_of_gradles_own_report():
    output = (
        "> Task :compileTestKotlin FAILED\n"
        "e: file:///work/src/test/kotlin/A.kt:3:1 Module was compiled with an incompatible version of Kotlin.\n"
        "\nFAILURE: Build failed with an exception.\n\n* What went wrong:\nExecution failed for task ':compileTestKotlin'.\n"
    )

    assert indexing.first_error(output).startswith("e: file:///work/src/test/kotlin/A.kt:3:1 Module was compiled")
    assert indexing.first_error("nothing here blames anything\n") == ""


def jdk_home(root: Path, version: str) -> Path:
    home = root / f"jdk-{version}"
    home.mkdir(parents=True)
    (home / "release").write_text(f'IMPLEMENTOR="Eclipse Adoptium"\nJAVA_VERSION="{version}.0.1"\n')
    return home


@pytest.mark.parametrize(
    ("wrapper", "runs_on_17"),
    [
        ("gradle-7.5.1-bin.zip", True),
        ("gradle-8.1.1-bin.zip", True),
        ("gradle-8.4-bin.zip", True),
        ("gradle-8.5-bin.zip", False),
        ("gradle-8.14.3-bin.zip", False),
        ("gradle-9.1-bin.zip", False),
        (None, False),
    ],
)
def test_a_gradle_that_cannot_read_jdk_21_runs_on_the_machines_jdk_17(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, wrapper: str | None, runs_on_17: bool
):
    homes = [jdk_home(tmp_path, version) for version in ("8", "11", "17", "21")]
    monkeypatch.setenv(runners.JDK_HOMES_VARIABLE, os.pathsep.join(str(home) for home in homes))
    tree = tmp_path / "tree"
    (tree / "gradle" / "wrapper").mkdir(parents=True)
    if wrapper:
        (tree / "gradle" / "wrapper" / "gradle-wrapper.properties").write_text(
            f"distributionUrl=https\\://services.gradle.org/distributions/{wrapper}\n"
        )

    assert runners.gradle_java_home(tree) == (homes[2] if runs_on_17 else None)


def test_an_old_gradle_gets_jdk_17_as_its_java_home_in_the_build_container_and_in_place(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    home = jdk_home(tmp_path, "17")
    monkeypatch.setenv(runners.JDK_HOMES_VARIABLE, str(home))
    launcher = tmp_path / "scip-java"
    launcher.write_bytes(b"#!/bin/sh\n")
    monkeypatch.setattr(runners, "tool_path", lambda tool: launcher)
    monkeypatch.setattr(runners, "CACHE", tmp_path / "cache")
    monkeypatch.setattr(runners.shutil, "which", lambda name: "/usr/bin/docker")
    ctx = context(tmp_path, "kotlin", name="old")
    (ctx.tree / "gradle" / "wrapper").mkdir(parents=True)
    (ctx.tree / "gradle" / "wrapper" / "gradle-wrapper.properties").write_text("distributionUrl=gradle-8.0.2-bin.zip\n")

    monkeypatch.setattr(runners, "sandboxed", lambda: False)
    boxed = runners.plan_kotlin(ctx)
    monkeypatch.setattr(runners, "sandboxed", lambda: True)
    in_place = runners.plan_kotlin(ctx)

    assert f"JAVA_HOME={home}" in boxed.command
    assert in_place.env["JAVA_HOME"] == str(home)


def test_a_jdk_whose_trust_store_is_a_link_out_of_its_directory_gets_that_file_mounted_read_only(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    linked = jdk_home(tmp_path, "17")
    plain = jdk_home(tmp_path, "11")
    store = tmp_path / "etc" / "java" / "cacerts"
    store.parent.mkdir(parents=True)
    store.write_bytes(b"trust")
    (linked / "lib" / "security").mkdir(parents=True)
    (linked / "lib" / "security" / "cacerts").symlink_to(store)
    (plain / "lib" / "security").mkdir(parents=True)
    (plain / "lib" / "security" / "cacerts").write_bytes(b"own")
    monkeypatch.setenv(runners.JDK_HOMES_VARIABLE, os.pathsep.join(str(home) for home in (linked, plain)))

    assert runners.jdk_mounts() == [
        "-v", f"{linked}:{linked}:ro",
        "-v", f"{store}:{store}:ro",
        "-v", f"{plain}:{plain}:ro",
    ]  # fmt: skip


def test_a_dangling_trust_store_link_adds_no_mount(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    home = jdk_home(tmp_path, "17")
    (home / "lib" / "security").mkdir(parents=True)
    (home / "lib" / "security" / "cacerts").symlink_to(tmp_path / "absent")
    monkeypatch.setenv(runners.JDK_HOMES_VARIABLE, str(home))

    assert runners.jdk_mounts() == ["-v", f"{home}:{home}:ro"]


def test_every_gradle_build_loads_the_init_script_that_skips_the_kotlin_metadata_check(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    launcher = tmp_path / "scip-java"
    launcher.write_bytes(b"#!/bin/sh\n")
    monkeypatch.setattr(runners, "tool_path", lambda tool: launcher)
    monkeypatch.setattr(runners, "CACHE", tmp_path / "cache")
    monkeypatch.setattr(runners, "sandboxed", lambda: True)
    ctx = context(tmp_path, "kotlin", name="k")
    ctx.tree.mkdir()

    runners.plan_kotlin(ctx)

    script = tmp_path / "cache" / "gradle-home" / "init.d" / "oracle-kotlin.gradle"
    assert "-Xskip-metadata-version-check" in script.read_text()


def test_an_indexer_refused_with_429_is_run_again_after_a_wait_and_only_for_that(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    corpus = load_corpus()
    repo = next(r for r in corpus.repos if r.language == "java")
    marker = tmp_path / "refused-once"
    script = (
        'if [ -e "$0" ]; then touch "$1"; exit 0; fi; touch "$0"; '
        "echo \"Could not GET 'https://repo.maven.apache.org/x.pom'. Received status code 429 from server: Too Many Requests\" >&2; exit 1"
    )
    out = tmp_path / "slot" / "index.scip"
    out.parent.mkdir()
    plan = runners.Plan(["sh", "-c", script, str(marker), str(out)], {"PATH": os.environ["PATH"]})
    monkeypatch.setitem(runners.PLANNERS, "java", lambda ctx: plan)
    monkeypatch.setattr(indexing, "RATE_LIMIT_WAITS", (0, 0))
    monkeypatch.setattr(runners, "sandboxed", lambda: True)

    served = indexing._run_indexer(corpus, repo, "a" * 40, tmp_path, out, tmp_path, {}, False)

    assert served.ok and marker.exists()

    plain = runners.Plan(
        ["sh", "-c", 'echo x >> "$0"; echo broken >&2; exit 1', str(tmp_path / "runs")], {"PATH": os.environ["PATH"]}
    )
    monkeypatch.setitem(runners.PLANNERS, "java", lambda ctx: plain)
    failed = indexing._run_indexer(corpus, repo, "b" * 40, tmp_path, tmp_path / "slot2" / "index.scip", tmp_path, {}, False)

    assert not failed.ok and (tmp_path / "runs").read_text().count("x") == 1  # a failure that is not a refusal runs once


def fake_npm(tmp_path: Path, *, fails: str) -> tuple[dict[str, str], Path]:
    """An `npm` first on PATH that logs its arguments and fails unless `fails` is "never", or `fails` names a flag it needs."""
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    log = tmp_path / "npm.log"
    body = {
        "never": "exit 0",
        "always": 'echo "npm error EUNSUPPORTEDPROTOCOL patch:" >&2; exit 1',
        "peer": 'case "$*" in *--legacy-peer-deps*) exit 0;; esac; echo "npm error ERESOLVE" >&2; exit 1',
    }[fails]
    (bin_dir / "npm").write_text(f'#!/bin/sh\necho "$*" >> "{log}"\n{body}\n', encoding="utf-8")
    (bin_dir / "npm").chmod(0o755)
    env = scrubbed_env(tmp_path)
    return {**env, "PATH": f"{bin_dir}{os.pathsep}{env['PATH']}"}, log


def typescript_context(tmp_path: Path, env: dict[str, str]) -> runners.Context:
    ctx = context(tmp_path, "typescript")
    ctx.tree.mkdir()
    (ctx.tree / "package.json").write_text("{}")
    return dataclasses.replace(ctx, env=env)


def test_an_npm_install_that_conflicts_on_peers_is_run_again_with_legacy_peer_deps(tmp_path: Path):
    env, log = fake_npm(tmp_path, fails="peer")
    ctx = typescript_context(tmp_path, env)

    runners.plan_typescript(ctx)

    runs = log.read_text().splitlines()
    assert len(runs) == 2 and "--legacy-peer-deps" not in runs[0] and "--legacy-peer-deps" in runs[1]
    assert not (ctx.tree / runners.INSTALL_FAILURE).exists()


def test_an_npm_install_that_succeeds_runs_once_and_leaves_no_failure_note(tmp_path: Path):
    env, log = fake_npm(tmp_path, fails="never")
    ctx = typescript_context(tmp_path, env)

    runners.plan_typescript(ctx)

    assert len(log.read_text().splitlines()) == 1 and not (ctx.tree / runners.INSTALL_FAILURE).exists()


def test_an_npm_install_that_fails_twice_is_recorded_with_what_npm_said_and_the_index_still_runs(tmp_path: Path):
    env, log = fake_npm(tmp_path, fails="always")
    ctx = typescript_context(tmp_path, env)

    plan = runners.plan_typescript(ctx)

    note = (ctx.tree / runners.INSTALL_FAILURE).read_text()
    assert "also with --legacy-peer-deps" in note and "EUNSUPPORTEDPROTOCOL" in note
    assert plan.command is not None and len(log.read_text().splitlines()) == 2


def repo_config(tmp_path: Path, extends) -> dict:
    (tmp_path / "tsconfig.json").write_text(json.dumps({"extends": extends, "compilerOptions": {"jsx": "react"}}))
    runners.cover_everything(tmp_path)
    return json.loads((tmp_path / runners.REPO_CONFIG).read_text())


def test_an_extends_naming_a_package_that_is_not_installed_is_dropped_from_the_repositorys_config(tmp_path: Path):
    kept = repo_config(tmp_path, "@4c/tsconfig/web")

    assert "extends" not in kept and kept["compilerOptions"] == {"jsx": "react"}


def test_an_extends_that_resolves_is_kept_whatever_form_it_has(tmp_path: Path):
    (tmp_path / "node_modules" / "@tsconfig" / "recommended").mkdir(parents=True)
    (tmp_path / "node_modules" / "@tsconfig" / "recommended" / "tsconfig.json").write_text("{}")
    (tmp_path / "node_modules" / "@chatie").mkdir()
    (tmp_path / "node_modules" / "@chatie" / "tsconfig.json").write_text("{}")
    (tmp_path / "base.json").write_text("{}")

    for found in ("@tsconfig/recommended", "@chatie/tsconfig", "./base", "./base.json"):
        assert repo_config(tmp_path, found)["extends"] == found
        (tmp_path / "tsconfig.json").unlink(missing_ok=True)
        (tmp_path / runners.REPO_CONFIG).rename(tmp_path / "tsconfig.json")


def test_an_extends_list_loses_only_the_entries_that_do_not_resolve(tmp_path: Path):
    (tmp_path / "base.json").write_text("{}")

    kept = repo_config(tmp_path, ["./base.json", "./missing.json", "@x/absent"])

    assert kept["extends"] == ["./base.json"]


def test_a_tsconfig_that_cannot_be_read_is_left_exactly_as_it_was(tmp_path: Path):
    unreadable = '{"extends": "@x/absent", /* a block comment */ "include": ["src"]}'
    (tmp_path / "tsconfig.json").write_text(unreadable)

    runners.cover_everything(tmp_path)

    assert (tmp_path / runners.REPO_CONFIG).read_text() == unreadable


def test_the_build_container_writes_as_the_runner_so_the_runner_can_delete_the_snapshot_afterwards(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    launcher = tmp_path / "scip-java"
    launcher.write_bytes(b"#!/bin/sh\n")
    monkeypatch.setattr(runners, "tool_path", lambda tool: launcher)
    monkeypatch.setattr(runners, "CACHE", tmp_path / "cache")
    monkeypatch.setattr(runners, "in_container", lambda: False)
    monkeypatch.setattr(runners.shutil, "which", lambda name: "/usr/bin/docker")
    ctx = context(tmp_path, "java", name="maven")
    ctx.tree.mkdir()
    (ctx.tree / "pom.xml").write_text("")

    command = runners.plan_java(ctx).command

    assert command is not None
    assert command[command.index("--user") + 1] == f"{os.getuid()}:{os.getgid()}"
    assert f"HOME={runners.CONTAINER_HOME}" in command and f"{runners.CONTAINER_HOME}:mode=1777" in command
    assert not any(arg.endswith("/root/.m2") for arg in command)
