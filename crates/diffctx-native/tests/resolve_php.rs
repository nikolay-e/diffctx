//! The PHP resolver on real git repositories: every PHP case of the impact
//! and symbol corpus read by the callers it expects, and the shapes of the
//! model it states. The
//! expectations come from the case files and from reading each fixture; nothing
//! here runs diffctx to learn an answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_resolve::resolve::{Binding, DYNAMIC, EvidenceKind, PhpResolver, Relation};
use resolve_corpus::{Lookup, Profile, Reading, evidence};

type Fixture = resolve_corpus::Fixture<PhpResolver>;

const PROFILE: Profile<PhpResolver> = Profile {
    lang: "php",
    min_cases: 53,
    min_green: 26,
    min_judged: 27,
    red: RED,
    open: PhpResolver::open,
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
        "impact/php/php_class_that_gained_a_method_is_no_layout_edit",
        "no resolver capability is missing: the resolver states the `Cart` type use in \
         `Checkout::pay`, and the class-keyed decoy is withheld by impact, which folds the class \
         row into the added method's, so only the full pipeline judges it",
    ),
    (
        "impact/php/php_removed_property_read_in_the_middle_of_a_chain_is_not_absent",
        "the candidate is the removal side's: a read through a receiver nothing types is `UntypedRead` for the resolver, and decide() names the surviving read of a removed member's name as a possible use; no binding states it",
    ),
];

#[test]
fn the_php_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

/// A `use` binds a class, an aliased one under its alias; a name is the
/// namespace's unless an import gives it; a class written, constructed or
/// called through is that class, never a class of the same name in another
/// namespace (`App\Other\Str`).
#[test]
fn imports_and_namespaces_bind_classes_and_static_calls() {
    let fx = snapshot(&[
        (
            "src/Util/Str.php",
            "<?php\nnamespace App\\Util;\n\nclass Str\n{\n    public static function slug(string $s): string\n    {\n        return $s;\n    }\n}\n",
        ),
        (
            "src/Other/Str.php",
            "<?php\nnamespace App\\Other;\n\nclass Str\n{\n    public static function slug(string $s): string\n    {\n        return $s;\n    }\n}\n",
        ),
        (
            "src/App.php",
            "<?php\nnamespace App;\n\nuse App\\Util\\Str as S;\n\nclass Page\n{\n    public function go(): string\n    {\n        return S::slug('x');\n    }\n\n    public function make(): S\n    {\n        return new S();\n    }\n}\n",
        ),
    ]);
    let f = "src/App.php";
    assert_eq!(fx.lands_at(f, "slug", 10), "src/Util/Str.php::Str.slug");
    assert_eq!(fx.at(f, "slug", 10).relation, Relation::Calls);
    assert_eq!(fx.lands_at(f, "S", 15), "src/Util/Str.php::Str");
    assert_eq!(fx.at(f, "S", 15).relation, Relation::Instantiates);
    assert_eq!(fx.lands_at(f, "S", 13), "src/Util/Str.php::Str");
    assert_eq!(fx.at(f, "S", 13).relation, Relation::TypeUses);
    let imports: Vec<String> = fx.imports_of(f).into_iter().map(|b| fx.lands(b)).collect();
    assert_eq!(imports, ["src/Util/Str.php::Str"]);
}

/// A name written in a namespace is that namespace's, never another's of the
/// same short name; one no namespace or import gives is a package's, or an
/// unknown where the repository maps the namespace.
#[test]
fn a_class_name_is_the_namespaces_and_a_missing_one_is_told_apart() {
    let fx = snapshot(&[
        (
            "composer.json",
            "{\"autoload\": {\"psr-4\": {\"App\\\\\": \"src/\"}}}\n",
        ),
        (
            "src/A/Thing.php",
            "<?php\nnamespace App\\A;\n\nclass Thing\n{\n}\n",
        ),
        (
            "src/B/Thing.php",
            "<?php\nnamespace App\\B;\n\nclass Thing\n{\n}\n",
        ),
        (
            "src/B/Use.php",
            "<?php\nnamespace App\\B;\n\nuse Vendor\\Pkg\\Tool;\nuse App\\Gone\\Ghost;\n\nclass Use1\n{\n    public function f()\n    {\n        new Thing();\n        new Tool();\n        new Ghost();\n        new \\App\\A\\Thing();\n    }\n}\n",
        ),
    ]);
    let f = "src/B/Use.php";
    assert_eq!(fx.lands_at(f, "Thing", 11), "src/B/Thing.php::Thing");
    assert_eq!(fx.lands_at(f, "Tool", 12), "unresolved(External)");
    assert_eq!(fx.lands_at(f, "Ghost", 13), "unresolved(NoBinding)");
    assert_eq!(fx.lands_at(f, "Thing", 14), "src/A/Thing.php::Thing");
}

/// Methods are found on a typed receiver, through a promoted property and a
/// return type, on `$this`, `self`, `static` and `parent`, and through a trait;
/// `Other` declares every name and is nobody's base, so none of them lands there.
#[test]
fn receivers_are_typed_by_declarations_and_the_class_around() {
    let fx = snapshot(&[
        (
            "src/Base.php",
            "<?php\nclass Base\n{\n    public function boot(): int\n    {\n        return 1;\n    }\n}\n",
        ),
        (
            "src/Tool.php",
            "<?php\ntrait Tool\n{\n    public function apply(): int\n    {\n        return 2;\n    }\n}\n",
        ),
        (
            "src/Repo.php",
            "<?php\nclass Repo\n{\n    public function find(): Item\n    {\n        return new Item();\n    }\n}\n",
        ),
        (
            "src/Item.php",
            "<?php\nclass Item\n{\n    public function name(): string\n    {\n        return 'n';\n    }\n}\n",
        ),
        (
            "src/Other.php",
            "<?php\nclass Other\n{\n    public function boot(): int\n    {\n        return 3;\n    }\n\n    public function apply(): int\n    {\n        return 4;\n    }\n\n    public function find(): int\n    {\n        return 5;\n    }\n\n    public function name(): string\n    {\n        return 'o';\n    }\n\n    public static function helper(): void\n    {\n    }\n}\n",
        ),
        (
            "src/Svc.php",
            "<?php\nclass Svc extends Base\n{\n    use Tool;\n\n    public function __construct(private Repo $repo)\n    {\n    }\n\n    public function run(): string\n    {\n        $this->boot();\n        parent::boot();\n        $this->apply();\n        self::helper();\n        $r = new Repo();\n        $r->find();\n        return $this->repo->find()->name();\n    }\n\n    public static function helper(): void\n    {\n    }\n}\n",
        ),
    ]);
    let f = "src/Svc.php";
    assert_eq!(fx.lands_at(f, "boot", 12), "src/Base.php::Base.boot");
    assert_eq!(fx.lands_at(f, "boot", 13), "src/Base.php::Base.boot");
    assert_eq!(fx.lands_at(f, "apply", 14), "src/Tool.php::Tool.apply");
    assert_eq!(fx.lands_at(f, "helper", 15), "src/Svc.php::Svc.helper");
    assert_eq!(fx.lands_at(f, "find", 17), "src/Repo.php::Repo.find");
    assert_eq!(fx.lands_at(f, "find", 18), "src/Repo.php::Repo.find");
    assert_eq!(fx.lands_at(f, "name", 18), "src/Item.php::Item.name");
    assert_eq!(evidence(fx.at(f, "boot", 12)).0, EvidenceKind::Inherited);
}

/// A call through an interface is a candidate on its implementations, not on
/// `B`, which has the method and does not implement it; a call through a
/// receiver nothing types is a candidate on every method of that name.
#[test]
fn dispatch_and_untyped_receivers_are_candidates() {
    let fx = snapshot(&[
        (
            "src/Handler.php",
            "<?php\ninterface Handler\n{\n    public function handle(): int;\n}\n",
        ),
        (
            "src/A.php",
            "<?php\nclass A implements Handler\n{\n    public function handle(): int\n    {\n        return 1;\n    }\n}\n",
        ),
        (
            "src/B.php",
            "<?php\nclass B\n{\n    public function handle(): int\n    {\n        return 2;\n    }\n}\n",
        ),
        (
            "src/D.php",
            "<?php\nclass D\n{\n    public function go(Handler $h, $x): int\n    {\n        $x->handle();\n        return $h->handle();\n    }\n}\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("src/D.php", "handle", 7),
        "candidate(Declared) src/A.php::A.handle, src/Handler.php::Handler.handle"
    );
    assert_eq!(
        fx.lands_at("src/D.php", "handle", 6),
        "candidate(UntypedReceiver) src/A.php::A.handle, src/B.php::B.handle, src/Handler.php::Handler.handle"
    );
    let overrides: Vec<String> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.relation == Relation::Overrides)
        .map(|b| fx.lands(b))
        .collect();
    assert_eq!(overrides, ["src/Handler.php::Handler.handle"]);
}

/// A name that is not written and `call_user_func` are unresolved unknowns, named
/// `*`; a call through a type that declares no such method lands in its `__call`.
#[test]
fn dynamic_names_and_magic_calls_are_unknowns_never_absences() {
    let fx = snapshot(&[
        (
            "src/Ghost.php",
            "<?php\nclass Ghost\n{\n    public function __call(string $n, array $a)\n    {\n        return null;\n    }\n}\n",
        ),
        (
            "src/Other.php",
            "<?php\nclass Other\n{\n    public function boo(): int\n    {\n        return 1;\n    }\n}\n",
        ),
        (
            "src/R.php",
            "<?php\nfunction run(Ghost $g, $o, string $m, string $c)\n{\n    $g->boo();\n    $o->$m();\n    new $c();\n    call_user_func($m);\n    strlen($m);\n}\n",
        ),
    ]);
    let f = "src/R.php";
    assert_eq!(fx.lands_at(f, "boo", 4), "src/Ghost.php::Ghost.__call");
    assert_eq!(fx.lands_at(f, DYNAMIC, 5), "unresolved(Opaque)");
    assert_eq!(fx.at(f, DYNAMIC, 5).relation, Relation::Calls);
    assert_eq!(fx.lands_at(f, DYNAMIC, 6), "unresolved(Opaque)");
    assert_eq!(fx.at(f, DYNAMIC, 6).relation, Relation::Instantiates);
    assert_eq!(fx.lands_at(f, DYNAMIC, 7), "unresolved(Opaque)");
    assert_eq!(fx.lands_at(f, "strlen", 8), "unresolved(Builtin)");
}

/// A type below the one the call is made through may declare the method: the call
/// may run that one, so the `__call` is not the only place it can land.
#[test]
fn a_magic_call_stays_unknown_where_a_subtype_declares_the_method() {
    let fx = snapshot(&[
        (
            "src/Ghost.php",
            "<?php\nclass Ghost\n{\n    public function __call(string $n, array $a)\n    {\n        return null;\n    }\n}\n",
        ),
        (
            "src/Real.php",
            "<?php\nclass Real extends Ghost\n{\n    public function boo(): int\n    {\n        return 1;\n    }\n}\n",
        ),
        (
            "src/R.php",
            "<?php\nfunction run(Ghost $g)\n{\n    return $g->boo();\n}\n",
        ),
    ]);
    assert_eq!(fx.lands_at("src/R.php", "boo", 4), "unresolved(Opaque)");
}

/// `use function` and `use const` bind in their own tables: a class of the same
/// name is not the function.
#[test]
fn function_and_class_imports_do_not_share_a_table() {
    let fx = snapshot(&[
        (
            "src/h.php",
            "<?php\nnamespace H;\n\nfunction slug(string $s): string\n{\n    return $s;\n}\n\nconst MAX = 3;\n",
        ),
        ("src/slug.php", "<?php\nnamespace C;\n\nclass slug\n{\n}\n"),
        (
            "src/p.php",
            "<?php\nnamespace P;\n\nuse function H\\slug;\nuse const H\\MAX;\nuse C\\slug as Slug;\n\nfunction f()\n{\n    slug('x');\n    new Slug();\n}\n",
        ),
    ]);
    let f = "src/p.php";
    assert_eq!(fx.lands_at(f, "slug", 10), "src/h.php::slug");
    assert_eq!(fx.lands_at(f, "Slug", 11), "src/slug.php::slug");
    let imports: Vec<String> = fx.imports_of(f).into_iter().map(|b| fx.lands(b)).collect();
    assert_eq!(
        imports,
        ["src/h.php::slug", "src/h.php::MAX", "src/slug.php::slug"]
    );
}

/// A literal `require` of a file of the repository is a module import; a
/// trait whose `use` renames members leaves the members it may hold unknown.
#[test]
fn a_require_binds_a_file_and_an_adapted_trait_hides_members() {
    let fx = snapshot(&[
        ("lib/a.php", "<?php\nfunction a() {}\n"),
        ("src/b.php", "<?php\nfunction b() {}\n"),
        (
            "src/main.php",
            "<?php\nrequire_once __DIR__ . '/../lib/a.php';\nrequire 'missing.php';\nrequire './b.php';\n",
        ),
        (
            "src/T.php",
            "<?php\ntrait T\n{\n    public function one(): int\n    {\n        return 1;\n    }\n}\n",
        ),
        (
            "src/Z.php",
            "<?php\nclass Z\n{\n    public function two(): int\n    {\n        return 2;\n    }\n}\n",
        ),
        (
            "src/C.php",
            "<?php\nclass C\n{\n    use T { one as two; }\n\n    public function f()\n    {\n        $this->two();\n    }\n}\n",
        ),
    ]);
    let imports: Vec<String> = fx
        .imports_of("src/main.php")
        .into_iter()
        .map(|b| fx.lands(b))
        .collect();
    assert_eq!(
        imports,
        [
            "module lib/a.php",
            "unresolved(External)",
            "module src/b.php"
        ]
    );
    assert_eq!(fx.lands_at("src/C.php", "two", 8), "unresolved(Opaque)");
}

/// The map in `composer.json` finds a class whose `namespace` line is not the
/// one the path states, and not the same-named class of a path it does not map.
#[test]
fn composer_maps_find_the_class_the_path_states() {
    let fx = snapshot(&[
        (
            "composer.json",
            "{\"autoload\": {\"psr-4\": {\"App\\\\\": \"src/\"}}}\n",
        ),
        (
            "src/Billing/Invoice.php",
            "<?php\nclass Invoice\n{\n    public function total(): int\n    {\n        return 1;\n    }\n}\n",
        ),
        (
            "src/Legacy/Invoice.php",
            "<?php\nclass Invoice\n{\n    public function total(): int\n    {\n        return 0;\n    }\n}\n",
        ),
        (
            "src/Cart.php",
            "<?php\nnamespace App;\n\nuse App\\Billing\\Invoice;\n\nclass Cart\n{\n    public function pay(Invoice $i): int\n    {\n        return $i->total();\n    }\n}\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("src/Cart.php", "total", 10),
        "src/Billing/Invoice.php::Invoice.total"
    );
}

/// An enum's cases and constants are read through the enum, not through another
/// enum that has the same names; its built-in statics are the language's, not a
/// `from` another enum declares.
#[test]
fn enum_cases_and_constants_are_reads() {
    let fx = snapshot(&[
        (
            "src/Status.php",
            "<?php\nenum Status: string\n{\n    case Active = 'a';\n    const FALLBACK = self::Active;\n}\n",
        ),
        (
            "src/Mode.php",
            "<?php\nenum Mode: string\n{\n    case Active = 'm';\n    const FALLBACK = self::Active;\n\n    public static function from(string $v): self\n    {\n        return self::Active;\n    }\n}\n",
        ),
        (
            "src/U.php",
            "<?php\nfunction f()\n{\n    Status::Active;\n    Status::FALLBACK;\n    Status::from('a');\n}\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("src/U.php", "Active", 4),
        "src/Status.php::Status.Active"
    );
    assert_eq!(fx.at("src/U.php", "Active", 4).relation, Relation::Reads);
    assert_eq!(
        fx.lands_at("src/U.php", "FALLBACK", 5),
        "src/Status.php::Status.FALLBACK"
    );
    assert_eq!(fx.lands_at("src/U.php", "from", 6), "unresolved(Builtin)");
}
