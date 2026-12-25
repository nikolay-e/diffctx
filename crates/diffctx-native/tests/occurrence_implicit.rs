//! The implicit kinds of a definition, read off the facts the extractors state for
//! small sources: every kind has a seed, and a definition with no row stays empty.
//!
//! What today's facts cannot say, so no seed: a TypeScript test (no extractor emits
//! `EntryKind::Test` for it; a Python test is seeded by its `test_` name row), a
//! TypeScript operator, and an `Outside` kind of Python, TypeScript and Kotlin (no
//! such export exists there).

use std::ops::Range;
use std::sync::Arc;

use diffctx_facts::facts::lang::c::{CExtractor, CppExtractor};
use diffctx_facts::facts::lang::go::GoExtractor;
use diffctx_facts::facts::lang::java::JavaExtractor;
use diffctx_facts::facts::lang::kotlin::KotlinExtractor;
use diffctx_facts::facts::lang::php::PhpExtractor;
use diffctx_facts::facts::lang::python::PythonExtractor;
use diffctx_facts::facts::lang::rust::RustExtractor;
use diffctx_facts::facts::lang::shell::ShellExtractor;
use diffctx_facts::facts::lang::sql::SqlExtractor;
use diffctx_facts::facts::lang::terraform::TerraformExtractor;
use diffctx_facts::facts::lang::typescript::TypeScript;
use diffctx_facts::facts::{
    Extractor, Fact, FileFacts, Framework, LocalKind, ModulePath, Name, ProjectId, Span,
};
use diffctx_occurrence::tokens::occurrence::{
    Implicit, Known, account_local, entered, implicit_kinds,
};
use diffctx_snapshot::snapshot::{RepoPath, RunBudget};

fn kinds_in(
    path: &str,
    extractor: &dyn Extractor,
    source: &str,
    at: &str,
    known: Known,
) -> Vec<Implicit> {
    let file = FileFacts {
        path: RepoPath::new(path).expect("a repository path"),
        project: ProjectId::default(),
        module: ModulePath::new("sample"),
        blob: Arc::new(extractor.extract(source.as_bytes(), &RunBudget::default())),
        outdated_grammar: false,
    };
    let def = file
        .defs()
        .find(|d| {
            let mut parts: Vec<&str> = d.local.container.iter().map(|n| n.as_str()).collect();
            parts.push(d.local.name.as_str());
            parts.join(".") == at
        })
        .unwrap_or_else(|| panic!("no definition {at}"));
    implicit_kinds(&file, def, known)
}

fn kinds_with(extractor: &dyn Extractor, source: &str, at: &str, known: Known) -> Vec<Implicit> {
    kinds_in("src/sample", extractor, source, at, known)
}

fn kinds(extractor: &dyn Extractor, source: &str, at: &str) -> Vec<Implicit> {
    kinds_with(extractor, source, at, Known::default())
}

const PYTEST_FIXTURE: &str = "from pytest import fixture\n\n\n@fixture\ndef client():\n    pass\n";
const SPRING_ROUTE: &str = "package p\n\nimport org.springframework.web.bind.annotation.GetMapping\n\nclass C {\n    @GetMapping(\"/x\")\n    fun list() {\n    }\n}\n";
const NEST_ROUTE: &str = "import { Controller, Get } from '@nestjs/common';\n\n@Controller('items')\nexport class Items {\n  @Get()\n  list() {\n    return [];\n  }\n}\n";
const RUST_ADD: &str = "struct P;\nimpl std::ops::Add for P {\n    type Output = P;\n    fn add(self, o: P) -> P {\n        o\n    }\n}\n";
const RUST_NEXT: &str = "struct P;\nimpl Iterator for P {\n    type Item = u8;\n    fn next(&mut self) -> Option<u8> {\n        None\n    }\n}\n";

type Seed<'a> = (Implicit, &'a dyn Extractor, &'a str, &'a str);

fn seed<'a>(kind: Implicit, e: &'a dyn Extractor, source: &'a str, at: &'a str) -> Seed<'a> {
    (kind, e, source, at)
}

#[test]
fn every_kind_has_a_seed_and_each_seed_reports_its_kind() {
    let seeds = vec![
        seed(
            Implicit::Operator,
            &PythonExtractor,
            "class V:\n    def __add__(self, o):\n        return o\n",
            "V.__add__",
        ),
        seed(Implicit::Operator, &RustExtractor, RUST_ADD, "P.add"),
        seed(
            Implicit::Operator,
            &KotlinExtractor,
            "class V {\n    operator fun plus(o: V): V = o\n}\n",
            "V.plus",
        ),
        seed(
            Implicit::Operator,
            &PhpExtractor,
            "<?php\nclass A {\n    public function __get($n) {}\n}\n",
            "A.__get",
        ),
        seed(
            Implicit::Protocol,
            &PythonExtractor,
            "class V:\n    def __iter__(self):\n        return self\n",
            "V.__iter__",
        ),
        seed(
            Implicit::Protocol,
            &TypeScript,
            "class A {\n  toString() {\n    return 'a';\n  }\n}\n",
            "A.toString",
        ),
        seed(Implicit::Protocol, &RustExtractor, RUST_NEXT, "P.next"),
        seed(
            Implicit::Protocol,
            &KotlinExtractor,
            "class V {\n    override fun toString(): String = \"\"\n}\n",
            "V.toString",
        ),
        seed(
            Implicit::Protocol,
            &JavaExtractor,
            "class A {\n    public String toString() {\n        return \"a\";\n    }\n}\n",
            "A.toString",
        ),
        seed(
            Implicit::Protocol,
            &GoExtractor,
            "package p\n\ntype T struct{}\n\nfunc (t T) String() string { return \"\" }\n",
            "T.String",
        ),
        seed(
            Implicit::Override,
            &PythonExtractor,
            "from typing import override\n\n\nclass B(A):\n    @override\n    def run(self):\n        pass\n",
            "B.run",
        ),
        seed(
            Implicit::Override,
            &TypeScript,
            "class A extends B {\n  override run() {}\n}\n",
            "A.run",
        ),
        seed(
            Implicit::Override,
            &RustExtractor,
            "trait T {\n    fn m(&self);\n}\nstruct S;\nimpl T for S {\n    fn m(&self) {}\n}\n",
            "S.m",
        ),
        seed(
            Implicit::Override,
            &KotlinExtractor,
            "class R : Runnable {\n    override fun run() {}\n}\n",
            "R.run",
        ),
        seed(
            Implicit::Override,
            &GoExtractor,
            "package p\n\ntype T struct{}\n\nfunc (t T) Close() error { return nil }\n",
            "T.Close",
        ),
        seed(Implicit::Entry, &PythonExtractor, PYTEST_FIXTURE, "client"),
        seed(Implicit::Entry, &TypeScript, NEST_ROUTE, "Items.list"),
        seed(Implicit::Entry, &RustExtractor, "fn main() {}\n", "main"),
        seed(Implicit::Entry, &KotlinExtractor, SPRING_ROUTE, "C.list"),
        seed(
            Implicit::Entry,
            &CExtractor,
            "__attribute__((constructor)) static void boot(void) {}\n",
            "boot",
        ),
        seed(
            Implicit::Test,
            &PythonExtractor,
            "def test_works():\n    pass\n",
            "test_works",
        ),
        seed(
            Implicit::Test,
            &KotlinExtractor,
            "class T {\n    @Test\n    fun works() {}\n}\n",
            "T.works",
        ),
        seed(
            Implicit::Outside,
            &RustExtractor,
            "#[no_mangle]\npub extern \"C\" fn exported() {}\n",
            "exported",
        ),
        seed(
            Implicit::Outside,
            &RustExtractor,
            "struct Acc;\n#[pymethods]\nimpl Acc {\n    pub fn add(&self) {}\n}\n",
            "Acc.add",
        ),
        seed(
            Implicit::Outside,
            &RustExtractor,
            "#[wasm_bindgen::prelude::wasm_bindgen]\npub fn exported() {}\n",
            "exported",
        ),
        seed(
            Implicit::Outside,
            &CExtractor,
            "int labelled(int x) __asm__(\"public_name\");\n",
            "labelled",
        ),
        seed(
            Implicit::Outside,
            &CppExtractor,
            "extern \"C\" int exported(int x) { return x; }\n",
            "exported",
        ),
        seed(
            Implicit::Outside,
            &ShellExtractor,
            "#!/bin/bash\necho hi\n",
            "<script>",
        ),
        seed(
            Implicit::Outside,
            &SqlExtractor,
            "CREATE FUNCTION audit() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n  RETURN NEW;\nEND;\n$$;\n",
            "audit",
        ),
    ];
    for kind in Implicit::ALL {
        let own: Vec<_> = seeds.iter().filter(|seed| seed.0 == kind).collect();
        assert!(!own.is_empty(), "no seed for {}", kind.as_str());
        for (_, extractor, source, at) in own {
            let found = kinds(*extractor, source, at);
            assert!(found.contains(&kind), "{at}: {kind:?} not in {found:?}");
        }
    }
}

#[test]
fn only_a_root_module_variable_and_output_are_set_from_outside() {
    let root = Known {
        root_module: true,
        ..Known::default()
    };
    for (source, at) in [
        ("variable \"n\" {\n  type = string\n}\n", "var.n"),
        ("output \"id\" {\n  value = 1\n}\n", "output.id"),
    ] {
        let kinds = |path, known| kinds_in(path, &TerraformExtractor, source, at, known);
        assert_eq!(
            kinds("main.tf", root),
            [Implicit::Outside],
            "{at} of the root"
        );
        // fj#193: a root module under a directory is a root all the same.
        assert_eq!(
            kinds("infra/prod/main.tf", root),
            [Implicit::Outside],
            "{at} of a root module in a directory"
        );
        assert!(
            kinds("modules/net/main.tf", Known::default()).is_empty(),
            "{at} of a module a call of the repository sources"
        );
    }
}

#[test]
fn a_definition_no_row_names_has_no_kind() {
    assert_eq!(
        kinds(&PythonExtractor, "def helper():\n    pass\n", "helper"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&TypeScript, "function helper() {}\n", "helper"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&RustExtractor, "fn helper() {}\n", "helper"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&KotlinExtractor, "fun helper() {}\n", "helper"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&GoExtractor, "package p\n\nfunc helper() {}\n", "helper"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(
            &TerraformExtractor,
            "module \"net\" {\n  source = \"./net\"\n}\n",
            "module.net"
        ),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(
            &SqlExtractor,
            "CREATE FUNCTION plain() RETURNS INTEGER LANGUAGE sql AS $$ SELECT 1 $$;\n",
            "plain"
        ),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&ShellExtractor, "#!/bin/bash\nbuild() {\n  :\n}\n", "build"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
}

#[test]
fn a_python_constructor_is_traced_by_its_instantiations_not_hedged() {
    let source = "class V:\n    def __init__(self):\n        pass\n\n    def __new__(cls):\n        return object.__new__(cls)\n\n    def __iter__(self):\n        return self\n";
    assert_eq!(
        kinds(&PythonExtractor, source, "V.__init__"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&PythonExtractor, source, "V.__new__"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&PythonExtractor, source, "V.__iter__"),
        [Implicit::Protocol]
    );
}

#[test]
fn a_script_is_run_from_outside_only_when_it_names_itself_a_program() {
    assert_eq!(
        kinds(&ShellExtractor, "#!/bin/sh\necho hi\n", "<script>"),
        [Implicit::Outside]
    );
    assert_eq!(
        kinds(&ShellExtractor, "echo hi\n", "<script>"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
}

#[test]
fn a_name_is_a_row_of_its_own_family_only() {
    assert_eq!(
        kinds(&RustExtractor, "fn __add__() {}\n", "__add__"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&RustExtractor, "fn toString() {}\n", "toString"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&PythonExtractor, "def toString():\n    pass\n", "toString"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
}

#[test]
fn a_trait_impl_marks_its_members_and_not_the_type() {
    assert_eq!(
        kinds(&RustExtractor, RUST_ADD, "P"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        kinds(&RustExtractor, RUST_ADD, "P.add"),
        [Implicit::Operator, Implicit::Override]
    );
}

#[test]
fn kinds_come_in_one_order_each_once() {
    let found = kinds(
        &KotlinExtractor,
        "class V {\n    override fun toString(): String = \"\"\n}\n",
        "V.toString",
    );
    assert_eq!(found, [Implicit::Protocol, Implicit::Override]);
    let known = Known {
        dispatched: true,
        consumed_outside: true,
        ..Known::default()
    };
    let found = kinds_with(&RustExtractor, RUST_NEXT, "P.next", known);
    assert_eq!(
        found,
        [Implicit::Protocol, Implicit::Override, Implicit::Outside]
    );
}

#[test]
fn what_decide_knows_is_taken_as_given() {
    let known = Known {
        dispatched: true,
        consumed_outside: false,
        ..Known::default()
    };
    let found = kinds_with(
        &PythonExtractor,
        "def helper():\n    pass\n",
        "helper",
        known,
    );
    assert_eq!(found, [Implicit::Override]);
}

const PY_TEST: &str = "def test_works():\n    pass\n";
const RUST_TEST: &str = "#[test]\nfn works() {}\n";

#[test]
fn a_test_of_a_test_file_is_entered_by_the_runner_the_answer_names() {
    let at = |path: &str| {
        kinds_in(
            path,
            &PythonExtractor,
            PY_TEST,
            "test_works",
            Known::default(),
        )
    };
    assert_eq!(
        at("tests/test_app.py"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    assert_eq!(
        at("app/test_app.py"),
        [] as [diffctx_occurrence::tokens::occurrence::Implicit; 0]
    );
    let rust = kinds_in(
        "crates/x/tests/it.rs",
        &RustExtractor,
        RUST_TEST,
        "works",
        Known::default(),
    );
    assert!(rust.is_empty(), "{rust:?}");
}

#[test]
fn a_rust_test_function_is_entered_by_the_runner_wherever_it_lives() {
    for path in ["src/lib.rs", "crates/x/src/hook.rs"] {
        let found = kinds_in(path, &RustExtractor, RUST_TEST, "works", Known::default());
        assert!(found.is_empty(), "{path}: {found:?}");
    }
}

#[test]
fn a_test_the_runner_is_not_known_to_enter_keeps_its_hedge() {
    let at = |path: &str| {
        kinds_in(
            path,
            &PythonExtractor,
            PY_TEST,
            "test_works",
            Known::default(),
        )
    };
    assert_eq!(at("app/helpers.py"), [Implicit::Test]);
    assert_eq!(at("src/sample"), [Implicit::Test]);
    let kotlin = kinds_in(
        "src/Main.kt",
        &KotlinExtractor,
        "class T {\n    @Test\n    fun works() {}\n}\n",
        "T.works",
        Known::default(),
    );
    assert_eq!(kotlin, [Implicit::Test]);
}

#[test]
fn another_kind_of_a_test_file_definition_keeps_its_hedge() {
    let found = kinds_in(
        "tests/test_app.py",
        &PythonExtractor,
        "class V:\n    def __iter__(self):\n        return self\n",
        "V.__iter__",
        Known::default(),
    );
    assert_eq!(found, [Implicit::Protocol]);
    let entered = Known {
        dispatched: true,
        consumed_outside: false,
        ..Known::default()
    };
    let found = kinds_in(
        "tests/test_app.py",
        &PythonExtractor,
        PY_TEST,
        "test_works",
        entered,
    );
    assert_eq!(found, [Implicit::Override]);
}

fn entered_by(extractor: &dyn Extractor, source: &str, at: &str, framework: bool) -> bool {
    let mut blob = extractor.extract(source.as_bytes(), &RunBudget::default());
    for fact in &mut blob.facts {
        if let Fact::EntryPoint(entry) = fact {
            entry.framework = framework.then(|| Framework {
                name: Name::new("harness"),
                verb: None,
                label: None,
            });
        }
    }
    let file = FileFacts {
        path: RepoPath::new("src/sample").expect("a repository path"),
        project: ProjectId::default(),
        module: ModulePath::new("sample"),
        blob: Arc::new(blob),
        outdated_grammar: false,
    };
    let def = file
        .defs()
        .find(|d| d.local.name.as_str() == at)
        .unwrap_or_else(|| panic!("no definition {at}"));
    entered(&file, def)
}

#[test]
fn a_test_is_run_by_its_runner_and_no_framework_entry_names_it_entered() {
    let test = "#[test]\nfn works() {}\n";
    assert!(!entered_by(&RustExtractor, test, "works", false));
    assert!(!entered_by(&RustExtractor, test, "works", true));
    let main = "fn main() {}\n";
    assert!(entered_by(&RustExtractor, main, "main", false));
    assert!(entered_by(&RustExtractor, main, "main", true));
}

#[test]
fn a_spelling_is_inside_a_local_body_from_its_first_byte() {
    let source = "def outer():\n    def helper():\n        return 1\n\n    return helper()\n";
    let blob = PythonExtractor.extract(source.as_bytes(), &RunBudget::default());
    let local = blob
        .facts
        .iter()
        .find_map(|fact| match fact {
            Fact::LocalBinding(local)
                if local.kind == LocalKind::Closure && local.name.as_str() == "helper" =>
            {
                Some(local.clone())
            }
            _ => None,
        })
        .expect("the nested function is a local of `outer`");
    let file = FileFacts {
        path: RepoPath::new("src/sample.py").expect("a repository path"),
        project: ProjectId::default(),
        module: ModulePath::new("sample"),
        blob: Arc::new(blob),
        outdated_grammar: false,
    };
    let last = source.rfind("helper").expect("the call") as u32;
    let end = source.len() as u32;
    let hedged = |body_start: u32, hidden: &[(Range<u32>, Span)]| {
        account_local(
            &file,
            source.as_bytes(),
            &local,
            &(body_start..end),
            &[],
            hidden,
            &[],
        )
        .iter()
        .any(|sealed| !sealed.hedges().is_empty())
    };
    assert!(
        hedged(last, &[]),
        "a spelling at the body's first byte is in it"
    );
    assert!(
        !hedged(last + 1, &[]),
        "a spelling before the body is another name"
    );
    let held = [(last..last + 6, local.site.clone())];
    assert!(
        !hedged(last, &held),
        "the spelling another local holds is that local's"
    );
}
