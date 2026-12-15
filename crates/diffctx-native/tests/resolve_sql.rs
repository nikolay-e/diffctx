//! The SQL cell: routines bound by schema and name across migrations (#459).
//! The answers are read off the fixtures; nothing here runs diffctx to learn
//! one. Qualified calls, the search-path candidate, the decoys and the view
//! readers are corpus cases under `tests/cases/{symbol,impact}/sql/`; what stays here is the
//! one binding no single case holds, a name defined in two migrations.

mod snapshot_fixture;

use diffctx_facts::facts::{DefKey, FactsCache, LocalKey, Name};
use diffctx_resolve::resolve::{Binding, Resolution, SqlResolver};
use diffctx_snapshot::snapshot::{AnalysisContext, RangeSpec, RunBudget, Side, SideTag};
use snapshot_fixture::Repo;

struct Fixture {
    _repo: Repo,
    head: SqlResolver,
}

fn snapshot(files: &[(&str, &str)]) -> Fixture {
    let repo = Repo::init();
    for (path, text) in files {
        repo.write(path, text);
    }
    let head = repo.commit("snapshot");
    let ctx = AnalysisContext::new(
        repo.root.clone(),
        RangeSpec::At(Side::Tree(head)),
        RunBudget::default(),
    )
    .expect("an analysis context");
    let resolver =
        SqlResolver::open(&ctx, SideTag::Head, &FactsCache::disabled()).expect("the head resolves");
    Fixture {
        _repo: repo,
        head: resolver,
    }
}

fn dotted(local: &LocalKey) -> String {
    let mut parts: Vec<&str> = local.container.iter().map(Name::as_str).collect();
    parts.push(local.name.as_str());
    parts.join(".")
}

impl Fixture {
    fn where_is(&self, key: &DefKey) -> String {
        let found = self
            .head
            .definitions()
            .iter()
            .find(|d| d.key == *key)
            .expect("a resolved target is a definition of the snapshot");
        format!("{}::{}", found.file, dotted(&key.local))
    }

    /// Every binding of `name` on `line` of `file`, as one line each.
    fn lands(&self, file: &str, name: &str, line: u32) -> Vec<String> {
        let mut found: Vec<String> = self
            .head
            .bindings()
            .iter()
            .filter(|b: &&Binding| {
                b.file.as_str() == file && b.name.as_str() == name && b.site.lines.0 == line
            })
            .map(|b| match &b.resolution {
                Resolution::Resolved { target, .. } => {
                    format!("{:?} {}", b.relation, self.where_is(target))
                }
                Resolution::Candidate { targets, reason } => format!(
                    "candidate({reason:?}) {}",
                    targets
                        .iter()
                        .map(|t| self.where_is(t))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                other => format!("{other:?}"),
            })
            .collect();
        found.sort();
        found
    }
}

const FUNCTION: &str = "CREATE SCHEMA lib;

CREATE FUNCTION lib.refresh_book(target_album UUID) RETURNS INTEGER
LANGUAGE plpgsql AS $$
BEGIN
  RETURN 1;
END;
$$;
";

const USE: &str = "CREATE OR REPLACE FUNCTION lib.refresh_all() RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
  PERFORM lib.refresh_book(1);
END;
$$;

SELECT lib.refresh_book(b.album_id) FROM books b;
";

#[test]
fn a_redefinition_is_the_same_object_and_every_definition_is_reached() {
    let fx = snapshot(&[
        ("db/V1__fn.sql", FUNCTION),
        ("db/V2__use.sql", USE),
        (
            "db/V3__redo.sql",
            "CREATE OR REPLACE FUNCTION lib.refresh_book(target_album UUID) RETURNS INTEGER\nLANGUAGE plpgsql AS $$\nBEGIN\n  RETURN 0;\nEND;\n$$;\n",
        ),
    ]);
    assert_eq!(
        fx.lands("db/V2__use.sql", "refresh_book", 4),
        [
            "Calls db/V1__fn.sql::lib.refresh_book".to_string(),
            "Calls db/V3__redo.sql::lib.refresh_book".to_string()
        ]
    );
}
