//! The Rust resolver on real git repositories: every Rust case of the impact and
//! symbol corpus read by the callers it expects, and the shapes the old model
//! answered that the facts layer must keep. The expectations come from the case
//! files and from reading each fixture; nothing here runs diffctx to learn an
//! answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_resolve::resolve::{EvidenceKind, Relation, RustResolver};
use resolve_corpus::{Lookup, Profile, Reading, evidence};

type Fixture = resolve_corpus::Fixture<RustResolver>;

const PROFILE: Profile<RustResolver> = Profile {
    lang: "rust",
    min_cases: 82,
    min_green: 59,
    min_judged: 67,
    red: RED,
    open: RustResolver::open,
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
        "impact/rust/rust_a_primitive_s_method_is_not_a_removed_module_s",
        "fj#566: a method of a primitive has no definition here, so the resolver binds it to \
         nothing; that nothing is no doubt about the removed module is the answer's rule",
    ),
    (
        "impact/rust/rust_a_dropped_reexport_names_the_file_that_uses_it",
        "fj#559: the caller is the removal side's: the base binds it through the export the change \
         withdrew, and the resolver reads the head, where the name reaches nothing",
    ),
    (
        "impact/rust/rust_a_dropped_glob_reexport_names_the_file_that_uses_a_name_of_it",
        "fj#559: the caller is the removal side's: the base binds it through the export the change \
         withdrew, and the resolver reads the head, where the name reaches nothing",
    ),
    (
        "impact/rust/rust_removed_field_read_in_the_middle_of_a_chain_is_not_absent",
        "the candidate is the removal side's: a read through a receiver nothing types is `UntypedRead` for the resolver, and decide() names the surviving read of a removed member's name as a possible use; no binding states it",
    ),
    (
        "impact/rust/rust_removed_private_duplicate_has_no_callers",
        "gh#519: the decoys are the base's own callers of the removed private `absorb`; the \
     resolver binds the base as the base is, `classify` calls it there, and which of the base's \
     callers still reach a definition at the head is the cell's stale-use rule (decide.rs)",
    ),
    (
        "impact/rust/rust_a_function_nested_in_an_inline_test_is_the_test_a_use_inside_it_belongs_to",
        "the resolver gives a call made in a fn nested in a test to the nested fn, where the case \
         names the enclosing test and denies the nested fn as a caller (Cell::function_at)",
    ),
    (
        "symbol/rust/rust_symbol_method_of_an_unrelated_trait_is_complete_beside_a_dyn_call",
        "the symbol answer names the impl methods only and lists no override of a trait \
         declaration; the resolver also binds each impl method to the declaration it overrides",
    ),
];

#[test]
fn the_rust_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

const MANIFEST: &str = "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

/// One package `fx` with `files` beside its manifest.
fn package(files: &[(&str, &str)]) -> Fixture {
    let mut all: Vec<(&str, &str)> = vec![("Cargo.toml", MANIFEST)];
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

fn imports_at(fx: &Fixture, file: &str, name: &str, line: u32) -> Vec<String> {
    fx.head
        .bindings()
        .iter()
        .filter(|b| {
            b.file.as_str() == file
                && b.name.as_str() == name
                && b.site.lines.0 == line
                && matches!(b.relation, Relation::Imports | Relation::Reexports)
        })
        .map(|b| format!("{} {}", b.relation.name(), fx.lands(b)))
        .collect()
}

const UTIL: &str =
    "pub fn helper() -> u32 {\n    1\n}\n\npub fn other() -> u32 {\n    helper()\n}\n";
const LEGACY: &str =
    "pub fn helper() -> u32 {\n    9\n}\n\npub fn other() -> u32 {\n    helper()\n}\n";
const APP: &str = "use crate::util::helper;\nuse crate::util as u;\n\npub fn a() -> u32 {\n    helper()\n}\n\npub fn b() -> u32 {\n    u::helper() + crate::util::other()\n}\n\npub fn c() -> u32 {\n    super::util::helper()\n}\n";

/// A name reaches an item through its `use`, a renamed module, `crate::`,
/// `super::` and the module around it, and not the same-named item of a module
/// nothing here names.
#[test]
fn paths_reach_items_through_imports_crate_and_super() {
    let fx = package(&[
        (
            "src/lib.rs",
            "pub mod app;\npub mod legacy;\npub mod util;\n",
        ),
        ("src/util.rs", UTIL),
        ("src/legacy.rs", LEGACY),
        ("src/app.rs", APP),
    ]);
    let helper = "src/util.rs::helper";
    assert_eq!(
        fx.lands_at("src/util.rs", "helper", line(UTIL, "    helper()")),
        helper
    );
    assert_eq!(
        fx.lands_at("src/app.rs", "helper", line(APP, "    helper()")),
        helper
    );
    assert_eq!(
        fx.lands_at("src/app.rs", "helper", line(APP, "u::helper")),
        helper
    );
    assert_eq!(
        fx.lands_at("src/app.rs", "other", line(APP, "crate::util::other")),
        "src/util.rs::other"
    );
    assert_eq!(
        fx.lands_at("src/app.rs", "helper", line(APP, "super::util::helper")),
        helper
    );
    assert_eq!(
        evidence(fx.at("src/app.rs", "helper", line(APP, "    helper()"))).0,
        EvidenceKind::ImportedName
    );
    assert_eq!(
        imports_at(&fx, "src/app.rs", "helper", 1),
        ["imports src/util.rs::helper"]
    );
    assert_eq!(
        fx.lands_at("src/legacy.rs", "helper", line(LEGACY, "    helper()")),
        "src/legacy.rs::helper"
    );
}

const SHAPES: &str =
    "pub struct Square(pub u32);\n\npub fn area(s: &Square) -> u32 {\n    s.0 * s.0\n}\n";
const PRELUDE_RS: &str = "pub use crate::shapes::{area, Square};\n";
const USER: &str = "use crate::prelude::*;\nuse crate::shapes::area as measure;\n\npub fn f(s: &Square) -> u32 {\n    area(s) + measure(s)\n}\n";

/// A glob, a renamed import and a `pub use` chain all land on the one item, not
/// the same-named function of a module the file does not import.
#[test]
fn globs_renames_and_reexports_land_on_the_item() {
    let rival = "pub fn area(s: &crate::shapes::Square) -> u32 {\n    s.0\n}\n";
    let fx = package(&[
        (
            "src/lib.rs",
            "pub mod prelude;\npub mod rival;\npub mod shapes;\npub mod user;\n",
        ),
        ("src/rival.rs", rival),
        ("src/shapes.rs", SHAPES),
        ("src/prelude.rs", PRELUDE_RS),
        ("src/user.rs", USER),
    ]);
    let five = line(USER, "area(s) + measure(s)");
    assert_eq!(
        fx.lands_at("src/user.rs", "area", five),
        "src/shapes.rs::area"
    );
    assert_eq!(
        evidence(fx.at("src/user.rs", "area", five)).0,
        EvidenceKind::StarImport
    );
    assert_eq!(
        fx.lands_at("src/user.rs", "measure", five),
        "src/shapes.rs::area"
    );
    assert_eq!(
        fx.lands_at("src/user.rs", "Square", line(USER, "s: &Square")),
        "src/shapes.rs::Square"
    );
    assert_eq!(
        imports_at(&fx, "src/prelude.rs", "area", 1),
        ["reexports src/shapes.rs::area"]
    );
}

const NESTED: &str = "pub fn top() -> u32 {\n    1\n}\n\npub fn caller() -> u32 {\n    fn top() -> u32 {\n        2\n    }\n    top()\n}\n\npub mod inner {\n    pub fn deep() -> u32 {\n        super::top()\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn uses_top() {\n        assert_eq!(top(), 1);\n    }\n}\n";

/// An item of the function around a call shadows the module's; `super::` leaves
/// an inline module; a test module takes the module's names with `use super::*`.
#[test]
fn local_items_shadow_and_inline_modules_see_their_parent() {
    let fx = package(&[("src/lib.rs", "pub mod m;\n"), ("src/m.rs", NESTED)]);
    assert_eq!(
        fx.lands_at("src/m.rs", "top", line(NESTED, "    top()\n}")),
        "src/m.rs::caller.top"
    );
    assert_eq!(
        fx.lands_at("src/m.rs", "top", line(NESTED, "super::top()")),
        "src/m.rs::top"
    );
    assert_eq!(
        fx.lands_at("src/m.rs", "top", line(NESTED, "assert_eq!(top()")),
        "src/m.rs::top"
    );
}

const CART: &str = "pub struct Engine {\n    pub gear: u32,\n}\n\nimpl Engine {\n    pub fn new() -> Self {\n        Engine { gear: 1 }\n    }\n\n    pub fn shift(&mut self) {\n        self.gear += 1;\n    }\n\n    pub fn twice(&mut self) {\n        self.shift();\n    }\n}\n\npub struct Car {\n    engine: Engine,\n}\n\nimpl Car {\n    pub fn drive(&mut self) {\n        self.engine.shift();\n    }\n}\n\npub fn build() -> Engine {\n    Engine::new()\n}\n\npub fn run(e: &mut Engine) -> u32 {\n    e.shift();\n    let mut made = Engine::new();\n    made.shift();\n    let mut built = build();\n    built.shift();\n    stranger().shift();\n    e.gear\n}\n\npub struct Wheel {\n    pub gear: u32,\n}\n\nimpl Wheel {\n    pub fn shift(&mut self) {\n        self.gear -= 1;\n    }\n\n    pub fn twice(&mut self) {\n        self.shift();\n    }\n}\n\npub fn spin(w: &mut Wheel) {\n    w.shift();\n}\n";

/// A method is reached through the value whose type the syntax states: `self`,
/// a field of it, a typed parameter, a constructor, a function's declared
/// return; `Wheel` has a `shift` of its own, which none of those reach.
#[test]
fn methods_are_reached_through_typed_receivers() {
    let fx = package(&[("src/lib.rs", "pub mod cart;\n"), ("src/cart.rs", CART)]);
    let shift = "src/cart.rs::Engine.shift";
    let at = |needle: &str| line(CART, needle);
    assert_eq!(
        fx.lands_at("src/cart.rs", "gear", at("self.gear += 1")),
        "src/cart.rs::Engine.gear"
    );
    assert_eq!(
        fx.at("src/cart.rs", "gear", at("self.gear += 1")).relation,
        Relation::Writes
    );
    assert_eq!(
        fx.lands_at("src/cart.rs", "shift", at("self.shift()")),
        shift
    );
    assert_eq!(
        evidence(fx.at("src/cart.rs", "shift", at("self.shift()"))).0,
        EvidenceKind::SelfReceiver
    );
    assert_eq!(
        fx.lands_at("src/cart.rs", "shift", at("self.engine.shift()")),
        shift
    );
    assert_eq!(
        fx.lands_at(
            "src/cart.rs",
            "shift",
            at("    e.shift();\n    let mut made")
        ),
        shift
    );
    assert_eq!(
        fx.lands_at("src/cart.rs", "shift", at("made.shift()")),
        shift
    );
    assert_eq!(
        fx.lands_at("src/cart.rs", "shift", at("built.shift()")),
        shift
    );
    assert_eq!(
        fx.lands_at("src/cart.rs", "shift", at("stranger().shift()")),
        format!("candidate(UntypedReceiver) {shift}, src/cart.rs::Wheel.shift")
    );
    let wheel = "src/cart.rs::Wheel.shift";
    assert_eq!(
        fx.lands_at(
            "src/cart.rs",
            "shift",
            at("        self.shift();\n    }\n}\n\npub fn spin")
        ),
        wheel
    );
    assert_eq!(
        fx.lands_at("src/cart.rs", "shift", at("    w.shift();")),
        wheel
    );
    assert_eq!(
        fx.lands_at("src/cart.rs", "gear", at("    e.gear\n")),
        "src/cart.rs::Engine.gear"
    );
    assert_eq!(
        fx.at("src/cart.rs", "gear", at("    e.gear\n")).relation,
        Relation::Reads
    );
    assert_eq!(
        fx.lands_at("src/cart.rs", "new", at("    Engine::new()")),
        "src/cart.rs::Engine.new"
    );
    // `Engine::new()` also reads the type it is written through.
    assert_eq!(
        fx.lands_at("src/cart.rs", "Engine", at("    Engine::new()")),
        "src/cart.rs::Engine"
    );
}

const SHAPE_RS: &str = "pub trait Shape {\n    fn area(&self) -> f64;\n    fn describe(&self) -> String {\n        format!(\"{}\", self.area())\n    }\n}\n\npub struct Circle(pub f64);\n\nimpl Shape for Circle {\n    fn area(&self) -> f64 {\n        self.0\n    }\n}\n\npub struct Square(pub f64);\n\nimpl Shape for Square {\n    fn area(&self) -> f64 {\n        self.0 * self.0\n    }\n}\n\npub fn via_dyn(s: &dyn Shape) -> f64 {\n    s.area()\n}\n\npub fn via_generic<T: Shape>(s: T) -> f64 {\n    s.area()\n}\n\npub fn via_impl(s: impl Shape) -> f64 {\n    s.area()\n}\n\npub fn direct(c: &Circle) -> f64 {\n    c.area()\n}\n\npub fn defaulted(c: &Circle) -> String {\n    c.describe()\n}\n\npub trait Region {\n    fn area(&self) -> f64;\n}\n\npub struct Blob(pub f64);\n\nimpl Region for Blob {\n    fn area(&self) -> f64 {\n        self.0\n    }\n}\n";

/// A trait object, `impl Tr` and a generic with a bound are every implementer's
/// method, as candidates; a concrete type's own is resolved; a trait impl
/// overrides the trait's method; a default method is found through the impl.
/// `Region` has an `area` too, and no `Shape` value is one of its implementers.
#[test]
fn trait_dispatch_is_candidates_and_a_concrete_type_is_resolved() {
    let fx = package(&[
        ("src/lib.rs", "pub mod shape;\n"),
        ("src/shape.rs", SHAPE_RS),
    ]);
    let all = "candidate(Dispatch) src/shape.rs::Circle.area, src/shape.rs::Shape.area, src/shape.rs::Square.area";
    let at = |needle: &str| line(SHAPE_RS, needle);
    for needle in [
        "    s.area()\n}\n\npub fn via_generic",
        "    s.area()\n}\n\npub fn via_impl",
        "    s.area()\n}\n\npub fn direct",
    ] {
        assert_eq!(
            fx.lands_at("src/shape.rs", "area", at(needle)),
            all,
            "{needle}"
        );
    }
    assert_eq!(
        fx.lands_at("src/shape.rs", "area", at("self.area()")),
        all,
        "a default method does not know its implementer"
    );
    assert_eq!(
        fx.lands_at("src/shape.rs", "area", at("    c.area()")),
        "src/shape.rs::Circle.area"
    );
    assert_eq!(
        fx.lands_at("src/shape.rs", "describe", at("c.describe()")),
        "src/shape.rs::Shape.describe"
    );
    assert_eq!(
        evidence(fx.at("src/shape.rs", "describe", at("c.describe()"))).0,
        EvidenceKind::Inherited
    );
    let method = at("impl Shape for Circle") + 1;
    let overrides = fx.at("src/shape.rs", "area", method);
    assert_eq!(overrides.relation, Relation::Overrides);
    assert_eq!(fx.lands(overrides), "src/shape.rs::Shape.area");
    let header = fx.at("src/shape.rs", "Shape", at("impl Shape for Circle"));
    assert_eq!(header.relation, Relation::Overrides);
    assert_eq!(fx.lands(header), "src/shape.rs::Shape");
}

const KINDS: &str = "pub enum Mode {\n    Fast,\n    Slow(u32),\n}\n\npub struct Unit;\n\nmacro_rules! twice {\n    ($e:expr) => {\n        $e + $e\n    };\n}\n\npub fn pick(m: Mode) -> u32 {\n    let _u = Unit;\n    match m {\n        Mode::Fast => 1,\n        Mode::Slow(n) => twice!(n),\n    }\n}\n\npub fn make() -> Mode {\n    Mode::Slow(3)\n}\n\npub fn printed() {\n    println!(\"x\");\n}\n\npub enum Gear {\n    Fast,\n    Slow(u32),\n}\n";

/// Variants, unit structs and macros are definitions; a constructor call
/// instantiates; the standard library's macros are not the repository's. `Gear`
/// has variants named like `Mode`'s, which a path through `Mode` does not reach.
#[test]
fn variants_unit_structs_and_macros_are_found() {
    let fx = package(&[("src/lib.rs", "pub mod kinds;\n"), ("src/kinds.rs", KINDS)]);
    let at = |needle: &str| line(KINDS, needle);
    assert_eq!(
        fx.lands_at("src/kinds.rs", "Fast", at("Mode::Fast")),
        "src/kinds.rs::Mode.Fast"
    );
    assert_eq!(
        fx.lands_at("src/kinds.rs", "Slow", at("Mode::Slow(n)")),
        "src/kinds.rs::Mode.Slow"
    );
    assert_eq!(
        fx.at("src/kinds.rs", "Slow", at("Mode::Slow(3)")).relation,
        Relation::Instantiates
    );
    assert_eq!(
        fx.lands_at("src/kinds.rs", "Unit", at("= Unit;")),
        "src/kinds.rs::Unit"
    );
    assert_eq!(
        fx.lands_at("src/kinds.rs", "twice", at("twice!(n)")),
        "src/kinds.rs::twice"
    );
    assert_eq!(
        fx.lands_at("src/kinds.rs", "println", at("println!")),
        "unresolved(Builtin)"
    );
    assert_eq!(
        fx.lands_at("src/kinds.rs", "Slow", at("Mode::Slow(3)")),
        "src/kinds.rs::Mode.Slow"
    );
    // The enum is read where one of its variants is named.
    assert_eq!(
        fx.lands_at("src/kinds.rs", "Mode", at("Mode::Fast")),
        "src/kinds.rs::Mode"
    );
}

/// A path dependency the manifest declares is a crate this one may name; a
/// head its manifest does not declare binds nothing the model can see, so it is
/// no proof the call is an outside crate's.
#[test]
fn a_declared_path_dependency_is_found_and_an_undeclared_one_is_not() {
    let app = "use shop_core::total;\n\npub fn charge() -> u32 {\n    total()\n}\n\npub fn again() -> u32 {\n    shop_core::total()\n}\n";
    let stray = "pub fn report() -> u32 {\n    shop_core::total()\n}\n";
    let fx = snapshot(&[
        (
            "core/Cargo.toml",
            "[package]\nname = \"shop-core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("core/src/lib.rs", "pub fn total() -> u32 {\n    1\n}\n"),
        (
            "app/Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nshop-core = { path = \"../core\" }\n",
        ),
        ("app/src/lib.rs", app),
        (
            "stray/Cargo.toml",
            "[package]\nname = \"stray\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("stray/src/lib.rs", stray),
    ]);
    let total = "core/src/lib.rs::total";
    assert_eq!(
        fx.lands_at("app/src/lib.rs", "total", line(app, "    total()")),
        total
    );
    assert_eq!(
        fx.lands_at("app/src/lib.rs", "total", line(app, "shop_core::total()")),
        total
    );
    assert_eq!(
        fx.lands_at("stray/src/lib.rs", "total", 2),
        "unresolved(NoBinding)"
    );
}

/// `mod` declarations and `#[path]` place a file in its crate's module tree: a
/// file no `mod` names is no module, whatever its name says.
#[test]
fn the_module_tree_follows_mod_declarations_and_path_attributes() {
    let leaf = "pub fn go() -> u32 {\n    crate::engine::start() + super::sibling()\n}\n";
    let fx = package(&[
        ("src/engine.rs", "pub fn start() -> u32 {\n    99\n}\n"),
        ("src/sibling.rs", "pub fn sibling() -> u32 {\n    3\n}\n"),
        (
            "src/lib.rs",
            "#[path = \"impl/engine.rs\"]\nmod engine;\npub mod outer;\n",
        ),
        ("src/impl/engine.rs", "pub fn start() -> u32 {\n    1\n}\n"),
        (
            "src/outer/mod.rs",
            "pub mod leaf;\n\npub fn sibling() -> u32 {\n    2\n}\n",
        ),
        ("src/outer/leaf.rs", leaf),
    ]);
    assert_eq!(
        fx.lands_at("src/outer/leaf.rs", "start", 2),
        "src/impl/engine.rs::start"
    );
    assert_eq!(
        fx.lands_at("src/outer/leaf.rs", "sibling", 2),
        "src/outer/mod.rs::sibling"
    );
}

/// A crate outside the repository, the standard library and the prelude name
/// nothing the repository defines, even a type it also calls `HashMap`.
#[test]
fn std_and_outside_crates_are_not_the_repositorys() {
    let decoy = "pub struct HashMap;\n\nimpl HashMap {\n    pub fn new() -> Self {\n        HashMap\n    }\n\n    pub fn len(&self) -> usize {\n        0\n    }\n}\n";
    let src = "use std::collections::HashMap;\nuse serde::Serialize;\n\npub fn f() -> usize {\n    let m: HashMap<u32, u32> = HashMap::new();\n    let v: Vec<u8> = Vec::new();\n    let n = m.len();\n    n + v.len()\n}\n";
    let fx = package(&[
        ("src/lib.rs", "pub mod decoy;\npub mod s;\n"),
        ("src/decoy.rs", decoy),
        ("src/s.rs", src),
    ]);
    let at = |needle: &str| line(src, needle);
    assert_eq!(
        fx.lands_at("src/s.rs", "len", at("m.len()")),
        "unresolved(ExternalBase)"
    );
    assert_eq!(
        fx.lands_at("src/s.rs", "new", at("HashMap::new()")),
        "unresolved(External)"
    );
    assert_eq!(
        imports_at(&fx, "src/s.rs", "HashMap", 1),
        ["imports unresolved(External)"]
    );
    assert_eq!(
        imports_at(&fx, "src/s.rs", "Serialize", 2),
        ["imports unresolved(External)"]
    );
}

/// A call on a value nothing types is a candidate among the methods of the
/// types the file names, and no other file's.
#[test]
fn an_untyped_receiver_is_a_candidate_among_the_types_the_file_names() {
    let user = "use crate::engine::Engine;\n\npub fn f(x: Mystery) {\n    x.shift();\n}\n";
    let fx = package(&[
        (
            "src/lib.rs",
            "pub mod engine;\npub mod other;\npub mod user;\n",
        ),
        (
            "src/engine.rs",
            "pub struct Engine;\n\nimpl Engine {\n    pub fn shift(&self) {}\n}\n",
        ),
        (
            "src/other.rs",
            "pub struct Other;\n\nimpl Other {\n    pub fn shift(&self) {}\n}\n",
        ),
        ("src/user.rs", user),
    ]);
    assert_eq!(
        fx.lands_at("src/user.rs", "shift", 4),
        "candidate(UntypedReceiver) src/engine.rs::Engine.shift"
    );
}

/// An enum's variants come in with `use Enum::*`, and another enum's of the
/// same names do not.
#[test]
fn a_glob_of_an_enum_brings_its_variants() {
    let src = "pub enum Gear {\n    Fast,\n    Slow,\n}\n\npub enum Mode {\n    Fast,\n    Slow,\n}\n\nuse Mode::*;\n\npub fn pick(m: Mode) -> u32 {\n    match m {\n        Fast => 1,\n        Slow => 2,\n    }\n}\n";
    let fx = package(&[("src/lib.rs", "pub mod m;\n"), ("src/m.rs", src)]);
    assert_eq!(
        fx.lands_at("src/m.rs", "Fast", line(src, "Fast => 1")),
        "src/m.rs::Mode.Fast"
    );
    assert_eq!(
        fx.lands_at("src/m.rs", "Slow", line(src, "Slow => 2")),
        "src/m.rs::Mode.Slow"
    );
}

/// A module is public when every `mod` from the crate's root down declares it
/// `pub`; a binary's modules are not.
#[test]
fn a_module_is_public_when_every_mod_to_it_is() {
    let fx = package(&[
        ("src/lib.rs", "pub mod open;\nmod hidden;\n"),
        ("src/main.rs", "pub mod tool;\n\nfn main() {}\n"),
        ("src/tool.rs", "pub fn t() {}\n"),
        ("src/open.rs", "pub mod deep;\n\npub fn f() {}\n"),
        ("src/open/deep.rs", "pub fn g() {}\n"),
        ("src/hidden.rs", "pub fn h() {}\n"),
    ]);
    for (file, public) in [
        ("src/lib.rs", true),
        ("src/open.rs", true),
        ("src/open/deep.rs", true),
        ("src/hidden.rs", false),
        ("src/tool.rs", false),
    ] {
        assert_eq!(fx.head.is_public_module(file), public, "{file}");
    }
}

/// A private method is named only in its module and the ones below it: a value
/// nothing types does not reach it from a sibling.
#[test]
fn a_private_method_is_no_candidate_outside_its_module() {
    let user = "use crate::engine::Engine;\n\npub fn f(x: Mystery) {\n    x.shift();\n}\n";
    let fx = package(&[
        ("src/lib.rs", "pub mod engine;\npub mod user;\n"),
        (
            "src/engine.rs",
            "pub struct Engine;\n\nimpl Engine {\n    fn shift(&self) {}\n}\n",
        ),
        ("src/user.rs", user),
    ]);
    assert_eq!(
        fx.lands_at("src/user.rs", "shift", 4),
        "unresolved(NoCandidates)"
    );
}
