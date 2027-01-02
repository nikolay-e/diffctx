//! The Java resolver on real git repositories: every Java case of the impact
//! and symbol corpus read by the callers it expects, and the shapes of the
//! model it ports (#335, #424, #496, #531). The
//! expectations come from the case files and from reading each fixture; nothing
//! here runs diffctx to learn an answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_facts::facts::{DefKey, Disambig};
use diffctx_resolve::resolve::{Binding, EvidenceKind, JavaResolver, Relation, Resolution};
use resolve_corpus::{Lookup, Profile, Reading, evidence};

type Fixture = resolve_corpus::Fixture<JavaResolver>;

const PROFILE: Profile<JavaResolver> = Profile {
    lang: "java",
    min_cases: 94,
    min_green: 54,
    min_judged: 55,
    red: RED,
    open: JavaResolver::open,
    reading: Reading {
        typed: true,
        declared: true,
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
const RED: &[(&str, &str)] = &[
    (
        "symbol/java/java_getter_read_as_a_kotlin_property_before_a_member_has_its_caller",
        "no resolver capability is missing: the caller is a Kotlin file, which the Java list does \
         not bind, so only the full pipeline judges it",
    ),
    (
        "impact/java/fj611_a_new_record_reaches_the_switch_over_its_sealed_type",
        "fj#611: no resolver capability is missing: what walks a sealed type is stated by the answer \
         layer, not a binding, so only the full pipeline judges it",
    ),
    (
        "impact/java/fj268_a_deleted_controller_keeps_the_test_that_requests_its_route",
        "no resolver capability is missing: a client's request of a route is stated by the answer \
         layer (`request_rows`), not a binding, so only the full pipeline judges it",
    ),
    (
        "impact/java/java_removed_spring_handler_is_a_route_a_test_requests",
        "no resolver capability is missing: a client's request of a route is stated by the answer \
         layer (`request_rows`), not a binding, so only the full pipeline judges it",
    ),
    (
        "impact/java/gh724_constants_class_that_gained_a_constant_is_no_layout_edit",
        "gh#724: no resolver capability is missing: the resolver states the read of `Keys.USER`, \
         and the class-keyed decoy is withheld by impact, which folds the class row into the \
         added constant's, so only the full pipeline judges it",
    ),
    (
        "impact/java/gh732_constant_appended_to_a_constants_class_reaches_only_its_readers",
        "gh#732: no resolver capability is missing: the resolver states every read of a member of \
         the class, and the class-keyed decoys are withheld by impact, which lists the appended \
         constant's readers instead of the class's, so only the full pipeline judges them",
    ),
    (
        "impact/java/gh734_additive_dto_field_does_not_list_the_class_users",
        "gh#734: no resolver capability is missing: the resolver states every use of the class, \
         and the class-keyed decoys are withheld by impact, which does not list the users of a \
         class for an added field, so only the full pipeline judges them",
    ),
    (
        "impact/java/java_comment_inside_a_class_stays_layout_only",
        "no resolver capability is missing: the resolver states the read of `Keys.USER`, and the \
         class-keyed decoy is withheld by impact, which sets a comment-only edit aside as layout, \
         so only the full pipeline judges it",
    ),
];

#[test]
fn the_java_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

fn target(binding: &Binding) -> &DefKey {
    match &binding.resolution {
        Resolution::Resolved { target, .. } => target,
        other => panic!("not resolved: {other:?}"),
    }
}

/// An import binds the type it names; a type written, constructed or called
/// through is that type; a name no import or package gives is not guessed.
#[test]
fn imports_and_packages_bind_types_and_static_calls() {
    let fx = snapshot(&[
        (
            "a/Util.java",
            "package a;\n\npublic class Util {\n    public static String slug(String s) {\n        return s;\n    }\n}\n",
        ),
        (
            "b/App.java",
            "package b;\n\nimport a.Util;\n\npublic class App {\n    String go() {\n        return Util.slug(\"x\");\n    }\n\n    Util make() {\n        return new Util();\n    }\n}\n",
        ),
        (
            "c/Util.java",
            "package c;\n\npublic class Util {\n    public static String slug(String s) {\n        return s;\n    }\n}\n",
        ),
    ]);
    let f = "b/App.java";
    assert_eq!(fx.lands_at(f, "slug", 7), "a/Util.java::Util.slug");
    assert_eq!(fx.at(f, "slug", 7).relation, Relation::Calls);
    assert_eq!(fx.lands_at(f, "Util", 11), "a/Util.java::Util");
    assert_eq!(fx.at(f, "Util", 11).relation, Relation::Instantiates);
    assert_eq!(fx.lands_at(f, "Util", 10), "a/Util.java::Util");
    assert_eq!(fx.at(f, "Util", 10).relation, Relation::TypeUses);
    let imports: Vec<String> = fx.imports_of(f).into_iter().map(|b| fx.lands(b)).collect();
    assert_eq!(imports, ["a/Util.java::Util"]);
}

/// A static import brings a member in by its name, an on-demand static import
/// every static member of the type; an on-demand import of a package brings its
/// types.
#[test]
fn static_and_on_demand_imports_bring_members_and_types() {
    let fx = snapshot(&[
        (
            "a/Util.java",
            "package a;\n\npublic class Util {\n    public static String slug(String s) {\n        return s;\n    }\n\n    public static int twice(int x) {\n        return x * 2;\n    }\n}\n",
        ),
        (
            "a/Other.java",
            "package a;\n\npublic class Other {\n    public static String slug(String s) {\n        return s;\n    }\n\n    public static int twice(int x) {\n        return x * 3;\n    }\n}\n",
        ),
        (
            "b/Static.java",
            "package b;\n\nimport static a.Util.slug;\nimport static a.Util.*;\n\nclass Static {\n    String go() {\n        return slug(\"x\");\n    }\n\n    int more() {\n        return twice(2);\n    }\n}\n",
        ),
        (
            "app/Main.java",
            "package app;\n\nimport a.*;\n\nclass Main {\n    int run() {\n        return Util.twice(2);\n    }\n}\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("b/Static.java", "slug", 8),
        "a/Util.java::Util.slug"
    );
    assert_eq!(
        fx.lands_at("b/Static.java", "twice", 12),
        "a/Util.java::Util.twice"
    );
    assert_eq!(
        evidence(fx.at("b/Static.java", "twice", 12)).0,
        EvidenceKind::StarImport
    );
    assert_eq!(
        fx.lands_at("app/Main.java", "twice", 7),
        "a/Util.java::Util.twice"
    );
}

/// A receiver is typed by what is written: a parameter, a local, a field (by
/// name, through `this`), `var` and what it is initialised with; a method of a
/// base class is found through `extends`.
#[test]
fn receivers_are_typed_by_declarations_and_initialisers() {
    let fx = snapshot(&[(
        "t/Typing.java",
        "package t;\n\nclass Repo {\n    String find(int id) {\n        return \"r\";\n    }\n}\n\nclass Base {\n    int shared() {\n        return 1;\n    }\n}\n\nclass Child extends Base {\n    private final Repo repo = new Repo();\n\n    String use(Repo given) {\n        Repo local = new Repo();\n        var made = new Repo();\n        String a = given.find(1);\n        String b = local.find(2);\n        String c = made.find(3);\n        String d = repo.find(4);\n        String e = this.repo.find(5);\n        return a + b + c + d + e + shared();\n    }\n}\n\nclass Index {\n    String find(int id) {\n        return \"i\";\n    }\n}\n\nclass Stray {\n    int shared() {\n        return 2;\n    }\n}\n",
    )]);
    let f = "t/Typing.java";
    for line in [21, 22, 23, 24, 25] {
        assert_eq!(
            fx.lands_at(f, "find", line),
            "t/Typing.java::Repo.find",
            "line {line}"
        );
    }
    assert_eq!(
        evidence(fx.at(f, "find", 21)).0,
        EvidenceKind::TypedReceiver
    );
    assert_eq!(evidence(fx.at(f, "find", 23)).0, EvidenceKind::Constructed);
    assert_eq!(evidence(fx.at(f, "find", 25)).0, EvidenceKind::SelfReceiver);
    assert_eq!(fx.lands_at(f, "shared", 26), "t/Typing.java::Base.shared");
    assert_eq!(evidence(fx.at(f, "shared", 26)).0, EvidenceKind::Inherited);
}

/// Overloads the argument count settles are one definition; ones it does not
/// are a candidate each.
#[test]
fn overloads_are_settled_by_the_argument_count_or_candidates() {
    let fx = snapshot(&[(
        "o/Over.java",
        "package o;\n\nclass Over {\n    int add(int a) {\n        return a;\n    }\n\n    int add(int a, int b) {\n        return a + b;\n    }\n\n    void use() {\n        add(1);\n        add(1, 2);\n        add(1, 2, 3);\n    }\n}\n\nclass Other {\n    int add(int a) {\n        return a;\n    }\n}\n",
    )]);
    let f = "o/Over.java";
    assert_eq!(target(fx.at(f, "add", 13)).local.disambig, None);
    assert_eq!(
        target(fx.at(f, "add", 14)).local.disambig,
        Some(Disambig::Overload(1))
    );
    assert_eq!(
        fx.lands_at(f, "add", 15),
        "candidate(Overloaded) o/Over.java::Over.add, o/Over.java::Over.add"
    );
}

/// A call through a supertype may run in an implementation; through a type
/// nothing below it replaces, it is the member. A method that answers the member
/// by name and arity binds to it, with `@Override` or without.
#[test]
fn a_call_through_a_supertype_is_a_candidate_on_its_implementations() {
    let fx = snapshot(&[(
        "d/Disp.java",
        "package d;\n\ninterface Repo {\n    String find(int id);\n}\n\nclass Mem implements Repo {\n    @Override public String find(int id) {\n        return \"m\";\n    }\n}\n\nclass Sql implements Repo {\n    public String find(int id) {\n        return \"s\";\n    }\n}\n\nclass Use {\n    String through(Repo repo) {\n        return repo.find(1);\n    }\n\n    String direct(Sql sql) {\n        return sql.find(2);\n    }\n}\n\nclass Disk {\n    public String find(int id) {\n        return \"d\";\n    }\n}\n",
    )]);
    assert_eq!(
        fx.lands_at("d/Disp.java", "find", 21),
        "candidate(Declared) d/Disp.java::Mem.find, d/Disp.java::Repo.find, d/Disp.java::Sql.find"
    );
    assert_eq!(
        fx.lands_at("d/Disp.java", "find", 25),
        "d/Disp.java::Sql.find"
    );
    let overrides: Vec<&Binding> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.relation == Relation::Overrides)
        .collect();
    assert_eq!(overrides.len(), 2, "{overrides:#?}");
    assert!(
        overrides
            .iter()
            .all(|b| fx.lands(b) == "d/Disp.java::Repo.find")
    );
}

/// A call through a receiver nothing types is a candidate for the methods of
/// that name the file can hold a value of: a type of another package it does not
/// import is not one.
#[test]
fn untyped_receivers_are_candidates() {
    let fx = snapshot(&[
        (
            "u/Untyped.java",
            "package u;\n\nclass Box {\n    void open() {\n    }\n}\n\nclass Use {\n    void run(java.util.List<Object> items) {\n        items.forEach(x -> x.open());\n    }\n}\n",
        ),
        (
            "v/Door.java",
            "package v;\n\npublic class Door {\n    public void open() {\n    }\n}\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("u/Untyped.java", "open", 10),
        "candidate(UntypedReceiver) u/Untyped.java::Box.open"
    );
}

/// `private` stops at the file and a package-private member at its package.
#[test]
fn private_and_package_private_stop_where_java_stops_them() {
    let fx = snapshot(&[
        (
            "p/A.java",
            "package p;\n\npublic class A {\n    private int secret() {\n        return 1;\n    }\n\n    int pkg() {\n        return 2;\n    }\n}\n",
        ),
        (
            "q/B.java",
            "package q;\n\nimport p.A;\n\nclass B {\n    int go(A a) {\n        int x = a.pkg();\n        return a.secret() + x;\n    }\n}\n",
        ),
    ]);
    assert_eq!(fx.lands_at("q/B.java", "pkg", 7), "unresolved(NoMember)");
    assert_eq!(fx.lands_at("q/B.java", "secret", 8), "unresolved(NoMember)");
}

/// Kotlin reads Java as it reads its own: a static member is a member of the
/// type, a getter `isX()` is the property, `getX()` and `setX(v)` are the property
/// `x` read and written (a write is a use of the setter).
#[test]
fn kotlin_calls_java_statics_and_accessors() {
    let java = "package shop;\n\npublic class Pricing {\n    public static int total(int[] items) {\n        return items.length;\n    }\n\n    public boolean isActive() {\n        return true;\n    }\n\n    public String getName() {\n        return \"p\";\n    }\n\n    public void setName(String name) {\n    }\n}\n";
    let kotlin = "package shop\n\nfun charge(items: IntArray, p: Pricing): Int {\n    val t = Pricing.total(items)\n    val a = p.isActive\n    val n = p.name\n    p.name = \"x\"\n    return t\n}\n";
    let rival = java.replace("Pricing", "Billing").replace("\"p\"", "\"b\"");
    let fx = snapshot(&[
        ("src/main/java/shop/Pricing.java", java),
        ("src/main/java/shop/Billing.java", rival.as_str()),
        ("src/main/kotlin/shop/Checkout.kt", kotlin),
    ]);
    let (call, jv) = (
        "src/main/kotlin/shop/Checkout.kt",
        "src/main/java/shop/Pricing.java",
    );
    let expected = [
        ("total", 4, "Pricing.total"),
        ("isActive", 5, "Pricing.isActive"),
        ("name", 6, "Pricing.getName"),
        ("name", 7, "Pricing.setName"),
    ];
    for (name, line, lands) in expected {
        assert_eq!(
            fx.lands_at(call, name, line),
            format!("{jv}::{lands}"),
            "{name} at line {line}"
        );
    }
    assert_eq!(fx.at(call, "name", 7).relation, Relation::Writes);
}

/// A Kotlin import names a Java static through its type, as Java writes it, and
/// the name it brings into the file is the alias when it states one; a class of
/// the package with the same statics is not the one named.
#[test]
fn kotlin_imports_a_java_static_by_its_name_or_under_an_alias() {
    let java = "package shop;\n\npublic class Pricing {\n    public static int total(int[] items) {\n        return items.length;\n    }\n\n    public static int roundedTotal(int amount) {\n        return amount;\n    }\n}\n";
    let kotlin = "package app\n\nimport shop.Pricing.roundedTotal as rt\nimport shop.Pricing.total\n\nfun charge(items: IntArray): Int {\n    val t = total(items)\n    return rt(t)\n}\n";
    let rival = java.replace("Pricing", "Billing");
    let fx = snapshot(&[
        ("src/main/java/shop/Pricing.java", java),
        ("src/main/java/shop/Billing.java", rival.as_str()),
        ("src/main/kotlin/app/Checkout.kt", kotlin),
    ]);
    let (call, jv) = (
        "src/main/kotlin/app/Checkout.kt",
        "src/main/java/shop/Pricing.java",
    );
    assert_eq!(
        fx.lands_at(call, "total", 7),
        format!("{jv}::Pricing.total")
    );
    assert_eq!(
        fx.lands_at(call, "rt", 8),
        format!("{jv}::Pricing.roundedTotal")
    );
}

/// A Java definition used only by Kotlin is no unused one.
#[test]
fn a_java_definition_has_its_kotlin_callers() {
    let fx = snapshot(&[
        (
            "src/main/java/shop/Pricing.java",
            "package shop;\n\npublic class Pricing {\n    public static int total(int[] items) {\n        return items.length;\n    }\n}\n",
        ),
        (
            "src/main/java/shop/Billing.java",
            "package shop;\n\npublic class Billing {\n    public static int total(int[] items) {\n        return 0;\n    }\n}\n",
        ),
        (
            "src/main/kotlin/shop/Checkout.kt",
            "package shop\n\nfun charge(items: IntArray): Int = Pricing.total(items)\n",
        ),
    ]);
    let total_of = |file: &str| {
        fx.head
            .definitions()
            .iter()
            .find(|d| d.key.local.name.as_str() == "total" && d.file.as_str() == file)
            .expect("the Java definition")
    };
    let total = total_of("src/main/java/shop/Pricing.java");
    let callers: Vec<(String, Relation)> = fx
        .head
        .references_to(&total.key)
        .iter()
        .map(|b| (b.file.to_string(), b.relation))
        .collect();
    assert_eq!(
        callers,
        [(
            "src/main/kotlin/shop/Checkout.kt".to_string(),
            Relation::Calls
        )]
    );

    assert!(
        fx.head
            .references_to(&total_of("src/main/java/shop/Billing.java").key)
            .is_empty(),
        "the same static of another class has no Kotlin caller"
    );
}
