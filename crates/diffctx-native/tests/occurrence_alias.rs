//! The alias closure and the value positions of occurrences (`occurrence::alias`),
//! on real sources read by the shipped extractors. Nothing runs diffctx.

mod snapshot_fixture;

use std::ops::Range;
use std::sync::Arc;

use diffctx_facts::facts::lang::c::CExtractor;
use diffctx_facts::facts::lang::go::GoExtractor;
use diffctx_facts::facts::lang::python::PythonExtractor;
use diffctx_facts::facts::lang::rust::RustExtractor;
use diffctx_facts::facts::lang::typescript::TypeScript;
use diffctx_facts::facts::{
    DefKind, Extractor, Fact, FactsCache, FileFacts, ModulePath, Name, ProjectId, Scope, UseKind,
    facts_of,
};
use diffctx_occurrence::tokens::occurrence::{
    Alias, AliasBound, AliasScope, Basis, Case, Entry, FileOutcomes, MAX_ALIAS_HOPS,
    MAX_ALIAS_NAMES, Outcome, Reason, ValuePlace, View, callee_of, close_aliases, outcomes, scan,
    value_use,
};
use diffctx_resolve::resolve::{
    Binding, CResolver, Definition, PythonResolver, Relation, SqlResolver,
};
use diffctx_snapshot::snapshot::{AnalysisContext, RangeSpec, RepoPath, RunBudget, Side, SideTag};
use snapshot_fixture::Repo;

type Found = Option<(Outcome, Basis)>;

fn read(extractor: &dyn Extractor, source: &str) -> FileFacts {
    FileFacts {
        path: RepoPath::new("src/sample").expect("a repository path"),
        project: ProjectId::default(),
        module: ModulePath::new("sample"),
        blob: Arc::new(extractor.extract(source.as_bytes(), &RunBudget::default())),
        outdated_grammar: false,
    }
}

fn python(source: &str) -> FileFacts {
    read(&PythonExtractor, source)
}

/// Whether the span is one the facts bind or write: a target, not a use.
fn is_declaration(file: &FileFacts, bytes: &Range<u32>) -> bool {
    file.blob.facts.iter().any(|fact| match fact {
        Fact::Definition(def) => def.name_span.bytes == *bytes,
        Fact::LocalBinding(local) => local.site.bytes == *bytes,
        Fact::Reference(write) => write.use_kind == UseKind::Write && write.site.bytes == *bytes,
        _ => false,
    })
}

/// The value use of each code occurrence of `name` that is not a declaration,
/// with its line.
fn uses(file: &FileFacts, source: &str, name: &str, kind: DefKind) -> Vec<(u32, Found)> {
    let found = scan(file, source.as_bytes(), &[name], Case::of(file.language()));
    found
        .code
        .iter()
        .filter(|at| !is_declaration(file, &at.bytes))
        .map(|at| {
            (
                at.line,
                value_use(file, source.as_bytes(), &at.bytes, kind, None),
            )
        })
        .collect()
}

fn alias(name: &str, scope: AliasScope, basis: Basis) -> Found {
    let alias = Alias {
        name: name.into(),
        scope,
        hops: 1,
    };
    Some((Outcome::Alias(alias), basis))
}

fn module() -> AliasScope {
    AliasScope::Declared(Scope::Module)
}

fn inside(file: &FileFacts, definition: &str) -> AliasScope {
    let def = file
        .defs()
        .find(|def| def.local.name.as_str() == definition)
        .expect("a definition of that name");
    AliasScope::Declared(Scope::Def(def.local.clone()))
}

fn leak(place: ValuePlace) -> Found {
    Some((Outcome::Leak(place), Basis::ValuePosition))
}

fn unplaced() -> Found {
    Some((Outcome::Candidate(Reason::Unexplained), Basis::Unproven))
}

const PLACES: &str = "def f():
    pass
g = f
h(f)
h(k=f)
obj.attr = f
def m():
    return f
    x = f
    y = [f]
    z = f()
class C:
    p = f
    def __init__(self):
        self.q = f
";

#[test]
fn each_value_position_the_python_facts_tell_is_named() {
    let file = python(PLACES);
    let found = uses(&file, PLACES, "f", DefKind::Function);
    let expected = vec![
        (3, alias("g", module(), Basis::Assignment)),
        (4, leak(ValuePlace::Argument)),
        (5, leak(ValuePlace::Argument)),
        (6, leak(ValuePlace::Store)),
        (8, unplaced()),
        (9, alias("x", inside(&file, "m"), Basis::Assignment)),
        (10, leak(ValuePlace::Element)),
        (11, None),
        (13, leak(ValuePlace::Store)),
        (15, leak(ValuePlace::Store)),
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_plain_read_hedges_a_callable_only() {
    let source = "X = 1\ndef m():\n    return X\n";
    let file = python(source);
    let read_of = |kind| uses(&file, source, "X", kind).remove(0).1;
    assert_eq!(read_of(DefKind::Constant), None);
    assert_eq!(read_of(DefKind::Function), unplaced());
}

#[test]
fn an_import_or_a_re_export_is_no_value_position() {
    let source = "from m import f\n";
    let file = python(source);
    let found = scan(&file, source.as_bytes(), &["f"], Case::Sensitive);
    let at = &found.code[0].bytes;
    let bytes = source.as_bytes();
    for relation in [Relation::Imports, Relation::Reexports, Relation::Overrides] {
        assert_eq!(
            value_use(&file, bytes, at, DefKind::Function, Some(relation)),
            None
        );
    }
    let unbound = value_use(&file, bytes, at, DefKind::Function, None);
    assert_eq!(unbound, unplaced(), "no reference, no relation");
}

#[test]
fn a_shape_the_bytes_do_not_prove_stays_unplaced() {
    for source in [
        "def f():\n    pass\na = b = f\n",
        "def f():\n    pass\ng: object = f\n",
        "def f():\n    pass\ng = f or h\n",
        "def f():\n    pass\ng, h = f, 1\n",
    ] {
        let file = python(source);
        let found = uses(&file, source, "f", DefKind::Function);
        assert_eq!(found, vec![(3, unplaced())], "{source}");
    }
}

#[test]
fn a_type_alias_names_its_target_in_the_declaring_scope() {
    let source = "export class F {}\nexport type G = F;\n";
    let file = read(&TypeScript, source);
    let found = uses(&file, source, "F", DefKind::Class);
    assert_eq!(found, vec![(2, alias("G", module(), Basis::TypeAlias))]);
}

#[test]
fn a_typescript_assignment_names_the_definition() {
    let source = "export function f() {}\nexport const g = f;\n";
    let file = read(&TypeScript, source);
    let found = uses(&file, source, "f", DefKind::Function);
    assert_eq!(found, vec![(2, alias("g", module(), Basis::Assignment))]);
}

#[test]
fn a_name_given_to_a_call_is_an_argument_where_the_family_says_so() {
    let go = "package p\n\nfunc F() {}\n\nfunc main() {\n\tApply(F)\n}\n";
    let rust = "fn f() {}\nfn main() {\n    run(f);\n}\n";
    let file = read(&GoExtractor, go);
    let found = uses(&file, go, "F", DefKind::Function);
    assert_eq!(found, vec![(6, leak(ValuePlace::Argument))]);
    let file = read(&RustExtractor, rust);
    let found = uses(&file, rust, "f", DefKind::Function);
    assert_eq!(found, vec![(3, leak(ValuePlace::Argument))]);
}

/// The step of the closure is the scan of one name and the reading of its
/// occurrences.
fn closure_of(source: &str) -> (Vec<Alias>, Option<AliasBound>) {
    let file = python(source);
    close_aliases(&[Name::from("f")], |name, _scope| {
        let bytes = source.as_bytes();
        let found = scan(&file, bytes, &[name.as_str()], Case::Sensitive);
        found
            .code
            .iter()
            .filter(|at| !is_declaration(&file, &at.bytes))
            .filter_map(
                |at| match value_use(&file, bytes, &at.bytes, DefKind::Function, None) {
                    Some((Outcome::Alias(alias), _)) => Some(alias),
                    _ => None,
                },
            )
            .collect()
    })
}

fn chain(length: usize) -> String {
    let mut source = String::from("def f():\n    pass\ng1 = f\n");
    for hop in 2..=length {
        source.push_str(&format!("g{hop} = g{}\n", hop - 1));
    }
    source
}

fn fan(names: usize) -> String {
    let mut source = String::from("def f():\n    pass\n");
    for name in 0..names {
        source.push_str(&format!("a{name} = f\n"));
    }
    source
}

fn named(aliases: &[Alias]) -> Vec<(&str, usize)> {
    aliases
        .iter()
        .map(|alias| (alias.name.as_str(), alias.hops))
        .collect()
}

#[test]
fn a_chain_of_the_bound_hops_closes_and_one_more_is_partial() {
    let (aliases, bound) = closure_of(&chain(MAX_ALIAS_HOPS));
    assert_eq!(named(&aliases), vec![("g1", 1), ("g2", 2), ("g3", 3)]);
    assert_eq!(bound, None);
    let (aliases, bound) = closure_of(&chain(MAX_ALIAS_HOPS + 1));
    assert_eq!(aliases.len(), MAX_ALIAS_HOPS + 1);
    let past = MAX_ALIAS_HOPS + 1;
    assert_eq!(
        bound,
        Some(AliasBound {
            hops: past,
            names: past
        })
    );
}

#[test]
fn the_most_names_close_and_one_more_is_partial() {
    let (aliases, bound) = closure_of(&fan(MAX_ALIAS_NAMES));
    assert_eq!((aliases.len(), bound), (MAX_ALIAS_NAMES, None));
    let (_, bound) = closure_of(&fan(MAX_ALIAS_NAMES + 1));
    let names = MAX_ALIAS_NAMES + 1;
    assert_eq!(bound, Some(AliasBound { hops: 1, names }));
}

#[test]
fn the_closure_takes_each_step_in_name_order_and_ends_on_a_cycle() {
    let source = "def f():\n    pass\nb = f\na = f\nc = a\na = c\n";
    let (aliases, bound) = closure_of(source);
    assert_eq!(named(&aliases), vec![("a", 1), ("b", 1), ("c", 2)]);
    assert_eq!(bound, None, "a name met again is no new name");
}

/// The call `callee_of` names for the one `X` of `text`.
fn callee_at_x(text: &str) -> Option<Name> {
    let start = text.find('X').expect("a marker") as u32;
    callee_of(text.as_bytes(), &(start..start + 1))
}

#[test]
fn the_callee_of_an_argument_is_the_nearest_unclosed_call_past_the_groups_closed_between() {
    for text in [
        "run(a(b), X)",
        "run(a[0], X)",
        "run({ k: 1 }, X)",
        "run(a(b(c)), d[e], X)",
    ] {
        assert_eq!(callee_at_x(text), Some(Name::from("run")), "{text}");
    }
    assert_eq!(callee_at_x("run(a(X))"), Some(Name::from("a")));
    assert_eq!(callee_at_x("return (X)"), None, "a statement's own group");
}

#[test]
fn the_callee_is_found_where_the_call_opens_far_into_the_text() {
    let text = format!("{}\nrun(1, X)", "#".repeat(2100));
    assert_eq!(callee_at_x(&text), Some(Name::from("run")));
}

#[test]
fn a_function_read_before_a_bare_range_dot_is_a_hedged_read_not_a_receiver_of_a_member() {
    let source = "fn f() {}\nfn main() {\n    let r = f..10;\n}\n";
    let file = read(&RustExtractor, source);
    assert_eq!(
        uses(&file, source, "f", DefKind::Function),
        vec![(3, unplaced())]
    );
}

#[test]
fn an_enum_member_initialized_with_a_function_is_no_assignment_of_a_name() {
    let source = "export function f() {}\nexport enum E {\n  A = f\n}\n";
    let file = read(&TypeScript, source);
    assert_eq!(
        uses(&file, source, "f", DefKind::Function),
        vec![(3, unplaced())]
    );
}

#[test]
fn a_constant_of_a_namespace_aliases_the_function_in_the_scope_of_that_namespace() {
    let source = "export function f() {}\nexport namespace N { export const g = f; }\n";
    let file = read(&TypeScript, source);
    assert_eq!(
        uses(&file, source, "f", DefKind::Function),
        vec![(2, alias("g", inside(&file, "N"), Basis::Assignment))]
    );
}

#[test]
fn a_shorthand_of_an_object_pattern_in_a_function_names_the_member_in_that_function() {
    let source = "export class S {\n  static f() {}\n}\nexport function run() {\n  const { f } = S;\n  return f();\n}\n";
    let file = read(&TypeScript, source);
    let found = scan(&file, source.as_bytes(), &["f"], Case::of(file.language()));
    let pattern = found
        .code
        .iter()
        .find(|at| at.line == 5)
        .expect("the shorthand");
    assert_eq!(
        value_use(
            &file,
            source.as_bytes(),
            &pattern.bytes,
            DefKind::Method,
            None
        ),
        alias("f", AliasScope::File(file.path.clone()), Basis::Assignment)
    );
}

#[test]
fn a_local_a_function_is_written_to_holds_it_in_its_own_file_only() {
    let source = "function f() {}\nexport function run(on) {\n  var g;\n  if (on) {\n    g = f;\n  }\n  return g;\n}\n";
    let file = read(&TypeScript, source);
    assert_eq!(
        uses(&file, source, "f", DefKind::Function),
        vec![(
            5,
            alias("g", AliasScope::File(file.path.clone()), Basis::Assignment)
        )]
    );
}

#[test]
fn a_write_to_an_undeclared_name_makes_a_global_that_keeps_its_scope() {
    let source = "function f() {}\nexport function run() {\n  g = f;\n}\n";
    let file = read(&TypeScript, source);
    assert_eq!(
        uses(&file, source, "f", DefKind::Function),
        vec![(3, alias("g", inside(&file, "run"), Basis::Assignment))]
    );
}

#[test]
fn a_local_a_namespace_body_declares_is_in_force_by_the_scope_of_that_namespace() {
    let source =
        "function h() {}\nnamespace N {\n  try {\n    h();\n  } catch (g) {\n    g = f;\n  }\n}\n";
    let file = read(&TypeScript, source);
    assert_eq!(
        uses(&file, source, "f", DefKind::Function),
        vec![(6, alias("g", inside(&file, "N"), Basis::Assignment))]
    );
}

#[test]
fn only_the_metadata_of_an_annotated_hands_a_function_back_as_a_value() {
    let source = "from typing import Annotated, List\n\ndef f():\n    pass\n\na: Annotated[int, f]\nb: Annotated[f, \"doc\"]\nc: List[int, f]\n";
    let file = python(source);
    assert_eq!(
        uses(&file, source, "f", DefKind::Function),
        vec![(6, leak(ValuePlace::Element)), (7, None), (8, None)]
    );
}

#[test]
fn a_comma_inside_a_group_before_an_annotated_element_makes_no_metadata() {
    let source = "from typing import Annotated, Dict\n\ndef f():\n    pass\n\na: Annotated[Dict[int, str] | f, \"doc\"]\n";
    let file = python(source);
    assert_eq!(uses(&file, source, "f", DefKind::Function), vec![(6, None)]);
}

#[test]
fn a_group_that_opens_before_the_name_ends_the_search_for_an_annotated_whatever_closes_after() {
    let source = "from typing import Annotated\n\ndef f():\n    pass\n\na: Annotated[int, \")\", (str, f)]\n";
    let file = python(source);
    assert_eq!(uses(&file, source, "f", DefKind::Function), vec![(6, None)]);
}

#[test]
fn a_local_the_name_of_which_is_shorter_than_its_site_holds_no_alias() {
    let held = |binding: &str| {
        let source = format!("fn f() {{}}\nfn run() {{\n    let {binding} = f;\n}}\n");
        let file = read(&RustExtractor, &source);
        let found = uses(&file, &source, "f", DefKind::Function);
        assert_eq!(found.len(), 1, "{found:?}");
        matches!(found[0].1, Some((Outcome::Alias(_), Basis::Assignment)))
    };
    assert!(held("g"), "a plain local holds the function it is assigned");
    assert!(
        !held("r#g"),
        "the site `r#g` is longer than the name `g`: it is not the target the gap is read from"
    );
}

#[test]
fn a_type_a_typedef_names_before_its_own_name_is_aliased_by_it() {
    let source = "struct Widget {\n    int n;\n};\ntypedef struct Widget Gadget;\n";
    let file = read(&CExtractor, source);
    assert_eq!(
        uses(&file, source, "Widget", DefKind::Struct),
        vec![(4, alias("Gadget", module(), Basis::TypeAlias))]
    );
}

#[test]
fn a_function_handed_to_a_call_is_an_argument_whatever_other_locals_the_file_binds() {
    let source = "function f() {}\nexport function run(h) {\n  var g;\n  h(f);\n  return g;\n}\n";
    let file = read(&TypeScript, source);
    assert_eq!(
        uses(&file, source, "f", DefKind::Function),
        vec![(4, leak(ValuePlace::Argument))]
    );
}

/// One repository read by the Python, C and SQL resolvers at once: a subject of one
/// language read in files of another, which no single-language world holds.
struct Mixed {
    _repo: Repo,
    files: Vec<FileFacts>,
    bindings: Vec<Binding>,
    definitions: Vec<Definition>,
    texts: Vec<(String, String)>,
}

fn mixed(files: &[(&str, &str)]) -> Mixed {
    let repo = Repo::init();
    for (path, text) in files {
        repo.write(path, text);
    }
    let head = repo.commit("snapshot");
    let ctx = AnalysisContext::new(
        repo.root.clone(),
        RangeSpec::At(Side::Tree(head)),
        RunBudget::default(),
    )
    .expect("an analysis context");
    let cache = FactsCache::disabled();
    let python = PythonResolver::open(&ctx, SideTag::Head, &cache).expect("the side resolves");
    let c = CResolver::open(&ctx, SideTag::Head, &cache).expect("the side resolves");
    let sql = SqlResolver::open(&ctx, SideTag::Head, &cache).expect("the side resolves");
    let mut bindings = python.bindings().to_vec();
    bindings.extend_from_slice(c.bindings());
    bindings.extend_from_slice(sql.bindings());
    let mut definitions = python.definitions().to_vec();
    definitions.extend_from_slice(c.definitions());
    definitions.extend_from_slice(sql.definitions());
    let files_read = files
        .iter()
        .map(|(path, _)| {
            let path = RepoPath::new(path).expect("a repository path");
            facts_of(&ctx, SideTag::Head, &cache, &path)
                .expect("the facts of a file")
                .expect("a source file")
        })
        .collect();
    Mixed {
        files: files_read,
        bindings,
        definitions,
        texts: files
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()))
            .collect(),
        _repo: repo,
    }
}

impl Mixed {
    fn outcomes(&self, subject: (&str, &str), file: &str, name: &str) -> FileOutcomes {
        let subject = self
            .definitions
            .iter()
            .find(|def| def.file.as_str() == subject.0 && def.key.local.name.as_str() == subject.1)
            .expect("the subject is a definition of the snapshot");
        let facts = (self.files.iter())
            .find(|facts| facts.path.as_str() == file)
            .expect("the facts of a file of the snapshot");
        let text = &(self.texts.iter())
            .find(|(path, _)| path == file)
            .expect("a file of the snapshot")
            .1;
        let view = View::new(&self.files, &self.bindings, &self.definitions);
        outcomes(&view, facts, text.as_bytes(), subject, &[name])
    }
}

fn on(found: &FileOutcomes, line: u32) -> (&'static str, &'static str, Option<Relation>) {
    let here: Vec<&Entry> = (found.entries.iter())
        .filter(|entry| entry.occurrence.line == line)
        .collect();
    assert_eq!(here.len(), 1, "line {line}: {found:#?}");
    (
        here[0].outcome.as_str(),
        here[0].basis_str(),
        here[0].relation,
    )
}

const TOTAL_PY: &str = "def total(items):\n    return sum(items)\n";

#[test]
fn a_sql_definition_of_the_name_is_another_definition_to_a_subject_of_another_language() {
    let world = mixed(&[
        ("src/total.py", TOTAL_PY),
        (
            "db/V1__total.sql",
            "CREATE FUNCTION total() RETURNS integer LANGUAGE sql AS $$ SELECT 1 $$;\n",
        ),
        ("db/V2__use.sql", "SELECT total();\n"),
    ]);
    let found = world.outcomes(("src/total.py", "total"), "db/V2__use.sql", "total");
    assert_eq!(
        on(&found, 1),
        ("not_ours", "other_definition", Some(Relation::Calls)),
        "{found:#?}"
    );
}

#[test]
fn a_c_definition_and_its_prototype_are_other_definitions_to_a_subject_of_another_language() {
    let world = mixed(&[
        ("src/total.py", TOTAL_PY),
        ("src/total.h", "int total(void);\n"),
        (
            "src/total.c",
            "#include \"total.h\"\n\nint total(void) {\n    return 1;\n}\n",
        ),
        (
            "src/run.c",
            "#include \"total.h\"\n\nint run(void) {\n    return total();\n}\n",
        ),
    ]);
    let found = world.outcomes(("src/total.py", "total"), "src/run.c", "total");
    assert_eq!(
        on(&found, 4),
        ("not_ours", "other_definition", Some(Relation::Calls)),
        "{found:#?}"
    );
}
