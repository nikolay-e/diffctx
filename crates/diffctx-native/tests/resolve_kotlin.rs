//! The Kotlin resolver on real git repositories: every Kotlin case of the impact
//! and symbol corpus read by the callers it expects, and the shapes of the
//! model it ports (#335, #526, #561, #562, #566, #649, #664, #687). The
//! expectations come from the case files and from reading each fixture; nothing
//! here runs diffctx to learn an answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_resolve::resolve::{Binding, KotlinResolver, Relation};
use resolve_corpus::{Lookup, Profile, Reading};

type Fixture = resolve_corpus::Fixture<KotlinResolver>;

const PROFILE: Profile<KotlinResolver> = Profile {
    lang: "kotlin",
    min_cases: 68,
    min_green: 52,
    min_judged: 46,
    red: RED,
    open: KotlinResolver::open,
    reading: Reading {
        typed: true,
        declared: true,
        overloads: false,
        qualified: false,
        lookup: Lookup::Owner,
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
    "impact/kotlin/fj611_a_new_subtype_reaches_what_walks_its_sealed_type",
    "fj#611: no resolver capability is missing: what walks a sealed type is stated by the answer \
         layer, not a binding, so only the full pipeline judges it",
)];

#[test]
fn the_kotlin_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

/// An import binds the name it states, an alias under the alias, and a wildcard
/// the declarations of its package; a name no import or package gives is not
/// guessed.
#[test]
fn imports_bind_by_name_alias_and_wildcard() {
    let fx = snapshot(&[
        (
            "a/Util.kt",
            "package a\n\nfun slug(s: String): String = s\nfun helper(): Int = 1\nclass Box\n",
        ),
        (
            "b/App.kt",
            "package b\n\nimport a.slug as makeSlug\nimport a.Box\nimport a.*\n\nfun run(): Int {\n    makeSlug(\"x\")\n    val box = Box()\n    return helper()\n}\n",
        ),
        (
            "c/Other.kt",
            "package c\n\nfun slug(s: String): String = s\nfun helper(): Int = 2\nclass Box\n",
        ),
    ]);
    assert_eq!(fx.lands_at("b/App.kt", "makeSlug", 8), "a/Util.kt::slug");
    assert_eq!(fx.lands_at("b/App.kt", "Box", 9), "a/Util.kt::Box");
    assert_eq!(fx.at("b/App.kt", "Box", 9).relation, Relation::Instantiates);
    assert_eq!(fx.lands_at("b/App.kt", "helper", 10), "a/Util.kt::helper");
    let imports: Vec<String> = fx
        .imports_of("b/App.kt")
        .iter()
        .map(|b| fx.lands(b))
        .collect();
    assert_eq!(imports, ["a/Util.kt::slug", "a/Util.kt::Box"]);
}

/// A declaration of the file's own package wins over a star import of another
/// package; the imported one is not reached.
#[test]
fn the_same_package_beats_a_star_import() {
    let fx = snapshot(&[
        ("a/Util.kt", "package a\n\nfun helper(): Int = 1\n"),
        ("b/Mine.kt", "package b\n\nfun helper(): Int = 2\n"),
        (
            "b/App.kt",
            "package b\n\nimport a.*\n\nfun run(): Int {\n    return helper()\n}\n",
        ),
    ]);
    assert_eq!(fx.lands_at("b/App.kt", "helper", 6), "b/Mine.kt::helper");
}

/// An object is its own instance; a class's companion answers for the class,
/// from inside it by the bare name and from outside by the class's name.
#[test]
fn object_and_companion_members_answer_for_their_holder() {
    let fx = snapshot(&[(
        "shop/Pricing.kt",
        "package shop\n\nobject Pricing {\n    const val RATE = 3\n    fun total(n: Int): Int = n * RATE\n}\n\nclass Cart {\n    fun charge(n: Int): Int = Pricing.total(n)\n    companion object {\n        const val LIMIT = 10\n        fun make() = Cart()\n    }\n    fun limit(): Int = LIMIT\n}\n\nfun build(): Cart = Cart.make()\n\nobject Levy {\n    const val RATE = 9\n    fun total(n: Int): Int = n * RATE\n}\n\nclass Fleet {\n    companion object {\n        const val LIMIT = 20\n        fun make() = Fleet()\n    }\n}\n",
    )]);
    let f = "shop/Pricing.kt";
    assert_eq!(fx.lands_at(f, "RATE", 5), "shop/Pricing.kt::Pricing.RATE");
    assert_eq!(fx.at(f, "RATE", 5).relation, Relation::Reads);
    assert_eq!(fx.lands_at(f, "total", 9), "shop/Pricing.kt::Pricing.total");
    assert_eq!(
        fx.lands_at(f, "LIMIT", 14),
        "shop/Pricing.kt::Cart.Companion.LIMIT"
    );
    assert_eq!(
        fx.lands_at(f, "make", 17),
        "shop/Pricing.kt::Cart.Companion.make"
    );
    assert_eq!(fx.lands_at(f, "Cart", 12), "shop/Pricing.kt::Cart");
    assert_eq!(
        fx.lands_at(f, "RATE", 21),
        "shop/Pricing.kt::Levy.RATE",
        "the same name on another object is that object's"
    );
}

/// An extension is a member from outside: found through a receiver the
/// repository does not declare, through a subtype of its receiver, and as a
/// property; what the repository's type itself has wins over it.
#[test]
fn extensions_add_members_to_their_receiver_type() {
    let fx = snapshot(&[(
        "x/Ext.kt",
        "package x\n\nclass Box(val size: Int)\nclass Crate : Box(1)\n\nfun String.shout(): String = this\nfun Box.double(): Int = size * 2\nval Box.label: String get() = \"b\"\n\nfun use(b: Box, c: Crate, s: String): Int {\n    s.shout()\n    c.double()\n    return b.label.length\n}\n\nclass Pad\nfun Pad.double(): Int = 0\nval Pad.label: String get() = \"p\"\n",
    )]);
    let f = "x/Ext.kt";
    assert_eq!(fx.lands_at(f, "shout", 11), "x/Ext.kt::String.shout");
    assert_eq!(fx.lands_at(f, "double", 12), "x/Ext.kt::Box.double");
    assert_eq!(fx.lands_at(f, "label", 13), "x/Ext.kt::Box.label");
    assert_eq!(
        fx.lands_at(f, "size", 7),
        "x/Ext.kt::Box.size",
        "the body of an extension sees the members of its receiver"
    );
    assert_eq!(fx.lands_at(f, "length", 13), "unresolved(External)");
}

/// A member the type declares wins over an extension of the same name, whatever
/// file the extension is in.
#[test]
fn a_member_beats_an_extension() {
    let fx = snapshot(&[
        (
            "x/Own.kt",
            "package x\n\nclass Tray {\n    fun trim(): Int = 1\n}\n\nfun other(t: Tray): Int = t.trim()\n",
        ),
        ("x/TrayExt.kt", "package x\n\nfun Tray.trim(): Int = 2\n"),
    ]);
    assert_eq!(fx.lands_at("x/Own.kt", "trim", 7), "x/Own.kt::Tray.trim");
}

/// A receiver is typed by what is written (a parameter, a property), by the
/// call that initialises it, and by what a function's expression body returns
/// (#562); one nothing types stays unknown.
#[test]
fn receivers_are_typed_by_declarations_and_initialisers() {
    let fx = snapshot(&[(
        "t/Typing.kt",
        "package t\n\nclass Repo { fun find(): String = \"\" }\nclass Service(private val repo: Repo) {\n    private val cache = Repo()\n    fun client() = Repo()\n    fun a(): String = repo.find()\n    fun b(): String = cache.find()\n    fun c(): String = client().find()\n    fun d(r: Repo): String {\n        val local = Repo()\n        val typed: Repo = r\n        val one = local.find()\n        return one + typed.find()\n    }\n}\n\nclass Index { fun find(): String = \"\" }\n",
    )]);
    let f = "t/Typing.kt";
    for line in [7, 8, 9, 13, 14] {
        assert_eq!(
            fx.lands_at(f, "find", line),
            "t/Typing.kt::Repo.find",
            "line {line}"
        );
    }
}

/// A member is found on the class or on a type it inherits from, by the bare
/// name or through `this`; an `inner` class also sees the instance around it,
/// a nested one does not.
#[test]
fn inherited_members_and_the_instances_a_bare_name_reaches() {
    let fx = snapshot(&[(
        "h/Inherit.kt",
        "package h\n\nopen class Base {\n    fun shared(): Int = 1\n    open fun hook(): Int = 2\n}\n\nclass Child : Base() {\n    fun run(): Int = shared()\n    fun viaThis(): Int = this.shared()\n    inner class Deep {\n        fun go(): Int = shared()\n    }\n    class Nested {\n        fun go(): Int = shared()\n    }\n}\n\nfun top(): Int = shared()\n\nclass Elsewhere { fun shared(): Int = 9 }\n",
    )]);
    let f = "h/Inherit.kt";
    assert_eq!(fx.lands_at(f, "shared", 9), "h/Inherit.kt::Base.shared");
    assert_eq!(fx.lands_at(f, "shared", 10), "h/Inherit.kt::Base.shared");
    assert_eq!(fx.lands_at(f, "shared", 12), "h/Inherit.kt::Base.shared");
    assert_eq!(fx.lands_at(f, "shared", 15), "unresolved(NoBinding)");
    assert_eq!(fx.lands_at(f, "shared", 19), "unresolved(NoBinding)");
}

/// An `override` is bound to the member it replaces in the repository's
/// supertypes, and to nothing when the supertype is outside it.
#[test]
fn an_override_is_bound_to_the_member_it_replaces() {
    let fx = snapshot(&[(
        "o/Over.kt",
        "package o\n\ninterface Shape { fun area(): Int }\nopen class Square : Shape {\n    override fun area(): Int = 4\n}\nclass Cube : Square() {\n    override fun area(): Int = 8\n    override fun toString(): String = \"\"\n}\ninterface Solid { fun area(): Int }\n",
    )]);
    let overrides: Vec<String> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.relation == Relation::Overrides)
        .map(|b| fx.lands(b))
        .collect();
    assert_eq!(
        overrides,
        [
            "o/Over.kt::Shape.area",
            "o/Over.kt::Square.area",
            "unresolved(External)"
        ]
    );
}

/// A call through a supertype that something overrides may run in the
/// override: a candidate on the declaration and every override. Through the
/// class itself it is the class's own.
#[test]
fn a_call_through_a_supertype_is_a_candidate_on_its_overrides() {
    let fx = snapshot(&[(
        "d/Disp.kt",
        "package d\n\ninterface Repo { fun find(): Int }\nclass Sql : Repo { override fun find(): Int = 1 }\nclass Mem : Repo { override fun find(): Int = 2 }\n\nfun viaInterface(r: Repo): Int = r.find()\nfun viaClass(s: Sql): Int = s.find()\n\ninterface Cache { fun find(): Int }\nclass Disk : Cache { override fun find(): Int = 3 }\n",
    )]);
    assert_eq!(
        fx.lands_at("d/Disp.kt", "find", 7),
        "candidate(Declared) d/Disp.kt::Mem.find, d/Disp.kt::Repo.find, d/Disp.kt::Sql.find"
    );
    assert_eq!(fx.lands_at("d/Disp.kt", "find", 8), "d/Disp.kt::Sql.find");
}

/// Overloads are a candidate each, and a receiver nothing types is a candidate
/// among the types the file can hold, for a call, and says nothing for a read.
#[test]
fn overloads_and_untyped_receivers_are_candidates() {
    let fx = snapshot(&[(
        "u/Untyped.kt",
        "package u\n\nclass Store {\n    fun put(a: Int): Int = a\n    fun put(a: Int, b: Int): Int = b\n}\nclass Other { fun put(): Int = 2 }\n\nfun typed(s: Store): Int = s.put(1)\nfun untyped(xs: List<Store>): Int = xs[0].put()\nfun read(xs: List<Store>): Int = xs[0].size\n",
    )]);
    let f = "u/Untyped.kt";
    assert_eq!(
        fx.lands_at(f, "put", 9),
        "candidate(Overloaded) u/Untyped.kt::Store.put, u/Untyped.kt::Store.put"
    );
    assert_eq!(
        fx.lands_at(f, "put", 10),
        "candidate(UntypedReceiver) u/Untyped.kt::Other.put, u/Untyped.kt::Store.put, u/Untyped.kt::Store.put"
    );
    assert_eq!(fx.lands_at(f, "size", 11), "unresolved(UntypedRead)");
}

/// `private` stops at the file; `internal` is open to the package of one project.
#[test]
fn private_stops_at_the_file() {
    let fx = snapshot(&[
        (
            "v/A.kt",
            "package v\n\nprivate fun hidden(): Int = 1\ninternal fun shown(): Int = 2\nclass K { private fun secret(): Int = 3 }\n",
        ),
        (
            "v/B.kt",
            "package v\n\nfun a(): Int = hidden()\nfun b(): Int = shown()\nfun c(k: K): Int = k.secret()\n",
        ),
    ]);
    assert_eq!(fx.lands_at("v/B.kt", "hidden", 3), "unresolved(NoMember)");
    assert_eq!(fx.lands_at("v/B.kt", "shown", 4), "v/A.kt::shown");
    assert_eq!(fx.lands_at("v/B.kt", "secret", 5), "unresolved(NoMember)");
}

/// A fully qualified name walks the package.
#[test]
fn a_qualified_name_walks_the_package() {
    let fx = snapshot(&[
        ("p/Q.kt", "package p.q\n\nfun ping(): Int = 1\n"),
        ("p/Z.kt", "package p.z\n\nfun ping(): Int = 2\n"),
        ("r/R.kt", "package r\n\nfun call(): Int = p.q.ping()\n"),
    ]);
    assert_eq!(fx.lands_at("r/R.kt", "ping", 3), "p/Q.kt::ping");
}

/// A project reaches another through a declared dependency alone, and
/// `internal` stops at the project even then.
#[test]
fn a_module_reaches_another_through_a_declared_dependency() {
    let fx = snapshot(&[
        (
            "settings.gradle.kts",
            "rootProject.name = \"shop\"\ninclude(\":lib\", \":app\", \":stray\")\n",
        ),
        ("lib/build.gradle.kts", "plugins { kotlin(\"jvm\") }\n"),
        (
            "lib/src/main/kotlin/l/Lib.kt",
            "package l\n\ninternal fun secret(): Int = 1\nfun ping(): Int = 2\n",
        ),
        (
            "app/build.gradle.kts",
            "dependencies {\n    implementation(project(\":lib\"))\n}\n",
        ),
        (
            "app/src/main/kotlin/a/App.kt",
            "package a\n\nimport l.secret\nimport l.ping\n\nfun f(): Int = secret()\nfun g(): Int = ping()\n",
        ),
        ("stray/build.gradle.kts", "plugins { kotlin(\"jvm\") }\n"),
        (
            "stray/src/main/kotlin/s/Stray.kt",
            "package s\n\nimport l.ping\n\nfun h(): Int = ping()\n",
        ),
    ]);
    let app = "app/src/main/kotlin/a/App.kt";
    assert_eq!(fx.lands_at(app, "secret", 6), "unresolved(OutsideProject)");
    assert_eq!(
        fx.lands_at(app, "ping", 7),
        "lib/src/main/kotlin/l/Lib.kt::ping"
    );
    assert_eq!(
        fx.lands_at("stray/src/main/kotlin/s/Stray.kt", "ping", 5),
        "unresolved(OutsideProject)"
    );
}

/// Java reads Kotlin under the names the compiler gives it: a top-level function
/// and property are members of `PricingKt` (`@JvmName` renames one), a property is
/// its accessors, an `object` is reached through `INSTANCE`, a companion through
/// `Companion`, and `@JvmStatic` makes a static member (of the class around a
/// companion too). Each call is a link to the Kotlin definition of the Java
/// file's own package, never to the same names of another package.
#[test]
fn java_calls_kotlin_under_the_names_the_compiler_gives_it() {
    let kotlin = "package shop\n\nfun total(items: List<Int>): Int = items.sum()\n\nval RATE: Int = 3\n\nvar mode: String = \"a\"\n\n@JvmName(\"rounded\")\nfun round(n: Int): Int = n\n\nobject Tax {\n    fun rate(): Int = 1\n    @JvmStatic fun flat(): Int = 2\n}\n\nclass Cart {\n    companion object {\n        @JvmStatic fun make(): Cart = Cart()\n        fun empty(): Cart = Cart()\n    }\n}\n";
    let java = "package shop;\n\npublic class Checkout {\n    public int charge(java.util.List<Integer> items) {\n        int a = PricingKt.total(items);\n        int b = PricingKt.getRATE();\n        PricingKt.setMode(\"b\");\n        String m = PricingKt.getMode();\n        int r = PricingKt.rounded(1);\n        int c = Tax.INSTANCE.rate();\n        int d = Tax.flat();\n        Cart e = Cart.Companion.empty();\n        Cart f = Cart.make();\n        return a;\n    }\n}\n";
    let decoy = "package other\n\nfun total(items: List<Int>): Int = 0\n\nval RATE: Int = 9\n\nvar mode: String = \"z\"\n\nfun round(n: Int): Int = n\n\nobject Tax {\n    fun rate(): Int = 5\n    @JvmStatic fun flat(): Int = 6\n}\n\nclass Cart {\n    companion object {\n        @JvmStatic fun make(): Cart = Cart()\n        fun empty(): Cart = Cart()\n    }\n}\n";
    let fx = snapshot(&[
        ("src/main/kotlin/shop/Pricing.kt", kotlin),
        ("src/main/kotlin/other/Pricing.kt", decoy),
        ("src/main/java/shop/Checkout.java", java),
    ]);
    let (call, kt) = (
        "src/main/java/shop/Checkout.java",
        "src/main/kotlin/shop/Pricing.kt",
    );
    let expected = [
        ("total", 5, "total"),
        ("getRATE", 6, "RATE"),
        ("setMode", 7, "mode"),
        ("getMode", 8, "mode"),
        ("rounded", 9, "round"),
        ("rate", 10, "Tax.rate"),
        ("flat", 11, "Tax.flat"),
        ("empty", 12, "Cart.Companion.empty"),
        ("make", 13, "Cart.Companion.make"),
    ];
    for (name, line, lands) in expected {
        assert_eq!(
            fx.lands_at(call, name, line),
            format!("{kt}::{lands}"),
            "{name} at line {line}"
        );
    }
}

/// `@file:JvmName("X")` renames the class Java reads a file's top-level
/// declarations from; a file without it keeps `FKt`, and a same-named function
/// in another file of the package is that file's.
#[test]
fn java_calls_a_file_under_the_class_its_jvmname_gives() {
    let fx = snapshot(&[
        (
            "src/main/kotlin/shop/Text.kt",
            "@file:JvmName(\"TextUtil\")\npackage shop\n\nfun shout(text: String): String = text\n",
        ),
        (
            "src/main/kotlin/shop/Other.kt",
            "package shop\n\nfun plain(): String = \"p\"\nfun shout(text: String): String = text\n",
        ),
        (
            "src/main/java/shop/Checkout.java",
            "package shop;\n\npublic class Checkout {\n    public String announce(String text) {\n        String a = OtherKt.plain();\n        return TextUtil.shout(a + text);\n    }\n}\n",
        ),
    ]);
    let call = "src/main/java/shop/Checkout.java";
    assert_eq!(
        fx.lands_at(call, "plain", 5),
        "src/main/kotlin/shop/Other.kt::plain"
    );
    assert_eq!(
        fx.lands_at(call, "shout", 6),
        "src/main/kotlin/shop/Text.kt::shout"
    );
}

/// A Kotlin definition used only by Java is no unused one: the resolver of the
/// Kotlin cell holds the Java file's call among the references to it.
#[test]
fn a_kotlin_definition_has_its_java_callers() {
    let fx = snapshot(&[
        (
            "src/main/kotlin/shop/Pricing.kt",
            "package shop\n\nfun total(items: List<Int>): Int = items.sum()\n",
        ),
        (
            "src/main/kotlin/other/Pricing.kt",
            "package other\n\nfun total(items: List<Int>): Int = 0\n",
        ),
        (
            "src/main/java/shop/Checkout.java",
            "package shop;\n\npublic class Checkout {\n    public int charge(java.util.List<Integer> items) {\n        return PricingKt.total(items);\n    }\n}\n",
        ),
    ]);
    let total_of = |file: &str| {
        fx.head
            .definitions()
            .iter()
            .find(|d| d.key.local.name.as_str() == "total" && d.file.as_str() == file)
            .expect("the Kotlin definition")
    };
    let total = total_of("src/main/kotlin/shop/Pricing.kt");
    let callers: Vec<(String, Relation)> = fx
        .head
        .references_to(&total.key)
        .iter()
        .map(|b| (b.file.to_string(), b.relation))
        .collect();
    assert_eq!(
        callers,
        [(
            "src/main/java/shop/Checkout.java".to_string(),
            Relation::Calls
        )]
    );
    assert!(
        fx.head
            .references_to(&total_of("src/main/kotlin/other/Pricing.kt").key)
            .is_empty(),
        "the other package's total has no Java caller"
    );
    assert!(
        fx.head
            .read_paths()
            .iter()
            .any(|p| p.as_str() == "src/main/java/shop/Checkout.java"),
        "the Java file is read by the Kotlin resolver"
    );
}
