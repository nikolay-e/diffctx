//! The Go resolver on real git repositories: every Go case of the impact and
//! symbol corpus read by the callers it expects, and the shapes the old model
//! answered that the facts layer must keep. The expectations come from the case
//! files and from reading each fixture; nothing here runs diffctx to learn an
//! answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_resolve::resolve::{EvidenceKind, GoResolver, Relation};
use resolve_corpus::{Lookup, Profile, Reading, evidence};

type Fixture = resolve_corpus::Fixture<GoResolver>;

const PROFILE: Profile<GoResolver> = Profile {
    lang: "go",
    min_cases: 47,
    min_green: 31,
    min_judged: 32,
    red: RED,
    open: GoResolver::open,
    reading: Reading {
        typed: false,
        declared: false,
        overloads: false,
        qualified: false,
        lookup: Lookup::Path,
    },
};

fn snapshot(files: &[(&str, &str)]) -> Fixture {
    resolve_corpus::snapshot(&PROFILE, files)
}

/// The cases the resolver cannot answer yet, each with the reason (held both ways by
/// `resolve_corpus::run`).
const RED: &[(&str, &str)] = &[
    (
        "impact/go/go_removed_field_read_in_the_middle_of_a_chain_is_not_absent",
        "the candidate is the removal side's: a read through a receiver nothing types is `UntypedRead` for the resolver, and decide() names the surviving read of a removed member's name as a possible use; no binding states it",
    ),
    (
        "impact/go/go_method_moved_to_another_type_is_removed_from_the_first",
        "the caller of the removed `T.B` is the removal side's: the head holds no `T.B` for the resolver to bind `t.B()` to, decide() lists the use under the old place",
    ),
];

#[test]
fn the_go_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

const GO_MOD: &str = "module example.com/fx\n\ngo 1.22\n";

/// One module `example.com/fx` with `files` beside its `go.mod`.
fn module(files: &[(&str, &str)]) -> Fixture {
    let mut all: Vec<(&str, &str)> = vec![("go.mod", GO_MOD)];
    all.extend_from_slice(files);
    snapshot(&all)
}

/// The 1-based line of the first `needle` in `text`.
fn line(text: &str, needle: &str) -> u32 {
    let at = text
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` is not in the fixture"));
    text[..at].matches('\n').count() as u32 + 1
}

const PRICING: &str = "package pricing\n\nfunc Total(n int) int {\n\treturn helper(n)\n}\n\nfunc helper(n int) int {\n\treturn n\n}\n";
const PRICING_TEST: &str =
    "package pricing\n\nimport \"testing\"\n\nfunc TestTotal(t *testing.T) {\n\tTotal(1)\n}\n";
const LEGACY: &str = "package legacy\n\nfunc Total(n int) int {\n\treturn helper(n)\n}\n\nfunc helper(n int) int {\n\treturn -n\n}\n";
const ALIASED: &str = "package app\n\nimport p \"example.com/fx/pricing\"\n\nfunc A() int {\n\treturn p.Total(1)\n}\n";
const PLAIN: &str = "package app\n\nimport (\n\t\"fmt\"\n\t\"example.com/fx/pricing\"\n)\n\nfunc B() int {\n\tfmt.Println(\"x\")\n\treturn pricing.Total(2)\n}\n\nfunc C() int {\n\treturn missing.Total(3)\n}\n";

/// A name reaches a function through the package its import binds, by alias or
/// by the package's own name, and through its own package, test files
/// included, and never through the same-named functions of `legacy`, which nothing
/// here imports; an unknown qualifier and the standard library are not the
/// repository's.
#[test]
fn packages_are_reached_through_their_imports_and_their_directory() {
    let fx = module(&[
        ("pricing/pricing.go", PRICING),
        ("pricing/pricing_test.go", PRICING_TEST),
        ("legacy/legacy.go", LEGACY),
        ("app/aliased.go", ALIASED),
        ("app/plain.go", PLAIN),
    ]);
    let total = "pricing/pricing.go::Total";
    assert_eq!(
        fx.lands_at("app/aliased.go", "Total", line(ALIASED, "p.Total")),
        total
    );
    assert_eq!(
        fx.lands_at("app/plain.go", "Total", line(PLAIN, "pricing.Total")),
        total
    );
    assert_eq!(
        evidence(fx.at("app/plain.go", "Total", line(PLAIN, "pricing.Total"))).0,
        EvidenceKind::ModuleAttribute
    );
    assert_eq!(
        fx.lands_at("pricing/pricing.go", "helper", line(PRICING, "helper(n)")),
        "pricing/pricing.go::helper"
    );
    assert_eq!(
        fx.lands_at(
            "pricing/pricing_test.go",
            "Total",
            line(PRICING_TEST, "Total(1)")
        ),
        total
    );
    assert_eq!(
        fx.lands_at("app/plain.go", "Println", line(PLAIN, "fmt.Println")),
        "unresolved(External)"
    );
    assert_eq!(
        fx.lands_at("app/plain.go", "Total", line(PLAIN, "missing.Total")),
        "unresolved(NoBinding)"
    );
}

/// An import is a binding of its own: the package's first file, nothing for a
/// blank one.
#[test]
fn an_import_lands_on_its_package_and_a_blank_one_binds_nothing() {
    let blank = "package blank\n\nimport _ \"example.com/fx/pricing\"\n\nfunc F() int {\n\treturn g()\n}\n\nfunc g() int {\n\treturn 1\n}\n";
    let fx = module(&[
        ("pricing/pricing.go", PRICING),
        ("pricing/pricing_test.go", PRICING_TEST),
        ("app/aliased.go", ALIASED),
        ("blank/blank.go", blank),
    ]);
    let imports: Vec<String> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.file.as_str() == "app/aliased.go" && b.relation == Relation::Imports)
        .map(|b| format!("{} {}", b.name.as_str(), fx.lands(b)))
        .collect();
    assert_eq!(imports, ["p module pricing/pricing.go"]);
    assert!(
        !fx.head
            .bindings()
            .iter()
            .any(|b| b.file.as_str() == "blank/blank.go" && b.relation == Relation::Imports)
    );
    assert_eq!(
        fx.lands_at("blank/blank.go", "g", line(blank, "g()")),
        "blank/blank.go::g",
        "the blank file is read: only its import binds nothing"
    );
}

const CART: &str = "package cart\n\ntype Cart struct{ n int }\n\nfunc New() *Cart {\n\treturn &Cart{}\n}\n\nfunc (c *Cart) Add(k int) {\n\tc.n += k\n}\n\nfunc (c Cart) Count() int {\n\treturn c.n\n}\n";
const BOX: &str = "package box\n\ntype Box struct{ n int }\n\nfunc (b *Box) Add(k int) {\n\tb.n += k\n}\n\nfunc (b Box) Count() int {\n\treturn b.n\n}\n";
const FILL: &str = "package fill\n\nimport \"example.com/fx/cart\"\n\nfunc Fill(c *cart.Cart) {\n\tc.Add(1)\n\tx := cart.New()\n\tx.Add(2)\n\tcart.New().Count()\n\ty := stranger()\n\ty.Add(4)\n}\n";

/// A method is reached through the type the syntax states: a typed parameter,
/// what a called function declares it returns, directly or as a local; a value
/// nothing types is a candidate among the types the file can name, not on the
/// `Box` of a package it does not import. A field a method assigns is written,
/// and a literal instantiates its type.
#[test]
fn methods_are_reached_through_typed_receivers() {
    let fx = module(&[
        ("cart/cart.go", CART),
        ("box/box.go", BOX),
        ("fill/fill.go", FILL),
    ]);
    let add = "cart/cart.go::Cart.Add";
    let at = |needle: &str| line(FILL, needle);
    assert_eq!(fx.lands_at("fill/fill.go", "Add", at("c.Add(1)")), add);
    assert_eq!(
        evidence(fx.at("fill/fill.go", "Add", at("c.Add(1)"))).0,
        EvidenceKind::TypedReceiver
    );
    assert_eq!(fx.lands_at("fill/fill.go", "Add", at("x.Add(2)")), add);
    assert_eq!(
        evidence(fx.at("fill/fill.go", "Add", at("x.Add(2)"))).0,
        EvidenceKind::FactoryReturn
    );
    assert_eq!(
        fx.lands_at("fill/fill.go", "Count", at("cart.New().Count()")),
        "cart/cart.go::Cart.Count"
    );
    assert_eq!(
        fx.lands_at("fill/fill.go", "Add", at("y.Add(4)")),
        format!("candidate(UntypedReceiver) {add}")
    );
    let write = fx.at("cart/cart.go", "n", line(CART, "c.n += k"));
    assert_eq!(fx.lands(write), "cart/cart.go::Cart.n");
    assert_eq!(write.relation, Relation::Writes);
    let literal = fx.at("cart/cart.go", "Cart", line(CART, "&Cart{}"));
    assert_eq!(fx.lands(literal), "cart/cart.go::Cart");
    assert_eq!(literal.relation, Relation::Instantiates);
}

const SHAPES: &str = "package shapes\n\ntype Namer interface {\n\tName() string\n}\n\ntype Base struct{}\n\nfunc (Base) Name() string {\n\treturn \"b\"\n}\n\ntype Circle struct {\n\tBase\n\tr int\n}\n\ntype Other struct{}\n\nfunc (Other) Name() string {\n\treturn \"o\"\n}\n\nfunc (Other) Extra() {}\n\nfunc Show(c Circle, n Namer) string {\n\ta := c.Name()\n\tb := n.Name()\n\treturn a + b\n}\n";

/// An embedded struct's methods are promoted and resolved; a call through an
/// interface is every type's method that has all the interface's, as
/// candidates, and never a resolution.
#[test]
fn promotion_is_resolved_and_an_interface_call_is_a_candidate() {
    let fx = module(&[("shapes/shapes.go", SHAPES)]);
    let promoted = fx.at("shapes/shapes.go", "Name", line(SHAPES, "a := c.Name()"));
    assert_eq!(fx.lands(promoted), "shapes/shapes.go::Base.Name");
    assert_eq!(evidence(promoted).0, EvidenceKind::Inherited);
    assert_eq!(
        fx.lands_at("shapes/shapes.go", "Name", line(SHAPES, "b := n.Name()")),
        "candidate(Dispatch) shapes/shapes.go::Base.Name, shapes/shapes.go::Namer.Name, \
         shapes/shapes.go::Other.Name"
    );
}

const BOTH: &str = "package shapes\n\ntype Both interface {\n\tName() string\n\tExtra()\n}\n\ntype Base struct{}\n\nfunc (Base) Name() string {\n\treturn \"b\"\n}\n\ntype Other struct{}\n\nfunc (Other) Name() string {\n\treturn \"o\"\n}\n\nfunc (Other) Extra() {}\n\nfunc ShowBoth(m Both) string {\n\treturn m.Name()\n}\n";

/// A call through an interface of two methods is a candidate only on the types
/// that have both: `Base` has `Name` and not `Extra`.
#[test]
fn an_interface_call_needs_every_method_of_the_interface() {
    let fx = module(&[("shapes/shapes.go", BOTH)]);
    let landed = fx.lands_at("shapes/shapes.go", "Name", line(BOTH, "m.Name()"));
    assert!(landed.starts_with("candidate(Dispatch)"), "{landed}");
    assert!(landed.contains("shapes/shapes.go::Other.Name"), "{landed}");
    assert!(!landed.contains("Base.Name"), "{landed}");
}

const SECRET: &str = "package secret\n\nfunc Key() string {\n\treturn \"k\"\n}\n";
const INSIDE: &str = "package use\n\nimport \"example.com/fx/lib/internal/secret\"\n\nfunc Get() string {\n\treturn secret.Key()\n}\n";
const OUTSIDE: &str = "package other\n\nimport \"example.com/fx/lib/internal/secret\"\n\nfunc Get() string {\n\treturn secret.Key()\n}\n";
const DOT: &str = "package dot\n\nfunc Helper() int {\n\treturn 1\n}\n";
const ELSEWHERE: &str = "package elsewhere\n\nfunc Helper() int {\n\treturn 2\n}\n";
const DOT_USER: &str =
    "package dotuser\n\nimport . \"example.com/fx/dot\"\n\nfunc F() int {\n\treturn Helper()\n}\n";

/// A package under `internal/` is imported from the tree its parent holds and
/// nowhere else; a dot import brings the exported names of that package, and no
/// other package's of the same name, in unqualified.
#[test]
fn internal_packages_and_dot_imports() {
    let fx = module(&[
        ("lib/internal/secret/secret.go", SECRET),
        ("lib/use/use.go", INSIDE),
        ("other/use.go", OUTSIDE),
        ("dot/dot.go", DOT),
        ("elsewhere/elsewhere.go", ELSEWHERE),
        ("dotuser/user.go", DOT_USER),
    ]);
    assert_eq!(
        fx.lands_at("lib/use/use.go", "Key", line(INSIDE, "secret.Key")),
        "lib/internal/secret/secret.go::Key"
    );
    assert_eq!(
        fx.lands_at("other/use.go", "Key", line(OUTSIDE, "secret.Key")),
        "unresolved(OutsideProject)"
    );
    let brought = fx.at("dotuser/user.go", "Helper", line(DOT_USER, "Helper()"));
    assert_eq!(fx.lands(brought), "dot/dot.go::Helper");
    assert_eq!(evidence(brought).0, EvidenceKind::StarImport);
    assert!(fx.head.is_public_package("dot/dot.go"));
    assert!(!fx.head.is_public_package("lib/internal/secret/secret.go"));
}

const CONFIG: &str = "package config\n\ntype Settings struct {\n\tPort int\n}\n\nvar Current = Settings{Port: 80}\n\nvar Typed Settings\n\nfunc Double(n int) int {\n\treturn n * 2\n}\n\nfunc Describe(s Settings) int {\n\treturn s.Port\n}\n\ntype Server struct {\n\tPort int\n}\n";
const USE: &str = "package use\n\nimport \"example.com/fx/config\"\n\nfunc Port() int {\n\treturn config.Typed.Port\n}\n\nfunc Apply() int {\n\treturn run(config.Double)\n}\n\nfunc run(f func(int) int) int {\n\treturn f(1)\n}\n";

/// A package variable is typed by its declaration, so its `Port` is `Settings`'s
/// and not that of the `Server` beside it; a key of a literal writes the field; a name handed to a call is a function passed by name; a name in a type
/// position is a type use.
#[test]
fn package_variables_keys_and_names_handed_on() {
    let fx = module(&[("config/config.go", CONFIG), ("use/use.go", USE)]);
    let read = fx.at("use/use.go", "Port", line(USE, "config.Typed.Port"));
    assert_eq!(fx.lands(read), "config/config.go::Settings.Port");
    assert_eq!(read.relation, Relation::Reads);
    let key = fx.at("config/config.go", "Port", line(CONFIG, "Port: 80"));
    assert_eq!(fx.lands(key), "config/config.go::Settings.Port");
    assert_eq!(key.relation, Relation::Writes);
    let handed = fx.at("use/use.go", "Double", line(USE, "config.Double"));
    assert_eq!(fx.lands(handed), "config/config.go::Double");
    assert_eq!(handed.relation, Relation::PassesAsValue);
    let typed = fx.at(
        "config/config.go",
        "Settings",
        line(CONFIG, "Describe(s Settings)"),
    );
    assert_eq!(fx.lands(typed), "config/config.go::Settings");
    assert_eq!(typed.relation, Relation::TypeUses);
}

/// A module the importer does not declare a dependency on is not reached; one it
/// does, by `require` or a local `replace`, is.
#[test]
fn another_module_is_reached_only_through_a_declared_dependency() {
    let cart = "package cart\n\nfunc Total() int {\n\treturn 1\n}\n";
    let tools =
        "package main\n\nimport \"example.com/fx/cart\"\n\nfunc main() {\n\t_ = cart.Total()\n}\n";
    let stray = "package stray\n\nimport \"example.com/fx/cart\"\n\nfunc Use() int {\n\treturn cart.Total()\n}\n";
    let fx = snapshot(&[
        ("go.mod", GO_MOD),
        ("cart/cart.go", cart),
        (
            "tools/go.mod",
            "module example.com/tools\n\ngo 1.22\n\nrequire example.com/fx v0.0.0\n\nreplace example.com/fx => ../\n",
        ),
        ("tools/main.go", tools),
        ("stray/go.mod", "module example.com/stray\n\ngo 1.22\n"),
        ("stray/use.go", stray),
    ]);
    assert_eq!(
        fx.lands_at("tools/main.go", "Total", line(tools, "cart.Total")),
        "cart/cart.go::Total"
    );
    assert_eq!(
        fx.lands_at("stray/use.go", "Total", line(stray, "cart.Total")),
        "unresolved(OutsideProject)"
    );
}
