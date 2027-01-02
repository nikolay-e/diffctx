//! The Python resolver on real git repositories: every Python case of the impact
//! and symbol corpus read by the callers it expects, and the shapes of the issues
//! the resolver was written for. The expectations come from the case files and
//! from reading each fixture; nothing here runs diffctx to learn an answer.
//! The corpus judge is `resolve_corpus`: a caller that is itself a changed
//! definition may be listed or left out (cases disagree whether the engine lists
//! it; the resolver must find it).

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_resolve::resolve::{
    Binding, CandidateReason, EvidenceKind, PythonResolver, Relation, Resolution, UnresolvedReason,
};
use diffctx_snapshot::snapshot::{RangeSpec, Side};
use resolve_corpus::{Lookup, Profile, Reading, evidence};
use snapshot_fixture::Repo;

type Fixture = resolve_corpus::Fixture<PythonResolver>;

const PROFILE: Profile<PythonResolver> = Profile {
    lang: "python",
    min_cases: 443,
    min_green: 226,
    min_judged: 226,
    red: RED,
    open: PythonResolver::open,
    reading: Reading {
        typed: false,
        declared: false,
        overloads: false,
        qualified: true,
        lookup: Lookup::Dotted,
    },
};

fn snapshot(files: &[(&str, &str)]) -> Fixture {
    resolve_corpus::snapshot(&PROFILE, files)
}

fn open(repo: Repo, range: RangeSpec) -> Fixture {
    Fixture::open(&PROFILE, repo, range)
}

/// The Python cases the resolver cannot answer yet, each with the reason (held both
/// ways by `resolve_corpus::run`).
const THROUGH_A_VARIABLE: &str = "the module file reads what its variable holds, and a function \
     calls the variable: the resolver binds both steps, and the answer joins them";

const RED: &[(&str, &str)] = &[
    (
        "impact/python/fj606_a_renamed_function_is_still_called_from_another_project",
        "fj#606: the caller is the removal side's: it keeps the name the change withdrew, and the \
         resolver reads the head, where that name reaches nothing",
    ),
    (
        "impact/python/py_a_class_rebound_to_a_function_is_not_what_a_later_call_builds",
        "fj#524: the answer names the variable whose value the read is; the resolver gives a read \
         made at module level to the module",
    ),
    (
        "impact/python/py_a_dropped_reexport_names_the_file_that_imports_it",
        "fj#559: the caller is the removal side's: the base binds it through the export the change \
         withdrew, and the resolver reads the head, where the name reaches nothing",
    ),
    (
        "impact/python/py_a_dropped_star_reexport_names_the_file_that_imports_a_name_of_it",
        "fj#559: the caller is the removal side's: the base binds it through the export the change \
         withdrew, and the resolver reads the head, where the name reaches nothing",
    ),
    (
        "impact/python/py_a_name_dropped_from_all_names_the_star_importer",
        "fj#559: the caller is the removal side's: the base binds it through the export the change \
         withdrew, and the resolver reads the head, where the name reaches nothing",
    ),
    (
        "impact/python/py_removed_property_read_in_the_middle_of_an_untyped_chain_is_a_candidate",
        "the candidate is the removal side's: a read through a receiver nothing types is `UntypedRead` for the resolver, and decide() names the surviving read of a removed member's name as a possible use; no binding states it",
    ),
    (
        "impact/python/py_removed_property_read_through_an_external_call_result_is_a_candidate",
        "the candidate is the removal side's: a read through the result of a call into outside \
         code is `UntypedRead` for the resolver, and decide() names the surviving read of a \
         removed member's name as a possible use; no binding states it",
    ),
    (
        "impact/python/py_removed_field_lists_its_readers_only",
        "gh#400: the AppSettings() construction is reported as a caller of a class whose removed \
         field no construction passed",
    ),
    (
        "impact/python/py_removed_defaulted_field_reaches_no_construction_site",
        "gh#400: the resolver binds every construction of the class; which of them a removed \
         field reaches is decided over its argument list, in the answer",
    ),
    (
        "impact/python/py_removed_field_passed_by_a_construction_keeps_that_site",
        "gh#400: as above, the construction that does not pass the removed field is bound too",
    ),
    (
        "impact/python/py_removed_defaulted_field_passed_by_position_or_splat_keeps_those_sites",
        "gh#400: the resolver binds every construction of the class; which of them a removed \
         field reaches is decided over its argument list, in the answer",
    ),
    (
        "impact/python/py_removed_middle_field_with_a_typed_reader_is_named_as_removed",
        "the untyped reader's candidate is the removal side's: a read through a receiver nothing \
         types is `UntypedRead` for the resolver, and decide() names the surviving read of a \
         removed member's name as a possible use; no binding states it",
    ),
    (
        "impact/python/py_pytest_fixture_is_used_by_the_tests_that_name_it",
        "gh#401: a fixture is used by naming it as a parameter; that is a framework model \
         (wave 7), not a binding the code states",
    ),
    (
        "impact/python/py_deleted_module_nothing_imports_lists_no_field_as_too_common_to_trace",
        "fj#151: the claim is the removed-field sweep's (`unknowns: {}`: a deleted module nothing \
         imports owes no word-count hedge for the common names of its fields), not a binding; the \
         engine answers it (`no importers`), the resolver binds no use to a deleted module's \
         fields",
    ),
    (
        "symbol/python/py_module_name_is_a_definition_and_its_importers_are_resolved",
        "gh#710: the symbol answer names the module file as the definition of a module name and \
         its importers as resolved; the resolver resolves the import to the module \
         (`Resolution::Module`) but holds no definition for a module",
    ),
    (
        "impact/python/gh293_fetch_call_site_links_to_the_route_handler_it_hits",
        "gh#293: a client `fetch` of a route path is a cross-language link to the handler that no \
         Python binding states; no resolver nor channel links them yet",
    ),
    (
        "symbol/python/gh482_dict_key_readers_across_languages_are_listed",
        "gh#482: a read of a dict key (`v[\"tone\"]`, `.get(\"verdict\")`, `s.verdict`) binds to \
         the function that builds the dict in no resolver; only the unrelated function of that \
         name is listed",
    ),
    (
        "symbol/python/gh708_keyword_argument_binds_the_callee_parameter",
        "gh#708: the callee that stands for a keyword-bound parameter is named by the symbol \
         answer (keyword_binding); a parameter is no definition of the resolver's facts",
    ),
    (
        "symbol/python/gh708_keyword_follows_the_import_when_two_modules_define_the_callee",
        "gh#708: as above, the symbol answer names the imported callee, not the resolver",
    ),
    (
        "symbol/python/gh708_parameter_is_the_definition_when_only_a_keyword_names_it",
        "gh#708: as above, the symbol answer names the callee, not the resolver",
    ),
    (
        "symbol/python/gh718_loop_variable_over_an_annotated_list_is_typed",
        "gh#718: a loop variable over a `list[Frame]` attribute stays untyped, so its reads are \
         not resolved to the member",
    ),
    (
        "symbol/python/gh718_loop_variable_over_an_annotated_list_is_an_unlanded_read",
        "gh#718: a loop variable over a `list[Frame]` attribute stays untyped, so its reads are \
         not resolved to the member; the resolver names no definition for the queried \
         `Frame.last_instruction`, and the unlanded-read gap the case pins is the answer's",
    ),
    (
        "impact/python/py_base_handed_to_type_is_reached_by_a_constructor_change",
        "the answer's use of the class handed to `type(...)` sits in the building function; the \
         resolver reports it at the file",
    ),
    (
        "impact/python/py_class_assigned_then_called_through_a_parameter_is_reached_by_a_constructor_change",
        "the answer's use of the assigned class sits in the building function; the resolver \
         reports it at the file",
    ),
    (
        "impact/python/py_class_method_building_cls_possibly_reaches_a_subclass_constructor",
        "the resolver reads the subclass name beside the `cls(...)` call as one more resolved use \
         that the answer folds into its hedge",
    ),
    (
        "impact/python/py_inherited_constructor_is_reached_by_the_subclass_construction",
        "a subclass construction reaches the inherited constructor in the engine's answer; the \
         resolver binds no call to it",
    ),
    (
        "impact/python/py_nested_def_in_a_test_names_its_enclosing_test",
        "the resolver gives a call made in a def nested in a test to the nested def, where the \
         case names the enclosing test",
    ),
    (
        "impact/python/py_subscripted_generic_instantiation_is_reached_by_a_constructor_change",
        "a subscripted generic call is an instantiation in the engine's answer; the resolver \
         reports a use passed as a value",
    ),
    (
        "symbol/python/py_local_function_read_where_no_use_is_stated_stays_open",
        "a nested function is no definition the resolver holds, so its read where no use is \
         stated binds nothing",
    ),
    (
        "symbol/python/py_nested_decorator_shadowing_a_module_decorator_is_answered_too",
        "the symbol answer lists the locals that share a name with a definition \
         (`sibling_locals`); the resolver holds the module-level `dec` only",
    ),
    (
        "symbol/python/py_nested_function_shadowing_a_module_function_is_answered_too",
        "the symbol answer lists the locals that share a name with a definition \
         (`sibling_locals`); the resolver holds the module-level `helper` only",
    ),
    (
        "symbol/python/py_same_named_nested_functions_of_two_scopes_are_both_answered",
        "the symbol answer lists the locals that share a name with a definition \
         (`sibling_locals`); the resolver holds the returned `helper` only",
    ),
    (
        "symbol/python/py_super_init_call_in_a_subclass_constructor_is_a_caller_of_the_base_constructor",
        "the symbol answer reports a constructor as its class and its `super().__init__()` \
         callers; the resolver binds no call to the class",
    ),
    (
        "impact/python/py_class_attribute_read_through_a_bound_module_alias_names_the_innermost_definition",
        "a read in a module-level assignment belongs to the variable it binds in the answer (`pkg/use.py::DEFAULTS`); the resolver gives it to the module",
    ),
    (
        "impact/python/py_module_alias_of_a_member_then_attribute_read",
        "a read in a module-level assignment belongs to the variable it binds in the answer (`pkg/use.py::fetch`); the resolver gives it to the module",
    ),
    (
        "impact/python/fj253_metaclass_method_called_on_the_class_may_build_it",
        "the resolver answers `Model.create()` as a resolved read of the class, which is true at its layer; the candidate instantiation through a metaclass method is the impact layer's fj#253 rule, no binding states it",
    ),
    (
        "impact/python/py_main_guard_of_another_file_is_a_caller",
        "the resolver records no relation for the call under the `__main__` guard; the impact answer names the script through its entry-point rule",
    ),
    (
        "impact/python/mutx_py_removed_function_called_from_a_main_guard_of_another_file_is_a_stranded_caller",
        "as for `py_main_guard_of_another_file_is_a_caller`: the script's guard calls the name its import binds, and the impact layer names it a stranded caller by the same entry-point rule (fj#507)",
    ),
    (
        "impact/python/py_removed_defaulted_field_construction_arguments_are_read_by_their_text",
        "every build() instantiates `Item`, which is true at the resolver's layer; keeping only the constructions whose arguments can fill the removed field is the impact layer's removed-field rule",
    ),
    (
        "impact/python/py_removed_field_defaults_are_told_from_other_calls_in_the_class_body",
        "build() instantiates `Counted`, which is true at the resolver's layer; telling a field default from another call in the class body is the impact layer's removed-field rule",
    ),
    (
        "impact/python/py_two_removed_defaulted_fields_keep_the_constructions_that_pass_either",
        "every build() instantiates `Item`, which is true at the resolver's layer; keeping only the constructions that pass a removed field is the impact layer's removed-field rule",
    ),
    (
        "impact/python/py_type_alias_value_change_lists_only_the_annotations_a_framework_may_run",
        "the resolver relates no annotation to a module-level `TypeAlias`; which annotations run (a class body, a decorated function, a file importing pydantic) is the impact layer's fold",
    ),
    (
        "impact/python/py_removed_defaulted_field_written_with_brackets_keeps_only_the_sites_naming_it",
        "every build() instantiates `Item`, which is true at the resolver's layer; keeping only the constructions that name the removed field is the impact layer's removed-field rule",
    ),
    (
        "symbol/python/py_module_imported_inside_a_function_names_that_function",
        "the queried symbol is a module: the symbol answer names its file as the definition; the resolver has no definition for a module",
    ),
    (
        "impact/python/py_removed_override_keeps_a_caller_in_a_file_the_range_changed_elsewhere",
        "the resolver binds `b.m()` to the inherited `A.m` the head holds and relates nothing to the removed override; keeping the caller of the removed `B.m` as a candidate is the impact layer's removed-row rule",
    ),
    (
        "impact/python/g25_two_statements_on_one_line_name_the_cell_that_calls",
        "the resolver scopes a module-level statement to the module; the cell that calls is the answer's, chosen by the bytes of the statement that holds the use",
    ),
    (
        "impact/python/py_class_field_lifted_with_its_value_into_a_new_base_moves_no_field",
        "which rows a field lifted into a new base moves is the pipeline's change judgement over the definitions; the resolver binds no row",
    ),
    (
        "impact/python/mut_a_changed_constructor_of_a_changed_class_keeps_the_super_call_a_caller",
        "a subclass is a type use of its base, which the untyped suite does not list, and its \
         `super().__init__()` is no call the resolver binds to the class: the callers of a changed \
         constructor are the impact layer's rule",
    ),
    (
        "symbol/python/mut_a_nested_def_of_the_same_name_is_defined_by_itself_not_by_its_enclosing_def",
        "the symbol answer lists the locals that share a name with a definition \
         (`sibling_locals`); the resolver holds the module-level `handler` of each file only",
    ),
    (
        "symbol/python/py_local_function_beside_a_nested_method_of_its_name_is_complete",
        "the resolver holds the nested method `K.helper` under the queried name; the symbol \
         answer tells that declaration from the local `helper` and lists the local",
    ),
    (
        "symbol/python/mut_package_named_inside_a_submodule_import_path_stays_a_textual_candidate",
        "the queried symbol is a package: the symbol answer names its `__init__.py` as the \
         definition; the resolver has no definition for a module",
    ),
    (
        "impact/python/py_removed_defaulted_field_of_an_undecorated_class_keeps_the_class_row",
        "whether a removed field of an undecorated class leaves the class row is the pipeline's judgement of the construction; the resolver binds every construction",
    ),
    (
        "impact/python/py_a_def_under_global_is_possibly_what_the_module_name_calls",
        THROUGH_A_VARIABLE,
    ),
    (
        "impact/python/py_a_global_reset_to_none_keeps_the_caller_complete",
        THROUGH_A_VARIABLE,
    ),
    (
        "impact/python/py_a_local_def_named_like_a_module_variable_keeps_its_caller_complete",
        THROUGH_A_VARIABLE,
    ),
    (
        "impact/python/py_a_local_named_like_a_module_variable_keeps_its_caller_complete",
        THROUGH_A_VARIABLE,
    ),
    (
        "impact/python/py_a_module_variable_bound_once_keeps_its_caller_complete",
        THROUGH_A_VARIABLE,
    ),
    (
        "impact/python/py_global_rebound_by_a_def_keeps_the_calls_of_the_first_target_open",
        THROUGH_A_VARIABLE,
    ),
    (
        "impact/python/py_global_rebound_by_an_import_keeps_the_calls_of_the_new_target_open",
        THROUGH_A_VARIABLE,
    ),
    (
        "impact/python/py_module_twins_that_bind_one_name_to_two_functions_keep_the_calls_open",
        THROUGH_A_VARIABLE,
    ),
    (
        "symbol/python/fj437_a_global_that_is_only_read_is_read_not_written",
        "fj#437: a `global` statement is stated as a write, which is how a name bound by a `def` or \
         an import under it is known to move; the answer drops the one no assignment follows",
    ),
];

#[test]
fn the_python_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

/// gh#353: an attribute name binds across packages only when something links
/// the two; a read through an untyped receiver is any object's.
#[test]
fn attribute_names_do_not_bind_across_packages() {
    let fx = snapshot(&[
        (
            "pkg_b/src/bot.py",
            "class Bot:\n    def message(self, update):\n        return update\n\n    def callback(self, query):\n        return query\n",
        ),
        (
            "pkg_a/src/runtime.py",
            "def main(update, query, sent):\n    text = update.message\n    sent.callback(query)\n    return text\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("pkg_a/src/runtime.py", "message", 2),
        "unresolved(UntypedRead)"
    );
    assert_eq!(
        fx.lands_at("pkg_a/src/runtime.py", "callback", 3),
        "unresolved(NoCandidates)"
    );
}

/// gh#425: `Any` states no type, so the call is a candidate among every method
/// of the name; a receiver built by a factory annotated `-> "Model"` is that
/// class, resolved, and the other class with a `generate` is not.
#[test]
fn any_typed_receivers_are_candidates_and_factory_built_ones_are_resolved() {
    let fx = snapshot(&[
        (
            "models/model.py",
            "class Model:\n    @classmethod\n    async def from_config(cls, cfg) -> \"Model\":\n        return cls()\n\n    async def generate(self, prompt):\n        return prompt\n",
        ),
        (
            "workflow/nodes.py",
            "from typing import Any\n\n\nclass Research:\n    async def _research(self, key: str, model: Any, prompt: str):\n        return await model.generate(prompt)\n",
        ),
        (
            "models/other.py",
            "class Stranger:\n    def generate(self, prompt):\n        return None\n",
        ),
        (
            "tests/test_model.py",
            "from models.model import Model\n\n\nasync def test_search():\n    model = await Model.from_config({})\n    assert await model.generate(\"q\")\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("workflow/nodes.py", "generate", 6),
        "candidate(AnyReceiver) models/model.py::Model.generate, models/other.py::Stranger.generate"
    );
    let built = fx.at("tests/test_model.py", "generate", 6);
    assert_eq!(fx.lands(built), "models/model.py::Model.generate");
    assert_eq!(evidence(built).0, EvidenceKind::FactoryReturn);
    assert_eq!(built.relation, Relation::Calls);
}

/// gh#503, in Python: a module constant read by a function of its own file is
/// read, resolved, at the line of the read, and a same-named constant of another
/// module is not.
#[test]
fn a_module_constant_read_by_its_own_functions_is_resolved() {
    let fx = snapshot(&[
        (
            "panel.py",
            "import re\n\nPANEL_LINE = re.compile(\"Mixer panel:\")\nPANEL_KEYS = {\"tone\", \"mix\"}\n\n\ndef knobs(line):\n    return PANEL_LINE.match(line) and len(PANEL_KEYS)\n",
        ),
        (
            "other.py",
            "PANEL_LINE = \"other\"\n\n\ndef own():\n    return PANEL_LINE.upper()\n",
        ),
    ]);
    let head = fx.at("panel.py", "PANEL_LINE", 8);
    assert_eq!(head.relation, Relation::Reads);
    assert_eq!(fx.lands(head), "panel.py::PANEL_LINE");
    let keys = fx.at("panel.py", "PANEL_KEYS", 8);
    assert_eq!(keys.relation, Relation::Reads);
    assert_eq!(fx.lands(keys), "panel.py::PANEL_KEYS");
    assert_eq!(
        fx.lands_at("other.py", "PANEL_LINE", 5),
        "other.py::PANEL_LINE"
    );
}

/// gh#636: the name of a keyword argument is no reference, the call that is its
/// value is; a relative import lands on the sibling module.
#[test]
fn a_call_as_the_value_of_a_same_named_keyword_is_a_call() {
    let fx = snapshot(&[
        ("pkg/__init__.py", ""),
        (
            "pkg/agree.py",
            "def agreement(night, values):\n    return {\"night\": night, \"n\": len(values)}\n",
        ),
        (
            "pkg/types.py",
            "from dataclasses import dataclass\n\n\n@dataclass\nclass Report:\n    agreement: dict\n",
        ),
        (
            "pkg/service.py",
            "from .agree import agreement\nfrom .types import Report\n\n\ndef build(night, values):\n    return Report(\n        agreement=agreement(\n            night=night,\n            values=values,\n        ),\n    )\n",
        ),
    ]);
    let call = fx.at("pkg/service.py", "agreement", 7);
    assert_eq!(call.relation, Relation::Calls);
    assert_eq!(fx.lands(call), "pkg/agree.py::agreement");
    assert_eq!(evidence(call).0, EvidenceKind::ImportedName);
    let made = fx.at("pkg/service.py", "Report", 6);
    assert_eq!(made.relation, Relation::Instantiates);
    assert_eq!(fx.lands(made), "pkg/types.py::Report");
    let same_named: Vec<&Binding> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.file.as_str() == "pkg/service.py" && b.name.as_str() == "agreement")
        .filter(|b| b.relation != Relation::Imports)
        .collect();
    assert_eq!(same_named.len(), 1, "{same_named:#?}");
}

/// gh#677: a call through the module is the module's function, whatever the
/// calling function is named.
#[test]
fn a_module_qualified_call_inside_a_same_named_function_is_the_modules() {
    let fx = snapshot(&[
        ("pkg/__init__.py", ""),
        (
            "pkg/store.py",
            "def reviews(conn):\n    return conn.fetch()\n",
        ),
        (
            "pkg/api.py",
            "from pkg import store\n\n\ndef reviews(conn):\n    return {\"reviews\": store.reviews(conn)}\n\n\ndef today(conn):\n    return store.reviews(conn)[0]\n",
        ),
    ]);
    let wrapped = fx.at("pkg/api.py", "reviews", 5);
    assert_eq!(fx.lands(wrapped), "pkg/store.py::reviews");
    assert_eq!(evidence(wrapped).0, EvidenceKind::ModuleAttribute);
    assert_eq!(
        fx.lands_at("pkg/api.py", "reviews", 9),
        "pkg/store.py::reviews"
    );
    let api = fx
        .head
        .definitions()
        .iter()
        .find(|d| d.file.as_str() == "pkg/api.py" && d.key.local.name.as_str() == "reviews")
        .expect("api.reviews");
    assert!(
        fx.head.references_to(&api.key).is_empty(),
        "nothing calls api.reviews"
    );
}

/// gh#696: a model's fields are members of its class, not unresolved callees;
/// what the class derives from outside the repository is not an unknown.
#[test]
fn model_fields_are_members_of_their_class() {
    let fx = snapshot(&[(
        "app.py",
        "from pydantic import BaseModel\n\n\nclass Order(BaseModel):\n    url: str\n    title: str\n    channel: str = \"\"\n\n\nclass Reply(BaseModel):\n    url: str\n    title: str\n    verdict: str\n\n\ndef handle(order: Order) -> Reply:\n    return Reply(url=order.url, title=order.title, verdict=\"kept\")\n",
    )]);
    assert_eq!(fx.lands_at("app.py", "url", 17), "app.py::Order.url");
    assert_eq!(fx.lands_at("app.py", "title", 17), "app.py::Order.title");
    let made = fx.at("app.py", "Reply", 17);
    assert_eq!(made.relation, Relation::Instantiates);
    assert_eq!(fx.lands(made), "app.py::Reply");
    let unknown: Vec<String> = fx
        .head
        .bindings()
        .iter()
        .filter(
            |b| matches!(&b.resolution, Resolution::Unresolved { reason } if reason.is_unknown()),
        )
        .map(|b| format!("{} line {}: {}", b.name, b.site.lines.0, fx.lands(b)))
        .collect();
    assert!(unknown.is_empty(), "{unknown:#?}");
}

/// fj#106, in Python: a dynamic import by a literal lands on the module, relative
/// to the package of the importing file.
#[test]
fn a_literal_dynamic_import_lands_on_its_module() {
    let fx = snapshot(&[
        ("pkg/__init__.py", ""),
        ("pkg/card.py", "def render():\n    return \"old\"\n"),
        ("card.py", "def render():\n    return \"top\"\n"),
        (
            "pkg/app.py",
            "import importlib\n\n\ndef card():\n    return importlib.import_module(\".card\", __package__)\n",
        ),
    ]);
    let dynamic: Vec<&Binding> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.file.as_str() == "pkg/app.py" && b.relation == Relation::Imports)
        .collect();
    let landed: Vec<(String, EvidenceKind)> = dynamic
        .iter()
        .filter(|b| matches!(b.resolution, Resolution::Module { .. }))
        .map(|b| (fx.lands(b), evidence(b).0))
        .collect();
    assert_eq!(
        landed,
        [(
            "module pkg/card.py".to_string(),
            EvidenceKind::DynamicImport
        )],
        "{dynamic:#?}"
    );
}

/// A project reaches another through a declared dependency and no other way:
/// the same import lands in one project and nowhere in the other.
#[test]
fn imports_cross_a_project_root_only_through_a_declared_dependency() {
    let fx = snapshot(&[
        (
            "lib/pyproject.toml",
            "[project]\nname = \"lib\"\nversion = \"0.1.0\"\n",
        ),
        ("lib/src/lib/__init__.py", ""),
        ("lib/src/lib/tools.py", "def helper():\n    return 1\n"),
        (
            "user/pyproject.toml",
            "[project]\nname = \"user\"\nversion = \"0.1.0\"\ndependencies = [\"lib\"]\n\n[tool.uv.sources]\nlib = { path = \"../lib\" }\n",
        ),
        (
            "user/src/user/main.py",
            "from lib.tools import helper\n\n\ndef run():\n    return helper()\n",
        ),
        (
            "stray/pyproject.toml",
            "[project]\nname = \"stray\"\nversion = \"0.1.0\"\n",
        ),
        (
            "stray/src/stray/main.py",
            "from lib.tools import helper\n\n\ndef run():\n    return helper()\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("user/src/user/main.py", "helper", 5),
        "lib/src/lib/tools.py::helper"
    );
    assert_eq!(
        fx.lands_at("stray/src/stray/main.py", "helper", 5),
        "unresolved(External)"
    );
}

/// A name takes the route of the `__init__` that re-exports it, and the route is
/// the evidence; the `__init__`'s own import is a re-export, not a use.
#[test]
fn a_reexport_is_followed_and_named_in_the_evidence() {
    let fx = snapshot(&[
        ("pkg/__init__.py", "from .core import run\n"),
        ("pkg/core.py", "def run():\n    return 1\n"),
        ("pkg/legacy.py", "def run():\n    return 0\n"),
        (
            "app.py",
            "from pkg import run\n\n\ndef go():\n    return run()\n",
        ),
    ]);
    let call = fx.at("app.py", "run", 5);
    assert_eq!(fx.lands(call), "pkg/core.py::run");
    assert_eq!(
        evidence(call),
        (
            EvidenceKind::ImportedName,
            vec!["pkg/__init__.py".to_string()]
        )
    );
    let offered: Vec<&Binding> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.file.as_str() == "pkg/__init__.py")
        .collect();
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].relation, Relation::Reexports);
    assert_eq!(fx.lands(offered[0]), "pkg/core.py::run");
}

/// `self` finds the class's own member, then its bases'; `super()` starts at the
/// bases; a method that replaces a base's is an override.
#[test]
fn self_super_and_overrides_follow_the_bases() {
    let fx = snapshot(&[(
        "shapes.py",
        "class Base:\n    def run(self):\n        return self.helper()\n\n    def helper(self):\n        return 1\n\n\nclass Child(Base):\n    def run(self):\n        return super().run() + self.helper()\n",
    )]);
    let own = fx.at("shapes.py", "helper", 3);
    assert_eq!(fx.lands(own), "shapes.py::Base.helper");
    assert_eq!(evidence(own).0, EvidenceKind::SelfReceiver);
    let inherited = fx.at("shapes.py", "helper", 11);
    assert_eq!(fx.lands(inherited), "shapes.py::Base.helper");
    assert_eq!(evidence(inherited).0, EvidenceKind::Inherited);
    let up = fx.at("shapes.py", "run", 11);
    assert_eq!(fx.lands(up), "shapes.py::Base.run");
    assert_eq!(evidence(up).0, EvidenceKind::SuperCall);
    let overrides: Vec<&Binding> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.relation == Relation::Overrides)
        .collect();
    assert_eq!(overrides.len(), 1, "{overrides:#?}");
    assert_eq!(fx.lands(overrides[0]), "shapes.py::Base.run");
}

/// A base nothing in the file binds may be any class of the repository with
/// its name (fj#250): the class whose constructor runs and the member found
/// there are candidates whose import was not resolved, never a resolved
/// target, and a class of another name that has the member is none. A base an import binds still
/// resolves to the one class it names.
#[test]
fn a_base_nothing_binds_offers_the_classes_of_its_name_as_candidates() {
    let animal = "class Animal:\n    def __init__(self, name):\n        self.name = name\n\n    def speak(self):\n        return self.name\n";
    let fx = snapshot(&[
        ("zoo/__init__.py", ""),
        ("zoo/animal.py", animal),
        ("farm/__init__.py", ""),
        ("farm/animal.py", animal),
        (
            "zoo/robot.py",
            "class Robot:\n    def __init__(self, name):\n        self.name = name\n\n    def speak(self):\n        return 0\n",
        ),
        (
            "zoo/dog.py",
            "class Dog(Animal):\n    pass\n\n\ndef adopt():\n    rex = Dog(\"rex\")\n    return rex.speak()\n",
        ),
        (
            "zoo/cat.py",
            "from zoo.animal import Animal\n\n\nclass Cat(Animal):\n    pass\n\n\ndef adopt():\n    tom = Cat(\"tom\")\n    return tom.speak()\n",
        ),
    ]);
    assert_eq!(
        all_at(&fx, "zoo/dog.py", "Dog", 6),
        [
            "candidate(ImportUnresolved) farm/animal.py::Animal, zoo/animal.py::Animal",
            "zoo/dog.py::Dog",
        ]
    );
    assert_eq!(
        fx.lands_at("zoo/dog.py", "speak", 7),
        "candidate(ImportUnresolved) farm/animal.py::Animal.speak, zoo/animal.py::Animal.speak"
    );
    assert_eq!(
        all_at(&fx, "zoo/cat.py", "Cat", 9),
        ["zoo/animal.py::Animal", "zoo/cat.py::Cat"]
    );
    assert_eq!(
        fx.lands_at("zoo/cat.py", "speak", 10),
        "zoo/animal.py::Animal.speak"
    );
}

/// Every binding of `name` on `line` of `file`, imports apart, as the lines
/// `lands` writes, sorted.
fn all_at(fx: &Fixture, file: &str, name: &str, line: u32) -> Vec<String> {
    let mut lands: Vec<String> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| {
            b.file.as_str() == file
                && b.name.as_str() == name
                && b.site.lines.0 == line
                && !matches!(b.relation, Relation::Imports | Relation::Reexports)
        })
        .map(|b| fx.lands(b))
        .collect();
    lands.sort();
    lands
}

/// A base class that reads `self.x` reads, in a subclass that defines `x`, the
/// subclass's: found on the class itself it is resolved, and any subclass that
/// replaces it is a possible reader's target. The verdict of a changed subclass
/// attribute then has a reader and is not claimed unused (rich `956bfa5f`: the
/// `highlights` of `ReprHighlighter`, read by `RegexHighlighter.highlight`).
#[test]
fn a_base_class_read_through_self_may_reach_every_subclass_definition() {
    let fx = snapshot(&[(
        "hl.py",
        "class Base:\n    highlights = []\n\n    def run(self):\n        for h in self.highlights:\n            print(h)\n        return self.render()\n\n    def render(self):\n        return 1\n\n\nclass Child(Base):\n    highlights = [\"a\"]\n\n    def render(self):\n        return 2\n\n\nclass Grandchild(Child):\n    highlights = [\"b\"]\n\n\nclass Other:\n    highlights = [\"c\"]\n",
    )]);
    // Never resolved to a subclass, and never to a class that is no subclass.
    assert_eq!(
        all_at(&fx, "hl.py", "highlights", 5),
        [
            "candidate(Dispatch) hl.py::Child.highlights, hl.py::Grandchild.highlights",
            "hl.py::Base.highlights",
        ]
    );
    assert_eq!(
        all_at(&fx, "hl.py", "render", 7),
        [
            "candidate(Dispatch) hl.py::Child.render",
            "hl.py::Base.render"
        ]
    );
    let candidates: Vec<&Binding> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| {
            matches!(
                b.resolution,
                Resolution::Candidate {
                    reason: CandidateReason::Dispatch,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(candidates.len(), 2, "{candidates:#?}");
}

/// `cls.x` in a class method is the same read, and a write through `self` is
/// no read of any subclass.
#[test]
fn a_classmethod_read_and_a_write_through_the_receiver() {
    let fx = snapshot(&[(
        "k.py",
        "class Maker:\n    kind = \"x\"\n\n    @classmethod\n    def make(cls):\n        return cls.kind\n\n    def reset(self):\n        self.kind = \"z\"\n\n\nclass SubMaker(Maker):\n    kind = \"y\"\n",
    )]);
    assert_eq!(
        all_at(&fx, "k.py", "kind", 6),
        [
            "candidate(Dispatch) k.py::SubMaker.kind",
            "k.py::Maker.kind"
        ]
    );
    let writes: Vec<String> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.relation == Relation::Writes)
        .map(|b| fx.lands(b))
        .collect();
    assert!(
        writes.contains(&"k.py::Maker.kind".to_string()),
        "{writes:?}"
    );
    assert!(writes.iter().all(|w| !w.contains("Dispatch")), "{writes:?}");
}

/// A call through an untyped receiver is a candidate within a package and
/// nothing between loose scripts; a parameter that shadows a function is no use
/// of it; a script's guard is flagged.
#[test]
fn untyped_calls_candidates_locals_and_script_guards() {
    let fx = snapshot(&[
        ("shop/__init__.py", ""),
        (
            "shop/pricing.py",
            "class Cart:\n    def total(self):\n        return 0\n",
        ),
        (
            "shop/checkout.py",
            "def charge(cart):\n    return cart.total()\n",
        ),
        (
            "tools/device.py",
            "class Device:\n    def call(self):\n        return 0\n",
        ),
        (
            "tools/migrate.py",
            "def fixture(client):\n    return client.call()\n\n\ndef prompt(text):\n    return text\n\n\ndef ask(prompt):\n    return prompt(1)\n\n\nif __name__ == \"__main__\":\n    fixture(None)\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("shop/checkout.py", "total", 2),
        "candidate(UntypedReceiver) shop/pricing.py::Cart.total"
    );
    assert_eq!(
        fx.lands_at("tools/migrate.py", "call", 2),
        "unresolved(NoCandidates)"
    );
    assert_eq!(
        fx.lands_at("tools/migrate.py", "prompt", 10),
        "unresolved(Local)"
    );
    let guarded = fx.at("tools/migrate.py", "fixture", 14);
    assert!(guarded.entry_guard);
    assert_eq!(fx.lands(guarded), "tools/migrate.py::fixture");
    assert!(!fx.at("tools/migrate.py", "call", 2).entry_guard);
}

/// A definition under `if TYPE_CHECKING:` is a twin of the real one; the name is
/// the real one, and a star import offers the module's public names.
#[test]
fn twins_stand_behind_the_primary_and_star_imports_offer_public_names() {
    let fx = snapshot(&[
        (
            "twin.py",
            "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    def convert(x: int) -> int: ...\n\n\ndef convert(x):\n    return x\n\n\ndef use():\n    return convert(1)\n",
        ),
        (
            "wide.py",
            "def shown():\n    return 1\n\n\ndef _hidden():\n    return 2\n",
        ),
        (
            "user.py",
            "from wide import *\n\n\ndef go():\n    return shown() + _hidden()\n",
        ),
    ]);
    let call = fx.at("twin.py", "convert", 12);
    match &call.resolution {
        Resolution::Resolved { target, .. } => assert_eq!(target.local.disambig, None),
        other => panic!("{other:?}"),
    }
    let shown = fx.at("user.py", "shown", 5);
    assert_eq!(fx.lands(shown), "wide.py::shown");
    assert_eq!(evidence(shown).0, EvidenceKind::StarImport);
    assert_eq!(
        fx.lands_at("user.py", "_hidden", 5),
        "unresolved(NoBinding)"
    );
}

/// `with Cls(...) as v` binds `v` to an instance of the class, also when the
/// arguments span lines; a class of a package outside the repository is not a
/// class of it, and its `v` is nobody's receiver.
#[test]
fn a_with_target_is_an_instance_of_the_call() {
    let fx = snapshot(&[
        ("server/src/srv/__init__.py", ""),
        (
            "server/src/srv/app.py",
            "class Server:\n    def call_tool(self, name):\n        return name\n",
        ),
        (
            "server/tests/test_ctx.py",
            "from srv.app import Server\n\n\ndef test_in_context():\n    with Server() as srv:\n        result = srv.call_tool(\"echo\")\n    assert result\n\n\ndef test_wrapped():\n    with Server(\n        1,\n    ) as srv:\n        return srv.call_tool(\"echo\")\n",
        ),
        (
            "client/run.py",
            "from mcp import ClientSession\n\n\nasync def ask(read, write):\n    async with ClientSession(read, write) as session:\n        return await session.call_tool(\"x\")\n",
        ),
    ]);
    for line in [6, 14] {
        assert_eq!(
            fx.lands_at("server/tests/test_ctx.py", "call_tool", line),
            "server/src/srv/app.py::Server.call_tool"
        );
    }
    assert_eq!(
        fx.lands_at("client/run.py", "call_tool", 6),
        "unresolved(External)"
    );
}

/// A `tests/` or `test/` directory is run from its parent, and from the parent's
/// `src/` layout; a module of another directory of the same name is not reached.
#[test]
fn a_test_suite_imports_from_the_directory_above_it() {
    let fx = snapshot(&[
        ("tools/metrics.py", "def render():\n    return 1\n"),
        (
            "tools/tests/test_tools.py",
            "import metrics\n\n\ndef test_tools():\n    assert metrics.render()\n",
        ),
        ("other/metrics.py", "def render():\n    return 2\n"),
        ("svc/src/engine.py", "def start():\n    return 1\n"),
        (
            "svc/test/test_engine.py",
            "import engine\n\n\ndef test_start():\n    assert engine.start()\n",
        ),
        (
            "elsewhere/test_loose.py",
            "import metrics\n\n\ndef test_loose():\n    assert metrics.render()\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("tools/tests/test_tools.py", "render", 5),
        "tools/metrics.py::render"
    );
    assert_eq!(
        fx.lands_at("svc/test/test_engine.py", "start", 5),
        "svc/src/engine.py::start"
    );
    assert_eq!(
        fx.lands_at("elsewhere/test_loose.py", "render", 5),
        "unresolved(External)"
    );
}

/// A `conftest.py` puts its directories on `sys.path` for every test in its
/// directory and below, and for no test elsewhere.
#[test]
fn a_conftest_sys_path_applies_to_the_tests_below_it() {
    let fx = snapshot(&[
        (
            "child-a/transcribe/transcribe.py",
            "def recognise_track(path):\n    return path\n",
        ),
        ("child-b/src/pkg/__init__.py", ""),
        (
            "child-b/src/pkg/transcribe.py",
            "def recognise_track(path):\n    return None\n",
        ),
        (
            "child-a/tests/conftest.py",
            "import sys\nfrom pathlib import Path\n\nROOT = Path(__file__).resolve().parents[1]\nif str(ROOT / \"transcribe\") not in sys.path:\n    sys.path.insert(0, str(ROOT / \"transcribe\"))\n",
        ),
        (
            "child-a/tests/unit/test_languages.py",
            "import transcribe\n\n\ndef test_monologue():\n    assert transcribe.recognise_track(\"a\")\n",
        ),
        (
            "child-b/tests/test_other.py",
            "import transcribe\n\n\ndef test_other():\n    assert transcribe.recognise_track(\"a\")\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("child-a/tests/unit/test_languages.py", "recognise_track", 5),
        "child-a/transcribe/transcribe.py::recognise_track"
    );
    assert_eq!(
        fx.lands_at("child-b/tests/test_other.py", "recognise_track", 5),
        "unresolved(External)"
    );
}

/// A module a test imports first may put a directory on `sys.path` for the
/// imports after it (the `tests/rig.py` pattern); a test that does not import
/// the rig does not get the directory.
#[test]
fn a_rig_a_test_imports_puts_its_directory_on_the_path() {
    let fx = snapshot(&[
        ("transcribe/jobs.py", "def run(x):\n    return x\n"),
        (
            "tests/rig.py",
            "import sys\nfrom pathlib import Path\n\nREPO = Path(__file__).resolve().parent.parent\nsys.path.insert(0, str(REPO / \"transcribe\"))\n",
        ),
        (
            "tests/test_crash.py",
            "import rig\nimport jobs\n\n\ndef test_run():\n    assert jobs.run(1) == 1\n",
        ),
        (
            "tests/test_plain.py",
            "import jobs\n\n\ndef test_plain():\n    assert jobs.run(1) == 1\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("tests/test_crash.py", "run", 6),
        "transcribe/jobs.py::run"
    );
    assert_eq!(
        fx.lands_at("tests/test_plain.py", "run", 5),
        "unresolved(External)"
    );
}

/// `pythonpath` of `[tool:pytest]` in `setup.cfg` (and `[pytest]` in
/// `pytest.ini`) names import roots of the directory holding the file.
#[test]
fn pytest_configuration_files_name_import_roots() {
    let fx = snapshot(&[
        (
            "job/setup.cfg",
            "[metadata]\nname = job\n\n[tool:pytest]\npythonpath =\n    lib\n    .\n",
        ),
        ("job/lib/report.py", "def render_report():\n    return 1\n"),
        ("other/report.py", "def render_report():\n    return 2\n"),
        (
            "job/checks/test_report.py",
            "import report\n\n\ndef test_report():\n    assert report.render_report()\n",
        ),
        ("p/pytest.ini", "[pytest]\npythonpath = lib\n"),
        ("p/lib/shapes.py", "def area():\n    return 1\n"),
        (
            "p/checks/test_shapes.py",
            "import shapes\n\n\ndef test_area():\n    assert shapes.area()\n",
        ),
    ]);
    assert_eq!(
        fx.lands_at("job/checks/test_report.py", "render_report", 5),
        "job/lib/report.py::render_report"
    );
    assert_eq!(
        fx.lands_at("p/checks/test_shapes.py", "area", 5),
        "p/lib/shapes.py::area"
    );
}

/// A function with one `return Cls(...)` and nothing else to return makes an
/// instance of `Cls`, a proof (gh#717); one that returns two different
/// constructions makes one of them, a possibility.
#[test]
fn a_sole_construction_returns_its_instance_and_a_choice_a_possible_one() {
    let fx = snapshot(&[
        ("app/__init__.py", ""),
        (
            "app/client.py",
            "class Client:\n    def token(self):\n        return \"t\"\n",
        ),
        (
            "app/other.py",
            "class Other:\n    def token(self):\n        return \"o\"\n",
        ),
        (
            "tests/helpers.py",
            "from app.client import Client\nfrom app.other import Other\n\n\ndef make():\n    return Client()\n\n\ndef either(flag):\n    if flag:\n        return Client()\n    return Other()\n",
        ),
        ("tests/__init__.py", ""),
        (
            "tests/test_api.py",
            "from tests import helpers\nfrom tests.helpers import either, make\nfrom app.client import Client\nfrom app.other import Other\n\n\ndef test_token():\n    client = make()\n    assert client.token()\n\n\ndef test_qualified():\n    c = helpers.make()\n    assert c.token()\n\n\ndef test_either():\n    e = either(1)\n    assert e.token()\n\n\ndef test_other():\n    o = Other()\n    assert o.token()\n",
        ),
    ]);
    let instance = "app/client.py::Client.token";
    assert_eq!(fx.lands_at("tests/test_api.py", "token", 9), instance);
    assert_eq!(fx.lands_at("tests/test_api.py", "token", 14), instance);
    assert_eq!(
        fx.lands_at("tests/test_api.py", "token", 19),
        "candidate(UntypedReceiver) app/client.py::Client.token, app/other.py::Other.token"
    );
    assert_eq!(
        fx.lands_at("tests/test_api.py", "token", 24),
        "app/other.py::Other.token"
    );
}

/// A requirement by name in a uv workspace member links to nothing without a
/// `[tool.uv.sources]` entry: its imports of the workspace's package are possible
/// only. A project that is no uv project keeps the link by name.
#[test]
fn a_uv_requirement_without_a_source_is_an_ambiguous_module() {
    let consumer = |name: &str, tail: &str| {
        format!(
            "[project]\nname = \"{name}\"\nversion = \"0.1.0\"\ndependencies = [\"pkg\"]\n{tail}"
        )
    };
    let user = "from pkg import client_ip\n\n\ndef f():\n    return client_ip()\n";
    let fx = snapshot(&[
        (
            "pyproject.toml",
            "[tool.uv.workspace]\nmembers = [\"apps/*\", \"shared/*\"]\n",
        ),
        (
            "shared/pkg/pyproject.toml",
            "[project]\nname = \"pkg\"\nversion = \"0.1.0\"\n",
        ),
        (
            "shared/pkg/src/pkg/__init__.py",
            "from pkg.ip import client_ip\n",
        ),
        (
            "shared/pkg/src/pkg/ip.py",
            "def client_ip():\n    return 1\n",
        ),
        (
            "apps/svc/pyproject.toml",
            &consumer(
                "svc",
                "\n[tool.uv.sources]\npkg = { path = \"../../shared/pkg\" }\n",
            ),
        ),
        ("apps/svc/src/svc/api.py", user),
        ("apps/loose/pyproject.toml", &consumer("loose", "")),
        ("apps/loose/src/loose/log.py", user),
        ("legacy/pyproject.toml", &consumer("legacy", "")),
        ("legacy/src/legacy/log.py", user),
    ]);
    let ip = "shared/pkg/src/pkg/ip.py::client_ip";
    assert_eq!(fx.lands_at("apps/svc/src/svc/api.py", "client_ip", 5), ip);
    assert_eq!(
        fx.lands_at("apps/loose/src/loose/log.py", "client_ip", 5),
        format!("candidate(AmbiguousModule) {ip}")
    );
    assert_eq!(fx.lands_at("legacy/src/legacy/log.py", "client_ip", 5), ip);
}

/// `X | None`, `Optional[X]` and `Union[X, None]` state the type of the receiver;
/// a choice between two classes states none.
#[test]
fn an_optional_annotation_types_the_receiver() {
    let fx = snapshot(&[(
        "cap.py",
        "from typing import Optional, Union\n\n\nclass Capture:\n    def start(self):\n        return 1\n\n\ndef piped(stream: Capture | None):\n    stream.start()\n\n\ndef old_style(stream: Optional[Capture]):\n    stream.start()\n\n\ndef union(stream: Union[Capture, None]):\n    stream.start()\n\n\ndef assigned():\n    held: Capture | None = None\n    held.start()\n\n\ndef either(stream: Capture | int):\n    stream.start()\n\n\nclass Other:\n    def start(self):\n        return 2\n",
    )]);
    let start = "cap.py::Capture.start";
    for line in [10, 14, 18, 23] {
        assert_eq!(fx.lands_at("cap.py", "start", line), start, "line {line}");
    }
    assert_eq!(
        fx.lands_at("cap.py", "start", 27),
        format!("candidate(UntypedReceiver) {start}, cap.py::Other.start")
    );
}

/// A snapshot with no manifest is one project rooted at the repository, and a
/// `src/` directory without an `__init__.py` is its layout: `shop.timing` is
/// `src/shop/timing.py`, from a module beside it and from a test below `tests/`.
#[test]
fn a_src_layout_without_a_manifest_is_an_import_root() {
    let fx = snapshot(&[
        (
            "src/shop/timing.py",
            "def elapsed(start):\n    return start\n",
        ),
        (
            "src/shop/report.py",
            "from shop.timing import elapsed\n\n\ndef is_slow(start):\n    return elapsed(start) > 3\n",
        ),
        (
            "tests/test_timing.py",
            "from shop import timing\n\n\ndef test_elapsed():\n    assert timing.elapsed(1)\n",
        ),
    ]);
    let elapsed = "src/shop/timing.py::elapsed";
    assert_eq!(fx.lands_at("src/shop/report.py", "elapsed", 5), elapsed);
    assert_eq!(fx.lands_at("tests/test_timing.py", "elapsed", 5), elapsed);
}

/// A parameter annotated with an alias that is then rebound to a construction
/// is read under the constructed class, also after `x = x.method()`.
#[test]
fn a_rebound_parameter_is_read_under_the_class_it_is_rebound_to() {
    let fx = snapshot(&[(
        "alias.py",
        "URLTypes = str\n\n\nclass URL:\n    def __init__(self, text):\n        self.text = text\n\n    def copy_with(self, path) -> \"URL\":\n        return URL(path)\n\n    @property\n    def username(self):\n        return \"\"\n\n\ndef proxy(url: URLTypes):\n    url = URL(url)\n    if url.username:\n        url = url.copy_with(path=\"x\")\n    return url.username\n\n\nclass Other:\n    @property\n    def username(self):\n        return \"o\"\n\n    def copy_with(self, path):\n        return self\n",
    )]);
    assert_eq!(
        fx.lands_at("alias.py", "username", 18),
        "alias.py::URL.username"
    );
    assert_eq!(
        fx.lands_at("alias.py", "copy_with", 19),
        "alias.py::URL.copy_with"
    );
    assert_eq!(
        fx.lands_at("alias.py", "username", 20),
        "alias.py::URL.username"
    );
}

/// The members a chain passes through are read: `self.decoder` in
/// `self.decoder.decode()`; a function whose attribute is used (`cli.command`)
/// is read as well.
#[test]
fn the_members_in_the_middle_of_a_chain_and_a_function_head_are_read() {
    let fx = snapshot(&[
        (
            "chain.py",
            "class Decoder:\n    def decode(self, chunk):\n        return chunk\n\n\nclass Response:\n    @property\n    def decoder(self) -> Decoder:\n        return Decoder()\n\n    def iter_bytes(self, chunk):\n        yield self.decoder.decode(chunk)\n\n\nclass Other:\n    def decode(self, chunk):\n        return None\n",
        ),
        (
            "fn.py",
            "def cli(f):\n    return f\n\n\n@cli.command(\"strip\")\ndef make_strip():\n    return 1\n",
        ),
    ]);
    let decode = fx.at("chain.py", "decode", 12);
    assert_eq!(fx.lands(decode), "chain.py::Decoder.decode");
    let property = fx.at("chain.py", "decoder", 12);
    assert_eq!(property.relation, Relation::Reads);
    assert_eq!(fx.lands(property), "chain.py::Response.decoder");
    let head = fx.at("fn.py", "cli", 5);
    assert_eq!(head.relation, Relation::Reads);
    assert_eq!(fx.lands(head), "fn.py::cli");
}

#[test]
fn candidate_reasons_and_unresolved_reasons_are_told_apart() {
    assert!(UnresolvedReason::UntypedRead.is_unknown());
    assert!(UnresolvedReason::NoBinding.is_unknown());
    assert!(!UnresolvedReason::External.is_unknown());
    assert!(!UnresolvedReason::Local.is_unknown());
    assert!(!UnresolvedReason::ExternalBase.is_unknown());
}

/// A variable assigned an attribute chain holds what the chain
/// holds, so a read through it is a read of the member of that type, resolved
/// as aliased; the alias of an untyped name stays an untyped read, and a module
/// variable assigned a chain is an alias too.
#[test]
fn a_variable_assigned_an_attribute_chain_reads_through_the_type_of_that_chain() {
    let fx = snapshot(&[
        (
            "pkg/opts.py",
            "class Internals:\n    dns_lookup = None\n\n\nclass Options:\n    internals: Internals = Internals()\n",
        ),
        (
            "pkg/native.py",
            "from pkg.opts import Options\n\n\ndef create(options: Options):\n    internals = options.internals\n    return internals.dns_lookup\n\n\ndef loose(other):\n    internals = other.internals\n    return internals.dns_lookup\n",
        ),
        (
            "pkg/elsewhere.py",
            "class Elsewhere:\n    dns_lookup = None\n",
        ),
        (
            "pkg/shared.py",
            "from pkg.opts import Options\n\nopts = Options()\nshared = opts.internals\n\n\ndef read():\n    return shared.dns_lookup\n",
        ),
    ]);
    let typed = fx.at("pkg/native.py", "dns_lookup", 6);
    assert_eq!(fx.lands(typed), "pkg/opts.py::Internals.dns_lookup");
    assert_eq!(typed.relation, Relation::Reads);
    assert_eq!(evidence(typed).0, EvidenceKind::Aliased);
    assert_eq!(
        fx.lands_at("pkg/native.py", "dns_lookup", 11),
        "unresolved(UntypedRead)"
    );
    assert_eq!(
        fx.lands_at("pkg/shared.py", "dns_lookup", 8),
        "pkg/opts.py::Internals.dns_lookup"
    );
}

/// A function handed to `functools.partial` is passed as a value,
/// resolved, from the function that builds the partial; the same name of
/// another module is not it.
#[test]
fn a_function_handed_to_functools_partial_is_passed_as_a_value() {
    let fx = snapshot(&[
        (
            "pkg/hooks.py",
            "def print_headers(request, http2=False):\n    return request\n",
        ),
        (
            "pkg/main.py",
            "import functools\n\nfrom pkg.hooks import print_headers\n\n\ndef main(http2):\n    hooks = {}\n    hooks[\"request\"] = [functools.partial(print_headers, http2=http2)]\n    return hooks\n",
        ),
        (
            "pkg/cli.py",
            "import functools\n\n\ndef print_headers(request):\n    return request\n\n\ndef run(items):\n    return list(map(functools.partial(print_headers), items))\n",
        ),
    ]);
    let imported = fx.at("pkg/main.py", "print_headers", 8);
    assert_eq!(imported.relation, Relation::PassesAsValue);
    assert_eq!(fx.lands(imported), "pkg/hooks.py::print_headers");
    let local = fx.at("pkg/cli.py", "print_headers", 9);
    assert_eq!(local.relation, Relation::PassesAsValue);
    assert_eq!(fx.lands(local), "pkg/cli.py::print_headers");
}

/// `from .decorators import command as command` in a package's
/// `__init__` is a re-export of the definition, resolved through the overloads
/// to the one name; it is no import and no caller.
#[test]
fn a_package_init_reexports_an_overloaded_function() {
    let fx = snapshot(&[
        (
            "pkg/__init__.py",
            "from .decorators import command as command\n",
        ),
        (
            "pkg/decorators.py",
            "from typing import overload\n\n\n@overload\ndef command(name: None) -> int: ...\n\n\n@overload\ndef command(name: str) -> str: ...\n\n\ndef command(name=None):\n    return name\n",
        ),
    ]);
    let offered: Vec<&Binding> = fx
        .head
        .bindings()
        .iter()
        .filter(|b| b.file.as_str() == "pkg/__init__.py" && b.relation == Relation::Reexports)
        .collect();
    assert_eq!(offered.len(), 1, "{offered:#?}");
    assert_eq!(fx.lands(offered[0]), "pkg/decorators.py::command");
    assert!(!offered[0].relation.uses());
}

/// A tracked symlink holds what it names: a file link is its target's module,
/// a directory link is its target's package.
#[cfg(unix)]
#[test]
fn an_import_through_a_symlink_lands_on_the_target() {
    let repo = Repo::init();
    repo.write("pkg/__init__.py", "");
    repo.write("pkg/core.py", "def compute(x):\n    return x\n");
    repo.write("engine/__init__.py", "");
    repo.write("engine/core.py", "def run(x):\n    return x\n");
    repo.write(
        "client.py",
        "from facade import compute\nfrom sdk.core import run\n\n\ndef go():\n    run(1)\n    return compute(1)\n",
    );
    repo.symlink("facade.py", "pkg/core.py");
    repo.symlink("sdk", "engine");
    let head = repo.commit("links");
    let fx = open(repo, RangeSpec::At(Side::Tree(head)));
    assert_eq!(
        fx.lands_at("client.py", "compute", 7),
        "pkg/core.py::compute"
    );
    assert_eq!(fx.lands_at("client.py", "run", 6), "engine/core.py::run");
}
