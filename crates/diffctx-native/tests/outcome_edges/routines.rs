//! A routine a schema or a header states twice is one object: a binding to the other statement of
//! the subject's own key is the subject's own. The binding is written by hand to pin the target
//! set the resolver may state.

use diffctx_facts::facts::{DefKey, Scope};

use super::hand;
use crate::{Lang, Outcome, Relation, World, on, snapshot_in};

const FIRST: &str = "CREATE SCHEMA lib;\n\nCREATE FUNCTION lib.refresh_book(target_album UUID) RETURNS INTEGER\nLANGUAGE plpgsql AS $$\nBEGIN\n  RETURN 1;\nEND;\n$$;\n";
const REDONE: &str = "CREATE OR REPLACE FUNCTION lib.refresh_book(target_album UUID) RETURNS INTEGER\nLANGUAGE plpgsql AS $$\nBEGIN\n  RETURN 0;\nEND;\n$$;\n";
const CALLER: &str = "CREATE OR REPLACE FUNCTION lib.refresh_all() RETURNS void\nLANGUAGE plpgsql AS $$\nBEGIN\n  PERFORM lib.refresh_book(1);\nEND;\n$$;\n";

/// The call on line 4 of the caller, bound as `targets` say and by no other binding.
fn sql_call(targets: impl Fn(&World) -> Vec<DefKey>) -> crate::Entry {
    let mut world = snapshot_in(
        Lang::Sql,
        &[
            ("db/V1__fn.sql", FIRST),
            ("db/V2__use.sql", CALLER),
            ("db/V3__redo.sql", REDONE),
        ],
    );
    hand::unbind(&mut world, "db/V2__use.sql", "refresh_book");
    let site = hand::span(&world, "db/V2__use.sql", "refresh_book", 0);
    for target in targets(&world) {
        let call = hand::binding(
            "db/V2__use.sql",
            site.clone(),
            Scope::Module,
            Relation::Calls,
            "refresh_book",
            hand::resolved(&target),
        );
        world.bindings.push(call);
    }
    let subject = world.def("db/V1__fn.sql", "lib.refresh_book");
    let found = world.outcomes(subject, "db/V2__use.sql", &["refresh_book"]);
    on(&found, 4).clone()
}

#[test]
fn a_call_bound_to_the_routine_and_to_its_redefinition_is_ours() {
    let call = sql_call(|world| {
        vec![
            hand::key_of(world, "db/V1__fn.sql", "lib.refresh_book"),
            hand::key_of(world, "db/V3__redo.sql", "lib.refresh_book"),
        ]
    });
    assert_eq!(call.outcome, Outcome::Ours, "{call:#?}");
}
