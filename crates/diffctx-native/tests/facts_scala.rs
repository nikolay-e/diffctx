//! The Scala reader of imports, packages and supertypes, read through its public facts.

use diffctx_facts::parsers::scala::{ImportFact, facts};

fn imports_of(src: &str) -> Vec<ImportFact> {
    facts(src).expect("parses").imports
}

#[test]
fn imports_split_prefix_selectors_and_wildcards_like_the_reader_did() {
    let got = imports_of(
        "import repo.UserRepository\nimport com.foo._\nimport http.{Request, Response}\nimport a.b.{C => D, _}\nimport a.{B as C, D}\nimport Tables._\nimport a.b.Conf as Config\n",
    );
    let want = vec![
        ImportFact {
            prefix: "repo".into(),
            selectors: vec!["UserRepository".into()],
            renamed: vec![],
            wildcard: false,
        },
        ImportFact {
            prefix: "com.foo".into(),
            selectors: vec![],
            renamed: vec![],
            wildcard: true,
        },
        ImportFact {
            prefix: "http".into(),
            selectors: vec!["Request".into(), "Response".into()],
            renamed: vec![],
            wildcard: false,
        },
        ImportFact {
            prefix: "a.b".into(),
            selectors: vec!["C".into()],
            renamed: vec![("C".into(), "D".into())],
            wildcard: true,
        },
        ImportFact {
            prefix: "a".into(),
            selectors: vec!["B".into(), "D".into()],
            renamed: vec![("B".into(), "C".into())],
            wildcard: false,
        },
        ImportFact {
            prefix: "Tables".into(),
            selectors: vec![],
            renamed: vec![],
            wildcard: true,
        },
        ImportFact {
            prefix: "a.b".into(),
            selectors: vec!["Conf".into()],
            renamed: vec![("Conf".into(), "Config".into())],
            wildcard: false,
        },
    ];
    assert_eq!(got, want);
}

#[test]
fn a_rename_keeps_its_alias_in_both_spellings() {
    let got = imports_of("import a.b.{C => D, E}\nimport a.b.F as G\n");
    assert_eq!(got[0].selectors, vec!["C".to_string(), "E".to_string()]);
    assert_eq!(got[0].renamed, vec![("C".to_string(), "D".to_string())]);
    assert_eq!(got[1].selectors, vec!["F".to_string()]);
    assert_eq!(got[1].renamed, vec![("F".to_string(), "G".to_string())]);
}

#[test]
fn a_multiline_brace_import_and_packages_come_off_the_tree() {
    let f = facts("package com.acme\npackage service\n\nimport scala.collection.{\n  mutable,\n  immutable\n}\nimport a.B\n\npackage object strings { def slug = 1 }\nclass X extends Y[Int] with Z {}\n")
        .expect("parses");
    assert_eq!(f.package.as_deref(), Some("com.acme.service"));
    assert_eq!(
        f.imports[0].selectors,
        vec!["mutable".to_string(), "immutable".to_string()]
    );
    assert_eq!(f.imports[1].selectors, vec!["B".to_string()]);
    let mut inherits: Vec<&str> = f.inherits.iter().map(String::as_str).collect();
    inherits.sort_unstable();
    assert_eq!(inherits, vec!["Y", "Z"]);
}

#[test]
fn block_packages_stop_the_chain_and_comments_hold_no_imports() {
    let f =
        facts("package com.example\npackage util {\n  class A\n}\npackage data {\n  class B\n}\n")
            .expect("parses");
    assert_eq!(f.package.as_deref(), Some("com.example.util"));
    let f = facts("/*\nimport ghost.Gone\n*/\nimport real.Thing\n").expect("parses");
    assert_eq!(f.imports.len(), 1);
    assert_eq!(f.imports[0].prefix, "real");
}

#[test]
fn broken_text_yields_no_facts_so_the_reader_falls_back() {
    assert!(facts("import a.{\nclass X {").is_none());
}
