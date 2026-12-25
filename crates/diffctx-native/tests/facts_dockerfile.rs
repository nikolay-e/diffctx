//! The Dockerfile extractor, read through the facts it states.

use diffctx_facts::facts::lang::dockerfile::DockerfileExtractor;
use diffctx_facts::facts::{
    BlobFacts, Def, DefKind, Disambig, Extractor, Fact, LocalKey, Namespace, Receiver, Ref, Scope,
};
use diffctx_snapshot::snapshot::RunBudget;

fn docker(source: &str) -> BlobFacts {
    DockerfileExtractor.extract(source.as_bytes(), &RunBudget::default())
}

fn key(local: &LocalKey) -> String {
    let mut parts: Vec<&str> = local.container.iter().map(|n| n.as_str()).collect();
    parts.push(local.name.as_str());
    let mut text = parts.join(".");
    if let Some(Disambig::Overload(n)) = &local.disambig {
        text.push_str(&format!("#{n}"));
    }
    if matches!(local.ns, Namespace::Type) {
        text.push_str("@type");
    }
    text
}

fn def_named<'a>(facts: &'a BlobFacts, wanted: &str) -> &'a Def {
    facts
        .defs()
        .find(|def| key(&def.local) == wanted)
        .unwrap_or_else(|| {
            let all: Vec<String> = facts.defs().map(|d| key(&d.local)).collect();
            panic!("no definition {wanted} in {all:?}")
        })
}

fn scope(scope: &Scope) -> String {
    match scope {
        Scope::Module => "module".to_string(),
        Scope::Def(local) => key(local),
        Scope::Callback { .. } => "callback".to_string(),
    }
}

/// `kind [qualifier] in scope`, for the references to `name`.
fn uses(facts: &BlobFacts, name: &str) -> Vec<String> {
    facts
        .facts
        .iter()
        .filter_map(|fact| match fact {
            Fact::Reference(r) if r.name.as_str() == name => Some(r),
            _ => None,
        })
        .map(|r: &Ref| {
            assert!(matches!(r.receiver, Receiver::None));
            let qualifier: Vec<&str> = r.qualifier.iter().map(|n| n.as_str()).collect();
            format!(
                "{:?} [{}] in {}",
                r.use_kind,
                qualifier.join("."),
                scope(&r.enclosing)
            )
        })
        .collect()
}

fn mentions(facts: &BlobFacts) -> Vec<(String, u32)> {
    facts
        .facts
        .iter()
        .filter_map(|fact| match fact {
            Fact::PathMention(m) => Some((m.text.clone(), m.site.lines.0)),
            _ => None,
        })
        .collect()
}

const FILE: &str = "# syntax=docker/dockerfile:1
ARG BASE=alpine:3.20
FROM ${BASE} AS Build
ARG VERSION=1
ENV HOME=/app NAME=$VERSION
WORKDIR /app
COPY src/app.sh /usr/local/bin/app.sh
COPY . .
RUN /usr/local/bin/app.sh && ./extra.sh
RUN --mount=type=bind,source=conf,target=/c ls
FROM alpine:3.20
COPY --from=Build /app /out
COPY --from=0 /x /y
";

#[test]
fn stages_are_objects_named_as_written_or_by_position() {
    let facts = docker(FILE);
    let build = def_named(&facts, "Build@type");
    assert_eq!(build.kind, DefKind::Object);
    assert_eq!(build.signature.as_deref(), Some("FROM ${BASE}"));
    assert_eq!(build.span.lines, (3, 10));
    let second = def_named(&facts, "1@type");
    assert_eq!(second.span.lines, (11, 13));
    assert_eq!(second.signature.as_deref(), Some("FROM alpine:3.20"));
}

#[test]
fn arg_and_env_are_variables_of_their_stage() {
    let facts = docker(FILE);
    let sig = |wanted: &str| def_named(&facts, wanted).signature.clone().expect("sig");
    assert_eq!(def_named(&facts, "BASE").kind, DefKind::Variable);
    assert_eq!(sig("BASE"), "ARG BASE=alpine:3.20");
    assert_eq!(sig("Build.VERSION"), "ARG VERSION=1");
    assert_eq!(sig("Build.HOME"), "ENV HOME=/app");
    assert_eq!(sig("Build.NAME"), "ENV NAME=$VERSION");
}

#[test]
fn a_variable_is_read_where_docker_expands_it() {
    let facts = docker(FILE);
    assert_eq!(uses(&facts, "BASE"), ["Read [] in module"]);
    assert_eq!(uses(&facts, "VERSION"), ["Read [] in Build@type"]);
}

#[test]
fn a_stage_is_named_by_a_from_a_copy_or_a_mount() {
    let facts = docker(FILE);
    assert_eq!(uses(&facts, "Build"), ["Read [copy] in 1@type"]);
    assert_eq!(uses(&facts, "0"), ["Read [copy] in 1@type"]);
    let chained = docker("FROM alpine AS a\nFROM a AS b\nRUN --mount=from=a,target=/x true\n");
    assert_eq!(
        uses(&chained, "a"),
        ["Read [from] in b@type", "Read [copy] in b@type"]
    );
    // An untagged base may be an image as well: the resolver tells.
    assert_eq!(uses(&chained, "alpine"), ["Read [from] in a@type"]);
}

#[test]
fn places_are_sources_scripts_and_bind_mounts() {
    let facts = docker(FILE);
    assert_eq!(
        mentions(&facts),
        [
            ("src/app.sh".to_string(), 7),
            (".".to_string(), 8),
            ("src/app.sh".to_string(), 9),
            ("conf".to_string(), 10)
        ]
    );
    let none = docker(
        "FROM a\nCOPY kept.txt /k\nCOPY --from=a /x /y\nADD https://h/x.tgz /t\nCOPY <<EOF /f\nhi\nEOF\n",
    );
    assert_eq!(mentions(&none), [("kept.txt".to_string(), 2)]);
}

#[test]
fn an_edit_inside_a_stage_moves_its_hash_and_no_other_stage_s() {
    let before = docker("FROM a AS x\nRUN one\nFROM b AS y\nRUN two\n");
    let after = docker("FROM a AS x\nRUN uno\nFROM b AS y\nRUN two\n");
    assert_ne!(
        def_named(&before, "x@type").body_hash,
        def_named(&after, "x@type").body_hash
    );
    assert_eq!(
        def_named(&before, "y@type").body_hash,
        def_named(&after, "y@type").body_hash
    );
}

#[test]
fn onbuild_and_heredoc_bodies_are_not_read() {
    let facts = docker(
        "FROM a AS x\nCOPY kept.txt /k\nONBUILD COPY ./gone /g\nRUN <<EOF\ncp ./x /y\nEOF\n",
    );
    assert_eq!(mentions(&facts), [("kept.txt".to_string(), 2)]);
}

#[test]
fn a_variable_and_a_stage_read_are_sited_at_their_names_alone() {
    let source = "ARG V=1\nFROM a AS builder\nCOPY --from=builder /x /y\nRUN --mount=type=cache,from=builder,target=/c true\n";
    let facts = docker(source);
    let spelled = |span: &diffctx_facts::facts::Span| {
        &source[span.bytes.start as usize..span.bytes.end as usize]
    };
    assert_eq!(spelled(&def_named(&facts, "V").name_span), "V");
    let sites: Vec<&str> = facts
        .facts
        .iter()
        .filter_map(|fact| match fact {
            Fact::Reference(r) if r.name.as_str() == "builder" => Some(spelled(&r.site)),
            _ => None,
        })
        .collect();
    assert_eq!(sites, ["builder", "builder"]);
}

#[test]
fn an_escaped_dollar_reads_nothing_and_a_default_form_reads_its_name() {
    let facts = docker("FROM a\nENV X=\\$A Y=${V:-d} Z=${P}:$Q-c\n");
    assert_eq!(uses(&facts, "A"), [] as [std::string::String; 0]);
    for name in ["V", "P", "Q"] {
        assert_eq!(uses(&facts, name), ["Read [] in 0@type"], "{name}");
    }
}

mod parser {
    use diffctx_facts::facts::config::dockerfile::parse;

    #[test]
    fn instructions_run_over_continuations_and_skip_comments_inside_them() {
        let parsed = parse("FROM alpine AS b\nRUN a \\\n  # note\n  && b\n# c\nCOPY x y\n");
        let keys: Vec<&str> = parsed
            .instructions
            .iter()
            .map(|i| i.keyword.as_str())
            .collect();
        assert_eq!(keys, ["FROM", "RUN", "COPY"]);
        let run = &parsed.instructions[1];
        assert_eq!(run.span.lines, (2, 4));
        let words: Vec<&str> = run.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(words, ["a", "&&", "b"]);
    }

    #[test]
    fn flags_and_the_json_form_are_read() {
        let parsed = parse("COPY --from=build --chown=1:1 [\"a b\", \"c\"]\n");
        let copy = &parsed.instructions[0];
        assert_eq!(copy.flag("from").map(|f| f.value.as_str()), Some("build"));
        assert_eq!(copy.flags.len(), 2);
        let words: Vec<&str> = copy.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(words, ["a b", "c"]);
    }

    #[test]
    fn a_heredoc_takes_its_body_unread() {
        let parsed = parse("RUN <<EOF\necho hi\nEOF\nFROM x\n");
        assert_eq!(parsed.instructions.len(), 2);
        assert!(parsed.instructions[0].heredoc);
        assert_eq!(parsed.instructions[0].span.lines, (1, 3));
    }

    #[test]
    fn a_named_escape_character_continues_lines() {
        let parsed = parse("# escape=`\nRUN a `\n b\n");
        assert_eq!(parsed.instructions.len(), 1);
        assert_eq!(parsed.instructions[0].words.len(), 2);
    }
}
