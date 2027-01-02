//! Case schema v1, as `tests/cases/impact/SCHEMA.md` documents it, and the
//! compilation of its convenience fields into typed relations.

use std::collections::{BTreeMap, BTreeSet};

use diffctx_resolve::vocabulary::{Absence, RelationKind, absence_strength};
use serde::Deserialize;

use super::model::{Class, Kind, Node, Relation, Resolution, UnknownClass};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    Impact,
    Symbol,
}

impl Mode {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Impact => "impact",
            Self::Symbol => "symbol",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IssueState {
    Open,
    Closed,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Case {
    #[serde(default)]
    pub name: String,
    pub mode: Mode,
    pub source: String,
    #[serde(default)]
    pub issue_state: Option<IssueState>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub repo: Repo,
    #[serde(default)]
    pub query: Query,
    pub expect: Expect,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Repo {
    #[serde(default)]
    pub initial_files: BTreeMap<String, String>,
    #[serde(default)]
    pub changed_files: BTreeMap<String, String>,
    #[serde(default)]
    pub deleted_files: Vec<String>,
    #[serde(default)]
    pub renamed_files: BTreeMap<String, String>,
    #[serde(default)]
    pub untracked_files: BTreeMap<String, String>,
    #[serde(default)]
    pub worktree: bool,
    #[serde(default = "default_commit_message")]
    pub commit_message: String,
}

impl Repo {
    /// No tier reads any file the change touches, a renamed directory standing as
    /// the files under it: the answer may claim no absence of them (fj#499).
    pub(crate) fn unmodelled(&self) -> bool {
        let renamed = self.renamed_files.iter().flat_map(|(old, new)| {
            let under = format!("{old}/");
            let files: Vec<&str> = (self.initial_files.keys())
                .filter(|p| p.starts_with(&under))
                .map(String::as_str)
                .collect();
            if files.is_empty() {
                vec![old.as_str(), new.as_str()]
            } else {
                files
            }
        });
        let mut touched = (self.changed_files.keys().chain(self.untracked_files.keys()))
            .chain(&self.deleted_files)
            .map(String::as_str)
            .chain(renamed)
            .peekable();
        touched.peek().is_some()
            && touched.all(|p| absence_strength(p, RelationKind::Calls) == Absence::Never)
    }
}

fn default_commit_message() -> String {
    "Update files".into()
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Query {
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    /// Test switches handed to the binary (`DIFFCTX_TEST_*` only), such as the
    /// expired deadline that makes a run partial.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RelationSpec {
    pub from: String,
    pub to: String,
    pub kind: Kind,
    #[serde(default = "resolved")]
    pub resolution: Resolution,
    #[serde(default)]
    pub site: Option<u32>,
}

const fn resolved() -> Resolution {
    Resolution::Resolved
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Coverage {
    Complete,
    Partial,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    pub(crate) fn items(&self) -> Vec<&str> {
        match self {
            Self::One(one) => vec![one.as_str()],
            Self::Many(many) => many.iter().map(String::as_str).collect(),
        }
    }
}

const fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Expect {
    #[serde(default)]
    pub changed: Option<Vec<String>>,
    #[serde(default)]
    pub relations: Vec<RelationSpec>,
    #[serde(default = "yes")]
    pub exact: bool,
    #[serde(default)]
    pub decoys: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub coverage: BTreeMap<String, BTreeMap<String, Coverage>>,
    /// Per definition and relation kind, the gap kinds the answer must name
    /// because its search of those uses is honestly incomplete.
    #[serde(default)]
    pub partial: BTreeMap<String, BTreeMap<String, OneOrMany>>,
    /// Present and empty: the answer names no unknown at all.
    #[serde(default)]
    pub unknowns: Option<BTreeMap<String, UnknownClass>>,
    #[serde(default)]
    pub definitions: Option<Vec<String>>,
    #[serde(default)]
    pub callers: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub tested_by: BTreeMap<String, OneOrMany>,
    #[serde(default)]
    pub untested: Vec<String>,
    #[serde(default)]
    pub not_untested: Vec<String>,
    /// Definitions an entry role (a route, a command, a script run by a runner)
    /// excuses from `untested`, with and without a test that reaches the entry.
    #[serde(default)]
    pub entry_tested: Vec<String>,
    #[serde(default)]
    pub entry_not_tested: Vec<String>,
    /// Callers whose row says the search for a test is open: no absence is claimed.
    #[serde(default)]
    pub tests_open: Vec<String>,
    /// Callers whose tests are named and whose search is whole: no caller above
    /// them was left unwalked, and none is hedged.
    #[serde(default)]
    pub tests_not_open: Vec<String>,
    #[serde(default)]
    pub stale: Vec<String>,
    #[serde(default)]
    pub not_stale: Vec<String>,
    #[serde(default)]
    pub named_by: Vec<String>,
    #[serde(default)]
    pub not_named_by: Vec<String>,
    /// How many consumers named by path the text counts without listing them
    /// ("N not listed", "and N more", the trailer's "N that name a changed path"):
    /// a shed section carries its count.
    #[serde(default)]
    pub not_listed: Option<usize>,
    /// How many definitions the cap shed that the answer counts in its omitted
    /// entry without a name.
    #[serde(default)]
    pub omitted_unnamed: Option<usize>,
    /// The kind of place (`code`, `config`, `command`, `prose`, `data`,
    /// `ignore_list`) each listed path names the change from, in `stale_references`
    /// or `named_by`.
    #[serde(default)]
    pub mention_class: BTreeMap<String, String>,
    #[serde(default)]
    pub contracts: Vec<String>,
    #[serde(default)]
    pub not_contracts: Vec<String>,
    /// Documents and comments that spell a changed key: the key search lists them
    /// apart from its readers, and the text never says no line spells the key.
    #[serde(default)]
    pub key_spelled_in: Vec<String>,
    /// Files the answer must list as reaching a changed definition, never fold as
    /// not affected: a folded row otherwise stands for the relation it folds.
    #[serde(default)]
    pub not_folded: Vec<String>,
    /// Present and empty: the change removes no definition.
    #[serde(default)]
    pub removed: Option<Vec<String>>,
    /// Definitions that went with their module or type and are not named apart.
    #[serde(default)]
    pub not_removed: Vec<String>,
    #[serde(default)]
    pub never_empty: bool,
    #[serde(default)]
    pub discloses: bool,
    /// `path:line` places the answer counts as changed code outside every tracked definition.
    #[serde(default)]
    pub outside: Vec<String>,
    #[serde(default)]
    pub no_negative_claims: bool,
}

/// The expectation as typed relations, plus the (target, family) pairs it
/// lists: an empty set for a listed pair is an assertion of nothing.
pub(crate) struct Compiled {
    pub relations: Vec<Relation>,
    pub listed: BTreeSet<(Node, Class)>,
    /// The declared hedges: a definition and, per coverage group, the gap kinds.
    pub partial: Vec<(Node, BTreeMap<&'static str, BTreeSet<String>>)>,
}

impl Expect {
    pub(crate) fn compile(&self) -> Result<Compiled, String> {
        let mut relations = Vec::new();
        let mut listed = BTreeSet::new();
        for spec in &self.relations {
            let to = Node::parse(&spec.to);
            listed.insert((to.clone(), spec.kind.class()));
            relations.push(Relation {
                from: Node::parse(&spec.from),
                to,
                kind: spec.kind,
                resolution: spec.resolution,
                sites: spec.site.into_iter().collect(),
                loose_kind: false,
                kind_stated: false,
            });
        }
        for (target, froms) in &self.callers {
            let to = Node::target(target);
            listed.insert((to.clone(), Class::Code));
            for from in froms {
                relations.push(Relation {
                    from: Node::parse(from),
                    to: to.clone(),
                    kind: Kind::Calls,
                    resolution: Resolution::Resolved,
                    sites: Vec::new(),
                    loose_kind: true,
                    kind_stated: false,
                });
            }
        }
        for (file, tests) in &self.tested_by {
            let to = Node::parse(file);
            listed.insert((to.clone(), Class::Tests));
            for test in tests.items() {
                relations.push(Relation {
                    from: Node::parse(test),
                    to: to.clone(),
                    kind: Kind::TestsReach,
                    resolution: Resolution::Resolved,
                    sites: Vec::new(),
                    loose_kind: false,
                    kind_stated: false,
                });
            }
        }
        for (target, kinds) in &self.coverage {
            for kind in kinds.keys() {
                if Kind::parse(kind).is_none() {
                    return Err(format!(
                        "coverage of `{target}` names `{kind}`, which is no relation kind"
                    ));
                }
            }
        }
        let mut partial = Vec::new();
        for (target, kinds) in &self.partial {
            let mut groups: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
            for (kind, reasons) in kinds {
                let group = Kind::parse(kind)
                    .and_then(Kind::coverage_group)
                    .ok_or_else(|| {
                        format!(
                            "partial of `{target}` names `{kind}`, which is no calls or reads kind"
                        )
                    })?;
                groups
                    .entry(group)
                    .or_default()
                    .extend(reasons.items().into_iter().map(str::to_string));
            }
            partial.push((Node::target(target), groups));
        }
        Ok(Compiled {
            relations: merge_sites(relations),
            listed,
            partial,
        })
    }
}

/// One caller reached the target on several lines: the lines of its
/// relations pool into one, since the engine reports a caller once.
fn merge_sites(relations: Vec<Relation>) -> Vec<Relation> {
    let mut merged: Vec<Relation> = Vec::new();
    for relation in relations {
        let twin = merged.iter_mut().find(|m| {
            relation.from.symbol.is_some()
                && m.from == relation.from
                && m.to == relation.to
                && m.kind == relation.kind
                && m.resolution == relation.resolution
                && m.loose_kind == relation.loose_kind
        });
        match twin {
            Some(twin) => {
                for site in relation.sites {
                    if !twin.sites.contains(&site) {
                        twin.sites.push(site);
                    }
                }
            }
            None => merged.push(relation),
        }
    }
    merged
}

/// Parses and validates a case file. `stem` is the file name without its
/// extension; `dir_mode` is the corpus directory the file sits in.
pub(crate) fn parse(raw: &str, stem: &str, dir_mode: Mode) -> Result<Case, String> {
    let case: Case = diffctx_base::yaml::from_str(raw).map_err(|e| format!("parse YAML: {e}"))?;
    if !case.name.is_empty() && case.name != stem {
        return Err(format!(
            "name `{}` is not the file stem `{stem}`",
            case.name
        ));
    }
    if case.mode != dir_mode {
        return Err(format!(
            "mode `{}` in a `{}` directory",
            case.mode.name(),
            dir_mode.name()
        ));
    }
    check_source(&case.source)?;
    match case.mode {
        Mode::Symbol => {
            if case.query.symbol.as_deref().is_none_or(str::is_empty) {
                return Err("a symbol case needs query.symbol".into());
            }
        }
        Mode::Impact => {
            if case.query.symbol.is_some() {
                return Err("query.symbol belongs to symbol mode".into());
            }
            let repo = &case.repo;
            if repo.changed_files.is_empty()
                && repo.deleted_files.is_empty()
                && repo.renamed_files.is_empty()
                && repo.untracked_files.is_empty()
            {
                return Err("an impact case changes nothing".into());
            }
        }
    }
    check_contract_paths(&case)?;
    for flag in &case.query.args {
        if matches!(
            flag.as_str(),
            "--diff" | "--mode" | "-f" | "--format" | "--symbol" | "-q"
        ) || flag.starts_with("--diff=")
            || flag.starts_with("--mode=")
            || flag.starts_with("--format=")
        {
            return Err(format!("query.args may not carry `{flag}`"));
        }
    }
    if let Some(name) = case
        .query
        .env
        .keys()
        .find(|name| !name.starts_with("DIFFCTX_TEST_"))
    {
        return Err(format!(
            "query.env may carry DIFFCTX_TEST_* only, not `{name}`"
        ));
    }
    Ok(case)
}

/// `contracts` and `not_contracts` list files. A name that is no file of the case's
/// repository at the base or the head can never match a contract row, so a
/// `not_contracts` entry like that passes whatever the engine says.
fn check_contract_paths(case: &Case) -> Result<(), String> {
    let repo = &case.repo;
    let known = |path: &str| {
        repo.initial_files.contains_key(path)
            || repo.changed_files.contains_key(path)
            || repo.untracked_files.contains_key(path)
            || repo.deleted_files.iter().any(|p| p == path)
            || repo
                .renamed_files
                .iter()
                .any(|(old, new)| old == path || new == path)
    };
    for (key, listed) in [
        ("contracts", &case.expect.contracts),
        ("not_contracts", &case.expect.not_contracts),
    ] {
        if let Some(entry) = listed.iter().find(|entry| !known(entry)) {
            return Err(format!(
                "expect.{key} lists `{entry}`, which is no file of the case's repository at \
                 the base or the head: the entries are file paths, and any other text \
                 can never match a contract"
            ));
        }
    }
    Ok(())
}

fn check_source(source: &str) -> Result<(), String> {
    let number = source
        .strip_prefix("gh#")
        .or_else(|| source.strip_prefix("fj#"));
    let well_formed = source == "synthetic"
        || number.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    if well_formed {
        Ok(())
    } else {
        Err(format!(
            "source `{source}` is none of gh#N, fj#N, synthetic"
        ))
    }
}

/// Whether the case file at `path` carries `tag`; a file that does not parse
/// has none (its own run reports the error).
pub(crate) fn has_tag(path: &std::path::Path, tag: &str) -> bool {
    #[derive(Deserialize)]
    struct Tags {
        #[serde(default)]
        tags: Vec<String>,
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| diffctx_base::yaml::from_str::<Tags>(&raw).ok())
        .is_some_and(|t| t.tags.iter().any(|x| x == tag))
}
