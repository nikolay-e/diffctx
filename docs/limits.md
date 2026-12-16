---
description: "What the call model cannot follow, and the hedge each limit answers with instead of a false all clear."
---

# Named limits

Where the call model cannot decide an edge, or a dependency's defect hides one, the answer says so: it
carries a `calls` or `reads` gap (`unlanded`, `not_traced`), a "possibly called from" row or an entry
role, never an empty list. Each limit below is pinned by a case under `tests/cases/` that asserts
the hedge, unless its entry names no case.

## How to read a hedge

None of these lines is an error, and none asks for a change. Each says where the answer stops being
proof, so that an empty list is not read as "nothing uses it".

| The answer says | It means | What to do |
|---|---|---|
| `N caller(s) outside the diff` | calls and uses proved to be of this definition, in code the change did not touch | read them: these can break |
| `(M in the file of the definition)` | that many of them sit in the changed definition's own file | |
| `callers not resolved: ...` | there may be more callers than listed, for the reason that follows | check by hand when the change is breaking |
| `possibly called from F:L` | the call at `F:L` has the name; which definition it reaches is not proved | open the line |
| `N use(s) of X that may be of another X` | the name is used, and more than one definition can be meant | search the name when the change is breaking |
| `named only textually`, `a textual match` | the word is there, in a string, a comment or a file that is not analysed | usually nothing |
| `name:lines (N caller(s))` in a list of omitted definitions | the answer's budget ended: that many callers were found and are not shown | ask with a larger budget (`--budget`, `budget_tokens`) |

## Python

- **A function stored in a dict and called through a subscript** (`d["run"]()`, a `d1 | d2` or
  `{**a, **b}` merge, `operator.itemgetter("run")(d)`, a value bound by a `match` mapping pattern or
  left in its `**rest`) is named as registered, and the call site is "possibly called", not a caller:
  a dict value is a registration, not a value flow.
- **A value returned by `__new__`** (`Plugin(Left()).run()` where `Base.__new__` returns its
  argument) leaves the call of the result open: no step follows a returned argument.
- **A `@property` getter or deleter** reached by `account.balance` or `del account.balance` through a
  receiver the binding model cannot type stays a read gap.
- **A `def` bound by `global` inside a function** is not the module's `handler`: its call stays open.
- **A call under `if __name__ == "__main__":`** in the file that defines the callee names the
  callee's script entry role, not a caller (`py_main_guard_is_not_a_caller_outside_the_diff`); another
  file's guard call is a caller.
- **A metaclass `__init__` or `__new__`** runs at the `class` statement with no call written: the
  statement is named as a possible caller only
  (`py_metaclass_init_run_by_the_class_statement_is_a_hedge`).
- **A class stored in a dict by a metaclass hook** (`registry[name] = cls`) and fetched by key has no
  type at its call: the method called on it is a gap
  (`py_class_stored_in_a_registry_by_a_metaclass_is_a_hedge`).
- **`type(name, bases, namespace)`** builds a class from a dict: its methods are gaps
  (`py_class_built_by_type_with_three_arguments_is_a_hedge`).
- **`super()` in a cooperative diamond** names the next class by the instance's MRO, and
  `super(Middle, self)` starts after a named class: both leave the base method's callers a gap
  (`py_super_in_a_diamond_follows_the_instance_mro_is_a_hedge`, `py_two_argument_super_is_a_hedge`).
- **A method called on the result of another call** (`Pipeline().add(f).run()`, fluent `return self`)
  has no receiver type: the callee's callers are a gap
  (`py_method_called_on_the_result_of_a_call_is_a_hedge`).
- **A member of an `Enum`** (`Color.RED.describe()`) is an instance of the class, and calls through
  `Enum` are not traced (`py_enum_member_method_is_not_traced`).
- **A class held in a class attribute** (`HIGHLIGHTER_CLASS = ReprHighlighter`, built by
  `self.HIGHLIGHTER_CLASS()`) is referenced by its holder, a resolved row; the construction through
  the attribute is not followed, so the class keeps an open `calls` gap
  (`py_class_attribute_holding_a_changed_class_is_a_caller`).
- **A nested function returned from its function** (`def second(): def helper(): ...; return helper`)
  is read by `second`, a resolved row; the calls through the returned value are not followed, so the
  function keeps an open `calls` gap beside its row
  (`py_same_named_nested_functions_of_two_scopes_are_both_answered`).
- **A name spelled in a file of a sibling project** (`getattr(importlib.import_module("tests.helpers"),
  "explode")` under another `pyproject.toml`) is listed as named textually and leaves the definition's
  coverage open: the search for spellings is by language, not by project (gh#1030,
  `gh1030_textual_match_in_a_sibling_project_is_not_listed`).
- **A loop variable over an annotated list** (`for f in frames:` with `frames: list[Frame]`) has no type
  at its reads: the attribute reads through it are an `unlanded` read gap
  (`gh718_loop_variable_over_an_annotated_list_is_an_unlanded_read`, gh#718).
- **An attribute name in an unrelated package** reached through a receiver nothing types is not bound
  across packages: the reads stay a gap (`py_attribute_names_do_not_bind_across_packages`).
- **A fixture that calls the changed function** is named as the test the function is reachable from
  ("reachable from tests: test_client.py::result"), though pytest collects the test that requests it. The
  file does reach the function (`s3_py_fixture_calling_the_changed_function_is_named_as_the_test`).
- **A local decorator** that only wraps and calls its argument is still read as a framework registration:
  the entry role says "reached through the framework, not traced". Over-cautious, never a false clear
  (`s3_py_local_decorator_is_reported_as_a_framework_registration`).
- **A definition in a `.pyw` file** is answered by the heuristic model: `import gui` is no resolved caller
  and the answer says "(heuristic model)"
  (`s3_py_definition_in_a_pyw_file_is_answered_by_the_heuristic_model`).
- **A dict key or JSON field read is no symbol kind**: `--symbol tone` answers the function named `tone`;
  the Python files that spell the key are named as "a textual match, not a resolved binding", the
  definition's calls and reads stay `unaccounted` ("2 file(s) that may use it not followed ...
  finding none does not mean there are none"), and no row calls them readers of the key. A JS file that
  reads `.tone` is not named at all, only counted by that hedge
  (`gh482_dict_key_reader_is_a_textual_match_of_the_function_of_that_name`; the target case
  `gh482_dict_key_readers_across_languages_are_listed` stays red) (gh#482).
- **The automatic symbol block is capped near 120 tokens**: callers that do not fit are counted, "7 weaker
  caller(s) omitted to stay under 120 tokens; a larger budget (--budget, budget_tokens) lists them"; run
  `--symbol NAME` for the full list, one name per call
  (`py_symbol_under_a_small_budget_counts_the_callers_it_omits`).
- **A module moved with an edit under 50% similarity is a removal plus an addition**: git reads a delete
  and a create, and no body pairs the old definition with the edited new one, so the answer says the
  old definition is removed (`removed_api`) and the new one is changed, never that they are the same.
  The deleted module's line, "imported by X", reads the importers from the base, so it can name a file
  the same diff rewrote to import the new module; the claim is true of the base and stale at the head.
  A move at 50% or more, or with identical bodies, is paired
  (`py_module_moved_below_half_similarity_with_an_edit_is_a_removal_and_an_addition`, gh#1125).
- **A field removed in the change is stated without readers when they were rewritten in the same change**:
  the replacement fields list their uses.

## Java

- **Members Lombok and MapStruct write are read by rule, not from generated code.** `@Getter`, `@Setter`,
  `@Data`, `@Value`, `@With`, `@Builder`, `@SuperBuilder` and MapStruct's `<Mapper>Impl` lead to the field or
  type they come from (gh#777). `lombok.config`, a builder renamed with `builderMethodName` and its kin, a
  `@Builder` on a constructor or method, and every other processor are not: such a call stays a possible one.
- **A constructor reference** (`Supplier<Class> s = Class::new; s.get()`) is not an instantiation:
  the constructor keeps an open `calls` gap.
- **A sole implementor called through a sub-interface of its interface** (`Sub extends Price`, the test
  calls `sub.price()`) leaves the call a gap (`unlanded`, `not_traced`), named "possibly called from" the
  test file, not a caller and not a test link
  (`gh704_sole_implementor_called_through_a_subinterface_is_an_unlanded_gap`, gh#704).
- **A class method that wins over an interface default** is still listed with the default: the answer
  names the default as a resolved caller although the class method is what runs. An extra row, never a
  missing one; no case pins it.

## Kotlin

- **A file the gap names as an unbound language can be one that is read.** A test naming a class by its
  qualified-name string is listed as a textual match, never a caller; the gap beside it says "named
  there in a string or from another language", and which of the two it is stays unsaid
  (`gh705_test_naming_a_class_by_its_fqn_string_is_listed`, gh#705).

## Go

- **A file with a syntax error** is analysed in part: the calls the grammar still reads around the
  error are resolved rows, and the file stays an unread file of the definition's coverage, because the
  broken lines could hold a call (`go_function_after_a_stray_top_level_token_still_names_its_call`,
  `fj188_call_in_a_file_whose_import_list_holds_a_parse_error_is_resolved`). The same file is then both a
  caller row and a line of "Not read, so a use of a changed definition there is not seen: <file> (parse
  failed)", under the header "at least N caller(s)": the two are not reconciled and the count is a lower
  bound (fj#208).
- **A `//go:linkname` that names a method** (`example.com/app/lib.(*T).Run`) is not bound: the method keeps
  the interface-set hedge and the directive is not named
  (`s3_fj215_go_linkname_to_a_method_is_not_bound`).

## Swift

- **A framework delegate method** (`captureOutput(_:didOutput:from:)` of a class that adopts a framework
  delegate protocol) is entered by the framework: the gap is `overridable`, never a caller list
  (`fj156_framework_delegate_method_is_an_overridable_gap`).
- **A file the grammar cannot read is listed as not read and its callers are unknown**: a multi-pattern
  `catch A, B` parses as an error; the file is listed "(parse failed)" under "Not read, so a use of a
  changed definition there is not seen" and the definition's calls and reads stay `unaccounted`
  (`swift_file_the_grammar_cannot_read_is_not_read_and_its_callers_are_unknown`). Some valid Bash, Astro and
  Python 3.14 syntax ends the same way.

## TypeScript

- **A UI-copy string literal is no fact, so the e2e spec that asserts the text is not named**: the
  caller's row says "tests not established: the search is open"
  (`ts_ui_copy_literal_names_the_e2e_spec_that_asserts_it`, gh#304). Umbrella fj#166: the test-link model
  walks static calls only; a test reached through an FQN string, dynamic dispatch, a sub-interface or UI
  copy ends as that hedge, never as "no tests" (gh#304, gh#705, gh#704, gh#328 are members).
- **A member named by a string literal is no definition for `--symbol`**: `--symbol do-it` answers "no
  definition found; named in 2 file(s) (a textual match, not a resolved binding)", while an impact run on
  a change to the member resolves its caller
  (`fj185_ts_string_named_member_is_a_textual_match_without_a_definition`, fj#185).
- **Code inside a top-level JS IIFE is not tracked as a definition**: an edit in it is counted as "changed
  code outside any tracked definition, whose effect is not traced: static/app.js:9", with the scope marked
  incomplete, never as "no caller"
  (`js_edit_inside_a_top_level_iife_is_changed_code_outside_any_definition`). A Helm `_helpers.tpl`
  `define` is a definition and its `include` callers resolve
  (`config_helm_edited_named_template_is_called_by_the_includes_of_its_own_chart`).
- **A `declare module "core"` augmentation whose specifier is one bare word is not joined to the
  interface it augments**: it reads as a namespace, so its members are not listed beside the changed
  interface; `declare module "./core"` and a path or scoped specifier are joined
  (`resolver_ts_module_augmentation_of_a_changed_interface_is_listed`, G2.8).

## SQL

- **A SQL call inside a host-language string is a textual match**: `SELECT lib.refresh_book(?)` in a Java
  string is named "(a textual match, not a resolved binding)" and the definition's calls and reads stay
  `unaccounted` (other language); the file is no caller row
  (`sql_call_in_a_host_code_string_is_a_textual_match`; the target case
  `sql_call_in_a_host_code_string_is_a_candidate` stays red) (gh#459).
- **T-SQL `[bracket]` quoting is not read as a name**: `--symbol order_total` for
  `CREATE FUNCTION [dbo].[order_total]` answers "no definition found; named in 2 file(s) (a textual match,
  not a resolved binding)" (`fj185_tsql_bracketed_function_is_a_textual_match_without_a_definition`,
  fj#185); the MySQL backtick part is fixed.

## Other languages

- **Scala and Erlang have no binding model:** a call to a changed Scala method from the same file, or an
  Erlang `module:function(...)` call or `-type` alias of the changed name, is a textual match, never a
  resolved caller. The answer says "callers unresolved" and names the matches only textually
  (`scala_same_file_call_of_a_changed_method_is_a_textual_match` gh#604,
  `erlang_symbol_module_qualified_call_is_a_textual_match` and
  `erlang_symbol_type_alias_read_is_not_traced` gh#616).

## Dockerfile

- **A stage name spelled in another Dockerfile** (`COPY --from=build` in `web/Dockerfile`) is a textual
  match: stages bind inside one file, the other file is "not followed" and the coverage stays open
  (`s3_dockerfile_stage_name_spelled_in_another_dockerfile_is_a_textual_match`).

## Bash

- **Bash: tree-sitter-bash 0.25 reads some valid scripts as a parse error (gh#1150).** A bare `-`
  operand of a test (`[ "$raw" = - ]`) after a function whose loop holds a `case` is reported as a
  syntax error although `bash -n` accepts it. The file is "analysed in part" and the lines the
  parse broke on are not counted. It is the grammar's, not a table row of ours.
- **A top-level variable read in another script** (`echo "$TARGET_DIR"` in a script that neither sources
  the defining file nor assigns it) is an `unlanded` read: named, never a reader
  (`s3_shell_variable_read_in_another_script_is_an_unlanded_read`).

## Config, data and web

- **The readers of a generated type outside this tree are not searched** (gh#494): a change that edits a
  generated file, or a definition that uses a type from one, names that file as the contract. The schema
  it is generated from and the other repositories that read it are not looked up, so an empty caller
  list says nothing of them. Only a file that says it is generated counts, by its header or by
  `@Generated(...)`
  (`gh494_a_mapper_filling_a_generated_type_names_its_source_as_the_contract`,
  `gh494_a_reader_of_a_generated_type_names_its_source_as_the_contract`).
- **A read in YAML is hedged, not linked** (gh#336): a Prometheus rule test's `alertname:`
  is a read of the alert the answer calls one "that may be of another `Name`"; the rule test is not
  linked as a test and the reads stay unlanded
  (`config_alert_read_in_a_rule_test_is_a_hedged_read`, `fj183_alert_rule_test_reads_are_unlanded`,
  `gh336_prometheus_alert_rule_test_read_is_unlanded`) (fj#183).
- **A workflow template reference in an Argo CronWorkflow is not followed**: the answer says "1 not
  followed, callers unresolved" and lists the file as unanalysed; the referenced template is not named
  (`config_argo_workflow_template_ref_is_not_followed`, gh#689).
- **A new manifest the kustomization does not list is not flagged**: the answer says "1 not followed, no
  caller found outside the diff in the analysed files"; it does not say the manifest is missing from the
  kustomization (`gh638_new_manifest_missing_from_kustomization_is_not_flagged`, gh#638).
- **A new data record is compared with its siblings only when there are two or more of the same
  extension**: with a single sibling there is no schema and the answer says "1 not followed"; only
  top-level yaml, json and toml keys are compared, and the answer names the reader of a shared key, not
  the key the new record lacks (`gh743_new_record_is_read_by_the_readers_of_its_siblings_keys` pins the
  multi-sibling case) (gh#743).
- **A shared Gradle block says its reach is not analysed**: a change outside any tracked definition is
  reported as "whose effect is not traced: build.gradle.kts:6-7", not followed to the modules that apply
  it (`config_shared_gradle_block_reach_is_not_traced`, gh#516).
- **An Astro component's changed markup outside a definition is reported as untraced, not as a consumer
  link**: "changed code outside any tracked definition, whose effect is not traced:
  src/components/Index.astro:4"; the importing page is not named
  (`web_astro_component_markup_is_untraced_not_a_consumer`, gh#597).
- **A renamed Terraform variable does not search its old spelling**: removed words are searched only in
  config extensions (yaml, json, toml, ini, env, properties, conf, cfg), not in `.tf`; files that still
  spell `db_port` are listed as textual matches of the new name, and the definition's calls and reads stay
  "unaccounted"
  (`fj217_renamed_variable_names_its_old_spelling_only_as_a_textual_match`, fj#217).
- **A scheduler unit is named by the script's basename**; the subcommand it runs and prose that mentions
  the command are not linked: the module's calls stay `not_traced` and the README is not named
  (`config_scheduler_unit_running_a_changed_script_by_its_installed_basename_is_named`, gh#709).
- **A file named by path may be a same-named file elsewhere: a path match is textual**: the row says
  "named by path", never that the file is the one the diff changed; a relative or suffix spelling that
  resolves to another file is dropped (`stray_suffix_of_a_subproject_path_is_not_the_root_files_path`),
  and consumers past the cap are counted, not listed
  (`named_by_path_rows_past_the_cap_are_counted_not_dropped`, LG-P1).

## Value grammar of config

- **A changed value is searched as text fragments, and each hit is labelled a textual match**: a version
  bump `2.0.0rc1` to `2.0.0rc2` is searched as `0rc1`, so a workflow's example `1.0.0rc1` is listed under
  "Named by a changed key or value outside the diff (a textual match, not a resolved binding)", and its
  comment line under "spelling a word the change took out [prose]"
  (`fj165_version_bump_is_searched_as_a_fragment_and_labelled_a_textual_match`, fj#165). An image tag is
  already searched whole (`config_changed_image_tag_is_searched_whole_not_as_version_fragments`).
- **A multi-word value is searched word by word**: "ArgoCD applications" names a script that spells
  `ArgoCD`, labelled a textual match (`gh746_words_of_a_changed_multi_word_value_are_searched_as_text`,
  gh#746).
- **A Jinja filter call in a removed `when:` is searched as text**: `default(true)` names the `when:` of an
  unrelated task, labelled a textual match
  (`gh748_jinja_filter_call_of_a_removed_when_is_searched_as_text`, gh#748).
- **Words removed from a YAML block scalar are searched as names**: a document that spells `Most` or
  `useless` is listed under "spelling a word the change took out [prose]", never as a reader
  (`gh916_words_removed_from_a_yaml_block_scalar_are_searched_as_names`, gh#916).

## Prose

- **Textual names are searched in code and config, not in prose**: `--symbol` for a script prints "named
  in N file(s)" listing code readers, not README or docs that mention it, and does not say prose is not
  searched. No case pins it.

## Answer shape and budget

- **Under `--budget`, callers are cut in listing order, not by importance** (gh#629): untested callers
  can be omitted with the rest (on the pinned fixture one untested reader prints and 19 callers, 7 of
  them untested, are omitted). The answer states the omitted count ("19 weaker caller(s)
  omitted to stay under 600 tokens") and that a larger `--budget` lists them
  (`kotlin_callers_past_a_small_budget_are_counted_not_listed` pins the count). The target case
  `kotlin_untested_callers_outside_the_diff_are_not_shed_under_a_small_budget` stays red.
- **A failed read is named in the run line without its path** (fj#397): the run says
  `limits: [read_failed]` and "(partial: read_failed; callers may be missing)", and no line lists which file
  could not be read; a path appears only in a definition's gap when its search named the file
  (`py_read_failed_in_the_run_line_names_no_path`).
- **The headline says callers may be missing although the callers listed are the clean run's** (fj#397):
  the run line cannot tell a read that lost a caller from one that lost nothing, so it always says "may be
  missing" (`py_headline_says_callers_may_be_missing_when_none_are`).
- **The default pack answer has no size line in its header** (gh#307): the size is printed on stderr by
  every door (`N tokens (o200k_base), S`), and the auto budget (three times the core, clamped to
  8000-48000 tokens) can be large for a wide range; `--budget N` sets it. No case pins it.
- **The graph summary mixes node levels** (gh#412): `graph --summary` prints fragment-level Nodes and
  Edges beside a directory-level cycle; `--level file` drops the most-referenced list. The level is named
  on the "Module metrics" line only. No case pins it.
- **A range of 2,000+ changed files may still end at the watchdog with no answer** (r3speed): the container
  search, the reading of what a runner configuration loads and the discovery of related files (one edge
  builder at a time) stop at the deadline (`deadline_answer.rs`), and the resolvers' file opens already
  did; what is left is the work inside one builder once started (its edge loop and its scan of the
  candidates) and the steps bound by the edge count. A run that reaches the CLI watchdog (exit 124)
  prints nothing. Narrow the range or scope the question to a path.

## Hook

- **The block after a search can repeat the definition the search printed** (gh#714): after
  `grep -rn "def X" .` the hook block names the definition `X` beside its callers though the grep printed
  it. It is an extra line, never a missing one. No case pins it.
- **The commit review arrives after the commit** (fj#181): the `PreToolUse` hook records the refs and says
  nothing before `git commit` runs; the review of what the commit recorded is the `PostToolUse` answer. Only
  the opt-in strict gate (`hook pretooluse --gate`) reviews the index first, denying the commit once with
  the impact attached
  (`the_strict_gate_denies_once_with_the_impact_attached`,
  `without_the_gate_the_commit_is_reviewed_only_after_it_ran`).
