//! The C++ cases of the C-family resolver on real git repositories: every C++ case of the impact
//! and symbol corpus read by the callers it expects, and the shapes of the
//! model it states. The
//! expectations come from the case files and from reading each fixture; nothing
//! here runs diffctx to learn an answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_resolve::resolve::{CResolver, Relation};
use resolve_corpus::{Lookup, Profile, Reading};

type Fixture = resolve_corpus::Fixture<CResolver>;

const PROFILE: Profile<CResolver> = Profile {
    lang: "cpp",
    min_cases: 19,
    min_green: 14,
    min_judged: 16,
    red: RED,
    open: CResolver::open,
    reading: Reading {
        typed: true,
        declared: false,
        overloads: true,
        qualified: false,
        lookup: Lookup::Dotted,
    },
};

fn snapshot(files: &[(&str, &str)]) -> Fixture {
    resolve_corpus::snapshot(&PROFILE, files)
}

/// The cases the resolver cannot answer yet, each with the reason (held both ways by
/// `resolve_corpus::run`).
const RED: &[(&str, &str)] = &[(
    "impact/cpp/cpp_removed_field_read_in_the_middle_of_a_chain_is_not_absent",
    "the candidate is the removal side's: a read through a receiver nothing types is `UntypedRead` for the resolver, and decide() names the surviving read of a removed member's name as a possible use; no binding states it",
)];

#[test]
fn the_cpp_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

/// Every binding of `name` on a line, with its relation, in the resolver's order.
fn rel_at(fx: &Fixture, file: &str, name: &str, line: u32) -> Vec<(Relation, String)> {
    fx.head
        .bindings()
        .iter()
        .filter(|b| {
            b.file.as_str() == file
                && b.name.as_str() == name
                && b.site.lines.0 == line
                && b.relation != Relation::Imports
        })
        .map(|b| (b.relation, fx.lands(b)))
        .collect()
}

/// A name written with its namespace, one a `using` declaration brings and one
/// a directive brings land on the definition and on the declaration beside it,
/// never on a same-named function of another namespace.
#[test]
fn namespaces_and_using_bind_names() {
    let fx = snapshot(&[
        (
            "src/geo.hpp",
            "namespace geo {\nint dist(int a, int b);\n}\n",
        ),
        (
            "src/geo.cpp",
            "#include \"geo.hpp\"\n\nint geo::dist(int a, int b)\n{\n    return a - b;\n}\n",
        ),
        (
            "src/other.hpp",
            "namespace other {\nint dist(int a, int b) { return 0; }\n}\n",
        ),
        (
            "src/use.cpp",
            "#include \"geo.hpp\"\n\nint f()\n{\n    return geo::dist(1, 2);\n}\n\nnamespace app {\nusing geo::dist;\n\nint g()\n{\n    return dist(3, 4);\n}\n}\n",
        ),
    ]);
    let both = vec![
        (Relation::Calls, "src/geo.cpp::geo.dist".to_string()),
        (Relation::Calls, "src/geo.hpp::geo.dist".to_string()),
    ];
    assert_eq!(rel_at(&fx, "src/use.cpp", "dist", 5), both);
    assert_eq!(rel_at(&fx, "src/use.cpp", "dist", 13), both);
}

/// Members are found on the class, on the base a class lists, through the
/// implicit `this`; a virtual one reached through a base is also what overrides
/// it. A class outside the hierarchy that declares the same names is none of it.
#[test]
fn members_are_found_on_classes_and_bases_and_virtual_calls_are_candidates() {
    let fx = snapshot(&[
        (
            "src/a.hpp",
            "class Base {\npublic:\n    int id() const { return 1; }\n    virtual int run() { return 2; }\n};\n\nclass Derived : public Base {\npublic:\n    int run() override { return id() + helper(); }\n    int helper() { return 3; }\n};\n",
        ),
        (
            "src/c.hpp",
            "class Other {\npublic:\n    int id() const { return 5; }\n    virtual int run() { return 6; }\n    int helper() { return 7; }\n};\n",
        ),
        (
            "src/b.cpp",
            "#include \"a.hpp\"\n\nint go(Base *b)\n{\n    return b->run();\n}\n",
        ),
    ]);
    assert_eq!(fx.lands_at("src/a.hpp", "id", 9), "src/a.hpp::Base.id");
    assert_eq!(
        fx.lands_at("src/a.hpp", "helper", 9),
        "src/a.hpp::Derived.helper"
    );
    assert_eq!(
        fx.lands_at("src/b.cpp", "run", 5),
        "candidate(Dispatch) src/a.hpp::Base.run, src/a.hpp::Derived.run"
    );
}

/// Overloads are settled by the number of arguments where that settles them and
/// are candidates where it does not; an overload of another namespace is not
/// one of them, even where its count fits.
#[test]
fn overloads_are_settled_by_the_argument_count_or_are_candidates() {
    let fx = snapshot(&[
        (
            "src/o.cpp",
            "int f(int a) { return a; }\n\nint f(int a, int b = 2) { return a + b; }\n\nint x() { return f(1); }\n\nint y() { return f(1, 2); }\n\nint z() { return f(1, 2, 3); }\n",
        ),
        (
            "src/p.cpp",
            "namespace other {\nint f(int a, int b, int c) { return c; }\n}\n",
        ),
    ]);
    let both = "candidate(Overloaded) src/o.cpp::f, src/o.cpp::f";
    assert_eq!(fx.lands_at("src/o.cpp", "f", 5), both);
    assert_eq!(fx.lands_at("src/o.cpp", "f", 7), "src/o.cpp::f");
    assert_eq!(fx.lands_at("src/o.cpp", "f", 9), both);
}

/// An object declared by value and one made with `new` are instantiations of its
/// class; a member is found through either, and a class of the same name in
/// another namespace has neither.
#[test]
fn objects_are_instantiations_and_their_members_resolve() {
    let fx = snapshot(&[
        (
            "src/t.hpp",
            "namespace other {\nclass Shape {\npublic:\n    Shape(int n);\n    int sides() const { return 0; }\n};\n}\n",
        ),
        (
            "src/s.hpp",
            "class Shape {\npublic:\n    Shape(int n);\n    int sides() const { return n_; }\nprivate:\n    int n_;\n};\n",
        ),
        (
            "src/s.cpp",
            "#include \"s.hpp\"\n\nShape::Shape(int n) : n_(n) {}\n\nint make()\n{\n    Shape s(3);\n    Shape *p = new Shape(4);\n    return s.sides() + p->sides();\n}\n",
        ),
    ]);
    let class = "src/s.hpp::Shape".to_string();
    assert_eq!(
        rel_at(&fx, "src/s.cpp", "Shape", 7),
        vec![
            (Relation::TypeUses, class.clone()),
            (Relation::Instantiates, class.clone())
        ]
    );
    assert_eq!(
        rel_at(&fx, "src/s.cpp", "Shape", 8),
        vec![
            (Relation::TypeUses, class.clone()),
            (Relation::Instantiates, class)
        ]
    );
    let sides = (Relation::Calls, "src/s.hpp::Shape.sides".to_string());
    assert_eq!(
        rel_at(&fx, "src/s.cpp", "sides", 9),
        vec![sides.clone(), sides]
    );
}

/// A receiver typed by a name the resolver cannot follow (a namespace alias of
/// an alias) is no library type when the project defines that name: its member
/// is a candidate among the methods of that type; a same-named method of an
/// unrelated class is not.
#[test]
fn an_unfollowed_type_the_project_defines_is_no_library_receiver() {
    let fx = snapshot(&[
        (
            "src/mat.hpp",
            "class Mat {\npublic:\n    int dot(int k) const { return k; }\n};\n",
        ),
        (
            "src/vec.hpp",
            "namespace geo {\nclass Vec {\npublic:\n    int dot(const Vec& o) const { return 1; }\n};\n}\n",
        ),
        (
            "src/use.cpp",
            "#include \"vec.hpp\"\n\nnamespace g = geo;\nnamespace h = g;\nint run(const h::Vec& a) { return a.dot(a); }\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("src/use.cpp", "dot", 5),
        "candidate(UntypedReceiver) src/vec.hpp::geo.Vec.dot"
    );
}
