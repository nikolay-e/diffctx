//! The C resolver on real git repositories: every C case of the impact
//! and symbol corpus read by the callers it expects, and the shapes of the
//! model it states. The
//! expectations come from the case files and from reading each fixture; nothing
//! here runs diffctx to learn an answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_resolve::resolve::{Binding, CResolver, Relation};
use resolve_corpus::{Lookup, Profile, Reading};

type Fixture = resolve_corpus::Fixture<CResolver>;

const PROFILE: Profile<CResolver> = Profile {
    lang: "c",
    min_cases: 23,
    min_green: 15,
    min_judged: 17,
    red: RED,
    open: CResolver::open,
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
    "impact/c/c_removed_field_read_in_the_middle_of_a_chain_is_not_absent",
    "the candidate is the removal side's: a read through a receiver nothing types is `UntypedRead` for the resolver, and decide() names the surviving read of a removed member's name as a possible use; no binding states it",
)];

#[test]
fn the_c_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

/// Every binding of `name` on a line, in the order the resolver gave them.
fn all_at(fx: &Fixture, file: &str, name: &str, line: u32) -> Vec<String> {
    fx.head
        .bindings()
        .iter()
        .filter(|b| {
            b.file.as_str() == file
                && b.name.as_str() == name
                && b.site.lines.0 == line
                && b.relation != Relation::Imports
        })
        .map(|b| fx.lands(b))
        .collect()
}

/// A quoted include is read beside the including file and then through the
/// roots, never a same-named header of another directory; an angle one that no
/// file answers is the library's; a quoted one that none answers is an unknown.
#[test]
fn includes_land_on_files_or_say_why_not() {
    let fx = snapshot(&[
        ("src/a.h", "int a(void);\n"),
        ("other/a.h", "int a(void);\n"),
        ("src/b.h", "int b(void);\n"),
        (
            "src/main.c",
            "#include \"a.h\"\n#include <stdio.h>\n#include \"gone.h\"\n#include \"./b.h\"\nint main(void)\n{\n    return a();\n}\n",
        ),
    ]);
    let imports: Vec<String> = fx
        .imports_of("src/main.c")
        .into_iter()
        .map(|b| fx.lands(b))
        .collect();
    assert_eq!(
        imports,
        [
            "module src/a.h",
            "unresolved(External)",
            "unresolved(MissingModule)",
            "module src/b.h"
        ]
    );
    assert_eq!(fx.lands_at("src/main.c", "a", 7), "src/a.h::a");
}

/// A call lands on the definition the linker finds, and a second binding on the
/// prototype the include shows; a `static` function of another file is neither.
#[test]
fn a_prototype_and_its_definition_are_both_bound() {
    let fx = snapshot(&[
        ("src/util.h", "int add(int a, int b);\n"),
        (
            "src/util.c",
            "#include \"util.h\"\n\nint add(int a, int b)\n{\n    return a + b;\n}\n",
        ),
        (
            "src/other.c",
            "static int add(int a, int b)\n{\n    return a - b;\n}\n",
        ),
        (
            "src/main.c",
            "#include \"util.h\"\n\nint main(void)\n{\n    return add(1, 2);\n}\n",
        ),
    ]);
    assert_eq!(
        all_at(&fx, "src/main.c", "add", 5),
        ["src/util.c::add", "src/util.h::add"]
    );
}

/// A `static` function stays in its file, a header's `static inline` one is
/// every includer's.
#[test]
fn static_reach_is_the_file_or_the_header_that_defines_it() {
    let fx = snapshot(&[
        (
            "inc/h.h",
            "static inline int sq(int x)\n{\n    return x * x;\n}\n",
        ),
        (
            "src/a.c",
            "#include \"../inc/h.h\"\n\nstatic int helper(int x)\n{\n    return sq(x);\n}\n\nint run_a(void)\n{\n    return helper(1);\n}\n",
        ),
        (
            "src/b.c",
            "static int helper(int x)\n{\n    return x;\n}\n\nint run_b(void)\n{\n    return helper(2);\n}\n",
        ),
    ]);
    assert_eq!(fx.lands_at("src/a.c", "sq", 5), "inc/h.h::sq");
    assert_eq!(fx.lands_at("src/a.c", "helper", 10), "src/a.c::helper");
    assert_eq!(fx.lands_at("src/b.c", "helper", 8), "src/b.c::helper");
}

/// A macro a project defines is a candidate, whatever else bears the name: the
/// function `CLAMP` of a file that is not included is not what the call expands to.
#[test]
fn a_macro_is_a_candidate_with_its_own_reason() {
    let fx = snapshot(&[
        ("src/m.h", "#define CLAMP(x) ((x) + 1)\n"),
        ("src/f.c", "int CLAMP(int v)\n{\n    return v;\n}\n"),
        (
            "src/use.c",
            "#include \"m.h\"\n\nint limit(int v)\n{\n    return CLAMP(v);\n}\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("src/use.c", "CLAMP", 5),
        "candidate(Macro) src/m.h::CLAMP"
    );
    assert_eq!(fx.at("src/use.c", "CLAMP", 5).relation, Relation::Calls);
}

/// Members are found through a local's type, a typedef, a global and a call's
/// result, never on another struct of the same member names; a use of a type
/// is a type use.
#[test]
fn members_are_typed_by_declarations() {
    let fx = snapshot(&[
        (
            "src/node.h",
            "struct node {\n    int value;\n    struct node *next;\n};\n\ntypedef struct node Node;\n\nextern Node head;\n\nNode *make(void);\n",
        ),
        (
            "src/other.h",
            "struct other {\n    int value;\n    struct other *next;\n};\n",
        ),
        (
            "src/walk.c",
            "#include \"node.h\"\n\nint walk(Node *n)\n{\n    int a = n->next->value;\n    int b = head.next->value;\n    int c = make()->value;\n    return a + b + c;\n}\n",
        ),
    ]);
    let f = "src/walk.c";
    assert_eq!(fx.lands_at(f, "value", 5), "src/node.h::node.value");
    assert_eq!(fx.lands_at(f, "next", 5), "src/node.h::node.next");
    assert_eq!(fx.lands_at(f, "value", 6), "src/node.h::node.value");
    assert_eq!(fx.lands_at(f, "next", 6), "src/node.h::node.next");
    assert_eq!(fx.lands_at(f, "value", 7), "src/node.h::node.value");
    assert_eq!(fx.at(f, "value", 5).relation, Relation::Reads);
    assert_eq!(fx.lands_at(f, "Node", 3), "src/node.h::Node");
    assert_eq!(fx.at(f, "Node", 3).relation, Relation::TypeUses);
}

/// A call through a member, a local or a global pointer is a candidate on the
/// functions whose address the project takes, not on one nothing takes; with
/// none taken it is an unknown.
#[test]
fn calls_through_pointers_are_candidates_on_address_taken_functions() {
    let ops = "struct ops {\n    int (*open)(int);\n};\n";
    let with_table = snapshot(&[
        ("src/ops.h", ops),
        (
            "src/ops.c",
            "#include \"ops.h\"\n\nstatic int do_open(int x)\n{\n    return x;\n}\n\nstatic int do_close(int x)\n{\n    return -x;\n}\n\nstruct ops table = { .open = do_open };\n\nint use(struct ops *o, int v)\n{\n    return o->open(v);\n}\n",
        ),
    ]);
    assert_eq!(
        with_table.lands_at("src/ops.c", "open", 17),
        "candidate(Dispatch) src/ops.c::do_open"
    );
    assert_eq!(
        with_table.lands_at("src/ops.c", "do_open", 13),
        "src/ops.c::do_open"
    );
    assert_eq!(
        with_table.at("src/ops.c", "do_open", 13).relation,
        Relation::PassesAsValue
    );
    let without = snapshot(&[
        ("src/ops.h", ops),
        (
            "src/ops.c",
            "#include \"ops.h\"\n\nint use(struct ops *o, int v)\n{\n    return o->open(v);\n}\n",
        ),
    ]);
    assert_eq!(
        without.lands_at("src/ops.c", "open", 5),
        "unresolved(NoCandidates)"
    );
}

/// The `-I` directories of a committed `compile_commands.json` tell which of two
/// headers of one name an angle include means.
#[test]
fn compile_commands_is_a_hint_for_the_include_roots() {
    let files = [
        ("a/api/x.h", "int xa(void);\n"),
        ("b/api/x.h", "int xb(void);\n"),
        (
            "src/m.c",
            "#include <x.h>\n\nint main(void)\n{\n    return 0;\n}\n",
        ),
    ];
    let without = snapshot(&files);
    let imports: Vec<String> = without
        .imports_of("src/m.c")
        .into_iter()
        .map(|b| without.lands(b))
        .collect();
    assert_eq!(imports, ["unresolved(Opaque)"]);
    let mut hinted: Vec<(&str, &str)> = files.to_vec();
    hinted.push((
        "build/compile_commands.json",
        "[{\"directory\": \"/ci\", \"command\": \"cc -I/home/u/proj/a/api -c src/m.c\", \"file\": \"src/m.c\"}]\n",
    ));
    let with = snapshot(&hinted);
    let imports: Vec<String> = with
        .imports_of("src/m.c")
        .into_iter()
        .map(|b| with.lands(b))
        .collect();
    assert_eq!(imports, ["module a/api/x.h"]);
}

/// An enumerator is a global read of the enum the file includes; a variable's
/// definition beats its `extern` declaration; a definition under `#if` makes a
/// call a candidate on both branches, never on a `static` of another file.
#[test]
fn enumerators_variables_and_conditional_definitions() {
    let fx = snapshot(&[
        (
            "src/e.h",
            "enum color { RED, GREEN };\n\nextern int level;\n",
        ),
        ("src/z.h", "enum shade { RED, BLUE };\n"),
        (
            "src/e.c",
            "#include \"e.h\"\n\nint level = 3;\n\nint pick(void)\n{\n    level = RED;\n    return level + GREEN;\n}\n",
        ),
    ]);
    let f = "src/e.c";
    assert_eq!(fx.lands_at(f, "RED", 7), "src/e.h::color.RED");
    assert_eq!(fx.at(f, "RED", 7).relation, Relation::Reads);
    assert_eq!(fx.lands_at(f, "level", 7), "src/e.c::level");
    assert_eq!(fx.at(f, "level", 7).relation, Relation::Writes);
    assert_eq!(fx.lands_at(f, "GREEN", 8), "src/e.h::color.GREEN");
    let conditional = snapshot(&[
        (
            "src/p.c",
            "#ifdef WIN\nint plat(void) { return 1; }\n#else\nint plat(void) { return 2; }\n#endif\n",
        ),
        ("src/s.c", "static int plat(void) { return 3; }\n"),
        (
            "src/m.c",
            "int plat(void);\n\nint main(void)\n{\n    return plat();\n}\n",
        ),
    ]);
    let plat = &all_at(&conditional, "src/m.c", "plat", 5)[0];
    assert!(plat.starts_with("candidate(Overloaded)"), "{plat}");
    assert_eq!(plat.matches("src/p.c::plat").count(), 2, "{plat}");
    assert!(!plat.contains("src/s.c"), "{plat}");
}
