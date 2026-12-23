//! The Dockerfile resolver on real git repositories: every Dockerfile case of the impact
//! and symbol corpus read by the callers it expects, and the shapes of the
//! model it states. The
//! expectations come from the case files and from reading each fixture; nothing
//! here runs diffctx to learn an answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_facts::facts::DefKey;
use diffctx_resolve::resolve::{Binding, DockerfileResolver, EvidenceKind, Relation, Resolution};
use resolve_corpus::{Lookup, Profile, Reading, evidence};

type Fixture = resolve_corpus::Fixture<DockerfileResolver>;

const PROFILE: Profile<DockerfileResolver> = Profile {
    lang: "dockerfile",
    min_cases: 16,
    min_green: 10,
    min_judged: 9,
    red: RED,
    open: DockerfileResolver::open,
    reading: Reading {
        typed: true,
        declared: false,
        overloads: false,
        qualified: false,
        lookup: Lookup::Dotted,
    },
};

fn snapshot(files: &[(&str, &str)]) -> Fixture {
    resolve_corpus::snapshot(&PROFILE, files)
}

impl Fixture {
    /// The imports and re-exports of a file, in source order.
    fn imports_of(&self, file: &str) -> Vec<&Binding> {
        self.head
            .bindings()
            .iter()
            .filter(|b| {
                b.file.as_str() == file
                    && matches!(b.relation, Relation::Imports | Relation::Reexports)
            })
            .collect()
    }
}

/// The cases the resolver cannot answer yet, each with the reason (held both ways by
/// `resolve_corpus::run`).
const RED: &[(&str, &str)] = &[(
    "impact/dockerfile/dockerfile_removed_arg_past_the_end_of_the_new_file_is_read_by_its_own_file_only",
    "the argument is gone from the new file, so the read that is left binds to nothing there; \
     the answer reads it against the base",
)];

#[test]
fn the_dockerfile_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

fn def_line(fx: &Fixture, key: &DefKey) -> u32 {
    fx.head
        .definitions()
        .iter()
        .find(|d| d.key == *key)
        .expect("a definition")
        .span
        .lines
        .0
}

/// The line of the definition a binding resolved to.
fn target_line(fx: &Fixture, file: &str, name: &str, line: u32) -> u32 {
    match &fx.at(file, name, line).resolution {
        Resolution::Resolved { target, .. } => def_line(fx, target),
        other => panic!("not resolved: {other:?}"),
    }
}

/// A stage is found by the name as written or by position among the stages
/// before; a name with another case is a candidate, a later stage's name an
/// unknown, a name no stage has an image's.
#[test]
fn a_stage_is_named_by_spelling_by_position_and_not_by_a_later_one() {
    let fx = snapshot(&[(
        "Dockerfile",
        "FROM alpine:3.20 AS build\nRUN echo hi\nFROM alpine:3.20 AS final\nCOPY --from=build /a /b\nCOPY --from=0 /a /c\nCOPY --from=Build /a /d\nCOPY --from=late /a /e\nCOPY --from=nginx:1.27 /a /f\nFROM alpine:3.20 AS late\n",
    )]);
    let f = "Dockerfile";
    assert_eq!(fx.lands_at(f, "build", 4), "Dockerfile::build");
    assert_eq!(fx.lands_at(f, "0", 5), "Dockerfile::build");
    assert_eq!(
        fx.lands_at(f, "Build", 6),
        "candidate(CaseFold) Dockerfile::build"
    );
    assert_eq!(fx.lands_at(f, "late", 7), "unresolved(NoBinding)");
    assert_eq!(fx.lands_at(f, "nginx:1.27", 8), "unresolved(External)");
    assert_eq!(fx.at(f, "build", 4).relation, Relation::Reads);
}

/// An `ENV` overrides an `ARG` of the name, a read before a definition ends is not
/// of it, a stage built `FROM` another has what that one ends with, and an `ARG`
/// before the first `FROM` is read by `FROM` lines.
#[test]
fn a_variable_is_the_last_env_else_the_last_arg_and_stages_inherit() {
    let fx = snapshot(&[(
        "Dockerfile",
        "ARG BASE=alpine:3.20\nFROM ${BASE} AS one\nARG A=1\nENV A=2 B=$A\nARG A=3\nRUN true\nFROM one AS two\nCOPY x /$A/$B\n",
    )]);
    let f = "Dockerfile";
    assert_eq!(fx.lands_at(f, "BASE", 2), "Dockerfile::BASE");
    assert_eq!(target_line(&fx, f, "A", 4), 3);
    assert_eq!(target_line(&fx, f, "A", 8), 4);
    assert_eq!(target_line(&fx, f, "B", 8), 4);
}

/// A source, a script run by the destination it was copied to and a bind mount
/// are places of the build context: the Dockerfile's directory, else the root.
#[test]
fn places_land_on_the_files_of_the_context() {
    let fx = snapshot(&[
        (
            "Dockerfile",
            "FROM a\nCOPY app.py /srv/\nCOPY missing.txt /m\nCOPY src /s\nCOPY *.md /d\nCOPY ../x /y\n",
        ),
        ("app.py", "print(1)\n"),
        ("src/main.py", "print(2)\n"),
        ("docker/Dockerfile", "FROM a\nCOPY app.py /srv/\n"),
        (
            "tool/Dockerfile",
            "FROM a\nCOPY run.sh /usr/local/bin/run.sh\nRUN /usr/local/bin/run.sh\nRUN --mount=type=bind,source=conf,target=/c true\n",
        ),
        ("tool/run.sh", "echo\n"),
        ("tool/conf/a.yaml", "a: 1\n"),
    ]);
    let lands = |file: &str| -> Vec<String> {
        fx.imports_of(file)
            .into_iter()
            .map(|b| fx.lands(b))
            .collect()
    };
    assert_eq!(
        lands("Dockerfile"),
        [
            "module app.py",
            "unresolved(MissingModule)",
            "unresolved(Opaque)",
            "unresolved(Opaque)",
            "unresolved(External)"
        ]
    );
    assert_eq!(lands("docker/Dockerfile"), ["module app.py"]);
    assert_eq!(
        evidence(fx.imports_of("docker/Dockerfile")[0]).0,
        EvidenceKind::AmbiguousModule
    );
    assert_eq!(
        lands("tool/Dockerfile"),
        [
            "module tool/run.sh",
            "module tool/run.sh",
            "unresolved(Opaque)"
        ]
    );
}
