//! `diffctx.impact.v2`: the impact answer's wire form, and the map from v1.
//!
//! Every list is a [`Listing`] (a total and the items shown; what is omitted is
//! their difference, never stored), every count of uses a [`Count`] (exact only
//! under a complete search), every unknown a closed [`Gap`], every test fact one
//! [`Guard`], every shed row a [`ShedRows`] ledger entry. No field holds prose
//! other than the repository's own text (paths, symbols, commit-less).
//! [`ImpactV2::from_v1`] builds it from the v1 answer, field by field.

pub mod unlisted;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::decide;
use crate::impact::output::{
    Caller, ChangedSymbol, Contract, DeletedModule, ImpactOutput, KeySearch, NamedFile,
    PathReference, StaleReference, UnanalysedFile, Unknown,
};
use crate::impact::{self};
use diffctx_resolve::vocabulary::Absence;
use diffctx_snapshot::resource::LimitReason;

use super::{Tally, absence_of};
use unlisted::{Entered, Unlisted, Unreached, split_role};

mod definition;
use definition::definition;

pub const IMPACT_SCHEMA_V2: &str = "diffctx.impact.v2";

/// What the completeness of a search stands on. Made from a coverage and the tier of
/// the file it is about, here and nowhere else: `complete` and `exact` are read off
/// it, never stored, so neither can be claimed without the account behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Basis {
    /// The search was whole, over a model the answer may state its absence from.
    Searched,
    /// A read, a route or a use stood in the way: the search's gaps name it.
    Unread,
    /// The search was whole over the heuristic model, which no absence or count
    /// may be stated from without saying so.
    Bounded,
}

impl Basis {
    pub(crate) fn of(coverage: &decide::coverage::Coverage, path: Option<&str>) -> Self {
        if coverage.witness().is_none() {
            Self::Unread
        } else if path
            .and_then(absence_of)
            .is_some_and(|a| a < Absence::Stated)
        {
            Self::Bounded
        } else {
            Self::Searched
        }
    }

    /// No row listed means no such use, in the analysed scope.
    pub(crate) fn complete(self) -> bool {
        self != Self::Unread
    }

    /// A count over the search is the whole, not the least there are.
    pub(crate) fn exact(self) -> bool {
        self == Self::Searched
    }
}

fn serialize_complete<S: serde::Serializer>(basis: &Basis, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_bool(basis.complete())
}

fn serialize_exact<S: serde::Serializer>(basis: &Basis, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_bool(basis.exact())
}

/// A number of uses, and whether it is the whole: `exact` only under the witness
/// of a complete search, otherwise `n` is the least there are.
#[derive(Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count {
    pub n: usize,
    #[serde(rename = "exact", serialize_with = "serialize_exact")]
    #[schemars(with = "bool")]
    pub(crate) basis: Basis,
}

impl Count {
    /// A count no search stands behind: the least there are.
    pub fn at_least(n: usize) -> Self {
        Self {
            n,
            basis: Basis::Unread,
        }
    }
}

/// A list and its total, which travel together: the items shown are the first of
/// `total`.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct Listing<T> {
    pub total: usize,
    pub items: Vec<T>,
}

impl<T> Default for Listing<T> {
    fn default() -> Self {
        Self {
            total: 0,
            items: Vec::new(),
        }
    }
}

impl<T> Listing<T> {
    /// Nothing listed and nothing omitted: the document leaves such a list out.
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// `items`, and `omitted` more the list lost elsewhere.
    pub fn of(items: Vec<T>, omitted: usize) -> Self {
        Self {
            total: items.len() + omitted,
            items,
        }
    }

    /// What the list holds and does not show.
    pub fn omitted(&self) -> usize {
        self.total - self.items.len()
    }
}

/// A definition, named where a v1 string said `path::symbol (lines)`.
#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq, Eq)]
pub struct DefRef {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub lines: String,
}

impl DefRef {
    /// Whether `line` of `path` is one of its lines (`a-b`, or the one line `a`).
    pub fn holds(&self, path: &str, line: u32) -> bool {
        let (from, to) = (self.lines.split_once('-')).unwrap_or((&self.lines, &self.lines));
        matches!((from.parse::<u32>(), to.parse::<u32>()), (Ok(a), Ok(b)) if self.path == path && (a..=b).contains(&line))
    }

    /// Reads `path::symbol (lines)`, `path::symbol` and `path:lines`, the three
    /// spellings v1 wrote a definition in.
    pub fn parse(text: &str) -> Self {
        if let Some((path, rest)) = text.split_once("::") {
            let (symbol, lines) = match rest.rsplit_once(" (") {
                Some((symbol, lines)) => (symbol, lines.trim_end_matches(')')),
                None => (rest, ""),
            };
            return Self {
                path: path.to_string(),
                symbol: Some(symbol.to_string()),
                lines: lines.to_string(),
            };
        }
        match text.rsplit_once(':') {
            Some((path, lines)) if lines.chars().all(|c| c.is_ascii_digit() || c == '-') => Self {
                path: path.to_string(),
                symbol: None,
                lines: lines.to_string(),
            },
            _ => Self {
                path: text.to_string(),
                symbol: None,
                lines: String::new(),
            },
        }
    }
}

/// Why a search of a definition's uses is not complete: the closed vocabulary that
/// replaces v1's sentence in `unresolved`.
#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Gap {
    /// Uses of the name that nothing resolves or rules out: an untyped receiver, a
    /// name no import binds.
    Unlanded {
        name: String,
        uses: usize,
        /// The first of them; the rest are counted in `uses`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sites: Vec<decide::gap::Site>,
    },
    /// The two sides of the range pair the definition in more than one way.
    Unpaired {
        name: String,
    },
    BaseUnresolved {
        reason: String,
    },
    /// The run stopped before the search finished.
    Stopped {
        reasons: Vec<LimitReason>,
    },
    OutsideScope {
        files: usize,
    },
    /// `files` of the definition's interaction group the run could neither read as
    /// source nor rule out by the names they spell: why, in `reason`.
    Unaccounted {
        reason: decide::gap::Reason,
        files: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Withheld {
        files: usize,
    },
    Untracked {
        files: usize,
        /// The block-scoped binding no tracked definition stands for, when one does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// A member of a trait, or the implementation of one: calls arrive through
    /// `dyn Trait` and generic bounds.
    Dispatched {
        via: String,
    },
    /// `files` that could name it declare items through a macro (`what`) that is
    /// not expanded.
    Macros {
        files: usize,
        what: String,
    },
    Capped,
    NotTraced,
    /// The definition is handed on as an argument, and what the callees do with it is
    /// not followed: the callees the text names.
    PassedAsValue {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        to: Vec<String>,
    },
    /// A language construct calls it without its name written.
    ImplicitlyConstructed,
    /// A name defined in many files of a language without a binding model.
    Ambiguous {
        name: String,
        definitions: usize,
        language: String,
    },
    /// Code in a language no binding model reads.
    NotModelled {
        language: String,
    },
    /// No direct caller was found, and a supertype, an interface or the runtime can
    /// call it through `via`, which nothing traces.
    Overridable {
        via: String,
    },
    /// `files` hold a template that was read around, not expanded.
    Templated {
        files: usize,
    },
    /// `files` of a chart or release whose values or context are not determined.
    ContextUnbound {
        files: usize,
    },
    /// `pointers` name a source outside the repository, which was not followed.
    ExternalSource {
        pointers: usize,
    },
    /// `files` run or read a path the shell computes at run time.
    SourceFlag {
        files: usize,
    },
    /// Untracked directories the read of the checkout did not enter: `total` of
    /// them, `directories` the first named. A use of the name in them is unknown.
    UnreadDirectories {
        directories: Vec<String>,
        total: usize,
    },
    /// The name is too short or too common to search as text: where a script, a
    /// template or a string spells it was not looked for.
    NameUnsearched {
        name: String,
    },
}

impl From<diffctx_facts::facts::Delta> for Delta {
    fn from(delta: diffctx_facts::facts::Delta) -> Self {
        Self {
            signature: delta.signature,
            body: delta.body,
            doc: delta.doc,
            visibility: delta.visibility,
            decorators: delta.decorators,
        }
    }
}

impl Change {
    /// What the range did to a definition, as the cell read it.
    pub fn of(def: &decide::changed::Changed) -> Self {
        Self {
            kind: match def.how {
                decide::changed::How::Added => ChangeKind::Added,
                decide::changed::How::Removed => ChangeKind::Removed,
                decide::changed::How::Edited { layout_only: true } => ChangeKind::LayoutOnly,
                decide::changed::How::Edited { layout_only: false } => ChangeKind::Edited,
            },
            delta: def.delta.map(Delta::from),
            origin: def.origin.map(str::to_string),
            overload: def.overload.clone(),
        }
    }
}

impl std::fmt::Display for Gap {
    /// A gap in words, as a sentence about what was not covered.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Macros { files, what } => {
                write!(f, "{files} file(s) that could name it {what}")
            }
            Self::Ambiguous {
                name,
                definitions,
                language,
            } => write!(
                f,
                "`{name}` is ambiguous: {definitions} {language} definitions and no binding model to tell them apart"
            ),
            Self::NotModelled { language } => write!(f, "no binding model reads {language}"),
            Self::Overridable { via } => write!(
                f,
                "calls through {via} are not traced, and no direct caller was found"
            ),
            Self::NameUnsearched { name } => write!(
                f,
                "`{name}` is too short or too common to search as text: a script, a template or a string that spells it was not looked for"
            ),
            shared => shared
                .in_cell()
                .map_or(Ok(()), |cell| std::fmt::Display::fmt(&cell, f)),
        }
    }
}

impl Gap {
    /// How much of the search the gap takes away; the lowest limits most. A limit
    /// of the whole search comes first, then what the model could not resolve, then
    /// what lay outside the scope asked for. The order is the answer's: a text
    /// that names one gap of a definition names the lowest, the same on every run.
    pub fn severity(&self) -> u8 {
        match self {
            Self::Stopped { .. } => 0,
            // A file that was lost or not read is a limit of the whole search; a file
            // only of a language no cell binds is a generic "no model", and any more
            // specific reason the answer has for the definition (an ambiguous name, a
            // name too common to trace) comes before it.
            Self::Unaccounted { reason, .. } if reason.lists_the_file() => 1,
            Self::Unaccounted { .. } => 20,
            Self::Withheld { .. } => 2,
            Self::Capped => 3,
            Self::Unpaired { .. } => 4,
            Self::Unlanded { .. } => 5,
            Self::Dispatched { .. } => 6,
            Self::Macros { .. } => 7,
            Self::NotModelled { .. } => 8,
            Self::Overridable { .. } => 9,
            Self::NotTraced | Self::PassedAsValue { .. } | Self::ImplicitlyConstructed => 10,
            Self::Ambiguous { .. } => 11,
            Self::BaseUnresolved { .. } => 12,
            Self::OutsideScope { .. } => 13,
            Self::Untracked { .. } => 14,
            Self::Templated { .. } => 15,
            Self::ContextUnbound { .. } => 16,
            Self::ExternalSource { .. } => 18,
            Self::SourceFlag { .. } => 19,
            Self::UnreadDirectories { .. } => 21,
            Self::NameUnsearched { .. } => 22,
        }
    }

    /// A gap of the cell's search, with the name of the definition it is about.
    pub fn of(gap: &decide::gap::Gap, name: &str) -> Self {
        match gap {
            decide::gap::Gap::Candidates { uses, sites } => Self::Unlanded {
                name: name.to_string(),
                uses: *uses,
                sites: sites.clone(),
            },
            decide::gap::Gap::Unpaired => Self::Unpaired {
                name: name.to_string(),
            },
            decide::gap::Gap::BaseUnresolved { reason } => Self::BaseUnresolved {
                reason: reason.clone(),
            },
            decide::gap::Gap::Stopped { reasons } => Self::Stopped {
                reasons: reasons.clone(),
            },
            decide::gap::Gap::OutsideScope { files } => Self::OutsideScope { files: *files },
            decide::gap::Gap::Unaccounted {
                reason,
                files,
                detail,
            } => Self::Unaccounted {
                reason: *reason,
                files: *files,
                detail: detail.clone(),
            },
            decide::gap::Gap::Withheld { files } => Self::Withheld { files: *files },
            decide::gap::Gap::Untracked { files } => Self::Untracked {
                files: *files,
                name: None,
            },
            decide::gap::Gap::Dispatched { via } => Self::Dispatched { via: via.clone() },
            decide::gap::Gap::Macros { files, what } => Self::Macros {
                files: *files,
                what: (*what).to_string(),
            },
            decide::gap::Gap::Capped => Self::Capped,
            decide::gap::Gap::NotTraced => Self::NotTraced,
            decide::gap::Gap::PassedAsValue { to } => Self::PassedAsValue { to: to.clone() },
            decide::gap::Gap::ImplicitlyConstructed => Self::ImplicitlyConstructed,
            decide::gap::Gap::Templated { files } => Self::Templated { files: *files },
            decide::gap::Gap::ContextUnbound { files } => Self::ContextUnbound { files: *files },
            decide::gap::Gap::ExternalSource { pointers } => Self::ExternalSource {
                pointers: *pointers,
            },
            decide::gap::Gap::SourceFlag { files } => Self::SourceFlag { files: *files },
            decide::gap::Gap::UnreadDirectories { directories, total } => Self::UnreadDirectories {
                directories: directories.clone(),
                total: *total,
            },
            decide::gap::Gap::NameUnsearched => Self::NameUnsearched {
                name: name.to_string(),
            },
        }
    }

    /// The cell's gap this one is worded as, for the gaps whose sentence the cell
    /// writes; the others word themselves.
    fn in_cell(&self) -> Option<decide::gap::Gap> {
        use decide::gap::Gap as Cell;
        Some(match self {
            Self::Unlanded { uses, .. } => Cell::Candidates {
                uses: *uses,
                sites: Vec::new(),
            },
            Self::Unpaired { .. } => Cell::Unpaired,
            Self::BaseUnresolved { reason } => Cell::BaseUnresolved {
                reason: reason.clone(),
            },
            Self::Stopped { reasons } => Cell::Stopped {
                reasons: reasons.clone(),
            },
            Self::OutsideScope { files } => Cell::OutsideScope { files: *files },
            Self::Unaccounted {
                reason,
                files,
                detail,
            } => Cell::Unaccounted {
                reason: *reason,
                files: *files,
                detail: detail.clone(),
            },
            Self::Withheld { files } => Cell::Withheld { files: *files },
            Self::Untracked { files, .. } => Cell::Untracked { files: *files },
            Self::Dispatched { via } => Cell::Dispatched { via: via.clone() },
            Self::Capped => Cell::Capped,
            Self::NotTraced => Cell::NotTraced,
            Self::PassedAsValue { to } => Cell::PassedAsValue { to: to.clone() },
            Self::ImplicitlyConstructed => Cell::ImplicitlyConstructed,
            Self::Templated { files } => Cell::Templated { files: *files },
            Self::ContextUnbound { files } => Cell::ContextUnbound { files: *files },
            Self::ExternalSource { pointers } => Cell::ExternalSource {
                pointers: *pointers,
            },
            Self::SourceFlag { files } => Cell::SourceFlag { files: *files },
            Self::UnreadDirectories { directories, total } => Cell::UnreadDirectories {
                directories: directories.clone(),
                total: *total,
            },
            _ => return None,
        })
    }
}

/// What the search of one group of relations covered. `complete` is the witness: no
/// row of the group in the answer then means no such use exists in the analysed
/// scope, and a count over it is exact.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Search {
    #[serde(rename = "complete", serialize_with = "serialize_complete")]
    #[schemars(with = "bool")]
    pub(crate) basis: Basis,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<Gap>,
}

impl Search {
    /// What a search covered, its gaps about the definition `name`; `path` is the
    /// file whose tier bounds it, none for the run's scope.
    pub(crate) fn of(
        coverage: &decide::coverage::Coverage,
        name: &str,
        path: Option<&str>,
    ) -> Self {
        Self {
            basis: Basis::of(coverage, path),
            gaps: coverage.gaps().iter().map(|g| Gap::of(g, name)).collect(),
        }
    }

    pub(crate) fn complete(&self) -> bool {
        self.basis.complete()
    }
}

/// Calls (calls, constructions, overrides) and reads (reads, writes, a value passed
/// on) are searched, and can be known, apart.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Searched {
    pub calls: Search,
    pub reads: Search,
}

/// Whether a test reaches a caller: v1's `tested_by`, `tested_via`, `file_tested`,
/// `registered_by` and `unread_test`, as one state and what names it.
#[derive(Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GuardState {
    /// A test reaches it by a static link.
    Linked,
    /// A test reaches its file but none of the paths to it.
    FileOnly,
    /// Tests were in view and none reaches it.
    None,
    /// A decorator registers it: whatever reads the registry reaches it.
    Registered,
    /// A framework enters it (a route, a command, a job): `registrar` states how.
    EntryPoint,
    /// A test file the size cap kept out names it.
    Unread,
    /// No test file was in view.
    NoTests,
    /// The search for a test is open: a test past the naming bound, a use whose
    /// account holds a hedge, a stopped run, or text a test asserts that the
    /// definition renders. A test may be there, so no absence is claimed.
    NotEstablished,
}

/// Tests a guard names before the rest are counted.
pub const TESTS_NAMED: usize = 3;

/// A test that reaches a caller, beyond the first the guard names.
#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq, Eq)]
pub struct GuardTest {
    /// The test file.
    pub test: String,
    /// The test function, where the answer resolved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The function between the caller and the test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Guard {
    pub state: GuardState,
    /// The first test file (`linked`) in path order, or the unread one (`unread`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<String>,
    /// The function of that test, where the answer resolved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The function between the caller and the test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// The other tests that reach the caller at the same fewest hops: the first
    /// of each test file, then the rest, a test the change touches first, three
    /// tests in all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<GuardTest>,
    /// How many more reach it beyond those named.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub more: u32,
    /// The tests named are the nearest only: a caller above them was left unwalked,
    /// or a use on the way is hedged (a dispatch, an operator or a protocol call
    /// no use names). A test further up may be missing; none is claimed absent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// The decorator (`registered`), or the framework's own sentence (`entry_point`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registrar: Option<String>,
}

impl Guard {
    pub fn bare(state: GuardState) -> Self {
        Self {
            state,
            test: None,
            name: None,
            via: None,
            also: Vec::new(),
            more: 0,
            open: false,
            registrar: None,
        }
    }

    pub fn of(caller: &Caller, tests_known: bool) -> Self {
        let bare = Self::bare;
        let named = crate::impact::output::named_tests(&caller.tests);
        if let Some((first, rest)) = named.split_first() {
            return Self {
                test: Some(first.path.clone()),
                name: first.name.clone(),
                via: first.via.clone(),
                also: rest
                    .iter()
                    .map(|t| GuardTest {
                        test: t.path.clone(),
                        name: t.name.clone(),
                        via: t.via.clone(),
                    })
                    .collect(),
                more: u32::try_from(caller.tests.len() - named.len()).unwrap_or(u32::MAX),
                open: caller.tests_partial,
                ..bare(GuardState::Linked)
            };
        }
        // A resolved caller in a test file the answer holds no fragment of (it was over
        // the size cap) is a test function: it names itself, as a fragment of a test
        // file does.
        if caller.evidence == "resolved" && caller.in_test_file {
            return Self {
                test: Some(caller.path.clone()),
                name: caller
                    .symbol
                    .as_deref()
                    .map(|name| crate::impact::dispatch::base_symbol(name).to_string()),
                ..bare(GuardState::Linked)
            };
        }
        if let Some(registrar) = &caller.registered_by {
            let state = if registrar.starts_with(diffctx_facts::facts::framework::ENTRY_PREFIX) {
                GuardState::EntryPoint
            } else {
                GuardState::Registered
            };
            return Self {
                registrar: Some(registrar.clone()),
                ..bare(state)
            };
        }
        if let Some(test) = &caller.unread_test {
            return Self {
                test: Some(test.clone()),
                ..bare(GuardState::Unread)
            };
        }
        bare(if !tests_known {
            GuardState::NoTests
        } else if caller.tests_open {
            GuardState::NotEstablished
        } else if caller.file_tested {
            GuardState::FileOnly
        } else {
            GuardState::None
        })
    }
}

/// How a row uses the definition, coarsely and always.
#[derive(Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Call,
    Reference,
    Implementation,
    Reexports,
}

/// How sure the resolver is of a row.
#[derive(Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Resolved,
    Candidate,
    /// A word match: listed as text, never counted as a caller.
    Name,
}

/// A use of a changed definition (v1's `Caller`).
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Row {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub lines: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sites: Vec<u32>,
    pub class: Class,
    /// What the row does (`calls`, `reads`, ...), stated only where the (language,
    /// relation) cell is precise; absent elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub standing: Standing,
    /// Why a candidate is one (`receiver_unresolved`, `import_unresolved`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub guard: Guard,
    /// The rule of the folding table that would fold the row; only under `unfold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folded_by: Option<String>,
}

impl Row {
    /// A row that counts as a caller: resolved, and no re-export (counted apart).
    pub fn is_caller(&self) -> bool {
        self.standing == Standing::Resolved && self.class != Class::Reexports
    }

    /// A caller no static test link reaches although one could have: the one
    /// predicate behind the header count, the folded count and the line (#386).
    pub fn without_link(&self) -> bool {
        self.is_caller()
            && !matches!(
                self.guard.state,
                GuardState::Linked
                    | GuardState::Registered
                    | GuardState::EntryPoint
                    | GuardState::NotEstablished
            )
    }

    pub fn of(caller: &Caller, tests_known: bool) -> Self {
        Self {
            path: caller.path.clone(),
            symbol: caller.symbol.clone(),
            lines: caller.lines.clone(),
            sites: caller.sites.clone(),
            class: match caller.relation {
                "reference" => Class::Reference,
                "implementation" => Class::Implementation,
                "reexports" => Class::Reexports,
                _ => Class::Call,
            },
            kind: caller.kind.map(str::to_string),
            standing: match caller.evidence {
                "candidate" => Standing::Candidate,
                "name" => Standing::Name,
                _ => Standing::Resolved,
            },
            reason: caller.reason.map(str::to_string),
            guard: Guard::of(caller, tests_known),
            folded_by: caller.folded_by.map(str::to_string),
        }
    }
}

/// Rows the answer cap shed, by what they were: the ledger every total of shed rows
/// is a sum of, filled where the rows are shed.
#[derive(Serialize, JsonSchema, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShedRows {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub resolved: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub candidate: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub name: usize,
    /// Of those, the rows no static test link reaches.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub untested: usize,
}

impl ShedRows {
    /// Every row shed: `untested` is a part of them, not more.
    pub fn total(&self) -> usize {
        self.resolved + self.candidate + self.name
    }

    /// The order definitions are named in: a caller outranks a guess, and a guess
    /// a word match (fj#592).
    pub(crate) fn strength(&self) -> (usize, usize, usize) {
        (self.resolved, self.candidate, self.name)
    }

    /// The rows as the text counts them, or none.
    pub(crate) fn phrase(&self) -> Option<String> {
        let kinds = [
            (self.resolved, "caller(s)"),
            (self.candidate, "possible"),
            (self.name, "textual match(es)"),
        ];
        let said = kinds.iter().filter(|(n, _)| *n > 0);
        let said: Vec<String> = said.map(|(n, what)| format!("{n} {what}")).collect();
        (!said.is_empty()).then(|| said.join(" + "))
    }

    /// Adds another ledger.
    pub fn merge(&mut self, other: Self) {
        self.resolved += other.resolved;
        self.candidate += other.candidate;
        self.name += other.name;
        self.untested += other.untested;
    }

    /// Records a row the cap shed.
    pub fn add(&mut self, row: &Caller) {
        match row.evidence {
            "candidate" => self.candidate += 1,
            "name" => self.name += 1,
            _ => self.resolved += 1,
        }
        if impact::symbol::without_test_link(row) {
            self.untested += 1;
        }
    }
}

#[expect(clippy::trivially_copy_pass_by_ref)]
fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[expect(clippy::trivially_copy_pass_by_ref)]
fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

#[derive(Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    Edited,
    LayoutOnly,
}

/// What differs between the two sides of an edited definition: the folding
/// table's own reading.
#[derive(Serialize, JsonSchema, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Delta {
    pub signature: bool,
    pub body: bool,
    pub doc: bool,
    pub visibility: bool,
    pub decorators: bool,
}

#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Change {
    pub kind: ChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<Delta>,
    /// `moved` or `renamed`, when the pairing says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Its parameters, when other definitions of its holder share the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) overload: Option<String>,
}

/// A definition that is a local of another, not one of its own: its uses are the
/// ones inside the enclosing one.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct LocalOf {
    pub enclosing: String,
}

/// Rows of one definition the folding table says the change cannot have affected,
/// counted in one line.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Fold {
    pub rule: String,
    pub kind: String,
    pub count: Count,
    /// Tests first, then by path and line.
    pub examples: Vec<DefRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sharing: usize,
}

#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Definition {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Head-side lines; base-side when the change is a removal.
    pub lines: String,
    /// The definition's kind; absent when v1 said only that it was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// What the range did to it; null for a symbol query, which analyses no change.
    pub change: Option<Change>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_of: Option<LocalOf>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub commits: usize,
    /// The role that gives it an implicit caller: a runner, a registry, `main`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Whether a test reaches the definition itself; stated only when none does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<Guard>,
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folded: Vec<Fold>,
    /// Users the range changes too, resolved: the diff's own lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_changed: Vec<DefRef>,
    /// Users the range changes too whose binding is not resolved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub possibly_also_changed: Vec<DefRef>,
    pub coverage: Searched,
    /// Files in view that spell the name but were not analysed whole: a use there is
    /// not seen, so an empty `rows` says nothing about them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missed_in: Vec<UnanalysedFile>,
    /// Why the search is incomplete, in words of the closed vocabulary.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<Gap>,
    pub shed: ShedRows,
}

impl Definition {
    /// The word a textual match spells: the definition's own name, without the owner a
    /// field is shown under, or its file.
    pub fn word(&self) -> &str {
        let Some(symbol) = &self.symbol else {
            return &self.path;
        };
        let name = crate::impact::dispatch::base_symbol(symbol);
        // A Terraform address (`var.port`) is spelled whole.
        match name.rsplit_once('.') {
            Some((_, member)) if crate::impact::callers::is_code_file(&self.path) => member,
            _ => name,
        }
    }

    /// Both groups of its uses were searched whole: no row listed means no such use.
    pub fn complete(&self) -> bool {
        self.coverage.calls.complete() && self.coverage.reads.complete()
    }

    pub fn removed(&self) -> bool {
        self.change
            .as_ref()
            .is_some_and(|c| c.kind == ChangeKind::Removed)
    }

    /// Its search is whole, or open only on candidate uses, each named, inside users the
    /// range changes too.
    pub(crate) fn open_only_inside(&self) -> bool {
        let inside = |s: &decide::gap::Site| {
            (self.possibly_also_changed.iter()).any(|d| d.holds(&s.path, s.line))
        };
        let (calls, reads) = (&self.coverage.calls.gaps, &self.coverage.reads.gaps);
        let mut gaps = self.gaps.iter().chain(calls).chain(reads).peekable();
        let open = gaps.peek().is_some();
        let only_inside = gaps.all(|gap| matches!(gap, Gap::Unlanded { uses, sites, .. } if *uses == sites.len() && sites.iter().all(inside)));
        only_inside && (open || self.complete())
    }

    /// The gap that limits its search most (see [`Gap::severity`]); the first of
    /// equals.
    pub fn limit(&self) -> Option<&Gap> {
        self.gaps.iter().min_by_key(|g| g.severity())
    }

    pub(crate) fn stopped(&self) -> bool {
        self.gaps.iter().any(|g| matches!(g, Gap::Stopped { .. }))
    }

    /// Nothing outside the diff uses it, and its search was whole: the definitions
    /// the range's own changes use, or removed with no reference left.
    pub fn only_in_the_diff(&self) -> bool {
        (self.removed() || !(self.also_changed.is_empty() && self.possibly_also_changed.is_empty()))
            && self.rows.is_empty()
            && self.complete()
            && self.folded.is_empty()
            && self.commits < 2
    }
}

/// A definition the cap shed, and what it had.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct OmittedDefinition {
    pub def: DefRef,
    pub shed: ShedRows,
    /// Its search was not complete when it was shed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incomplete: bool,
}

/// What the answer cap shed whole: the one count of definitions, the names that
/// fit, and the budget that shows them.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Omitted {
    pub definitions: Listing<OmittedDefinition>,
    /// The rows of every shed definition, named or not: the names are capped, this is
    /// not.
    pub shed: ShedRows,
    pub needs: u32,
    /// Of the shed definitions, named or not, those whose search was not
    /// complete: the counts that include their rows are the least there are.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub incomplete: usize,
}

#[derive(Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Deleted,
    Renamed,
    Removed,
}

/// A line that still names a path the change deleted or renamed, or a word it
/// took out of a changed file.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct StaleRef {
    pub path: String,
    pub line: u32,
    pub target: String,
    pub how: How,
    /// The new path of a renamed `target`, or the word a removal took out of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The kind of place the line sits in: a script names the path as a command, a
    /// document only talks about it.
    pub class: crate::impact::MentionClass,
}

impl From<&StaleReference> for StaleRef {
    fn from(r: &StaleReference) -> Self {
        let renamed = r.kind.strip_prefix("renamed to ");
        let removed = r.kind.strip_prefix("removed ");
        Self {
            path: r.path.clone(),
            line: r.line,
            target: r.target.clone(),
            how: if renamed.is_some() {
                How::Renamed
            } else if removed.is_some() {
                How::Removed
            } else {
                How::Deleted
            },
            to: renamed.or(removed).map(str::to_string),
            class: r.class,
        }
    }
}

/// Lines outside the diff that name a changed file by its path, or by a key it
/// changed.
#[derive(Serialize, JsonSchema, Clone, Debug, Default)]
pub struct Named {
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub by_path: Listing<PathReference>,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub by_key: Listing<PathReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub key_searches: Vec<KeySearch>,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub collections: Listing<crate::impact::output::CollectionRead>,
}

impl Named {
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
            && self.by_key.is_empty()
            && self.key_searches.is_empty()
            && self.collections.is_empty()
    }
}

/// A name no file defines, spelled in files.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Spelled {
    pub files: usize,
    pub rows: Vec<NamedFile>,
    /// What this build read as text and could not tell a definition in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<Gap>,
}

#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Tests {
    /// Whether any test file was in view: without one, an absent link says nothing.
    pub known: bool,
    /// How many call hops a static test link reaches.
    pub hops: usize,
    pub definitions_without_link: Count,
}

/// What the run did not cover as a whole.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct RunCoverage {
    pub scope: Search,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<LimitReason>,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub unanalysed: Listing<UnanalysedFile>,
    /// Of the unanalysed files left out of the listing, those outside code that only
    /// their path was searched for.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub untraced_omitted: usize,
    /// Definitions the run stopped before it searched and the cap then dropped.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub not_searched: usize,
    /// Changed files whose keys and values the capped text search left out, all or some.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub keys_unsearched: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) keys_unsearched_in: Vec<String>,
    /// How many keys and values that search left out of those files.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) keys_left_out: usize,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RangeKind {
    Committed,
    Staged,
    Worktree,
    Window,
    Symbol,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct Range {
    pub kind: RangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_tree: Option<String>,
    /// Commits the range holds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub commits: usize,
    /// The newest of those commits' messages, subject and body: locate and pack
    /// carry them, impact does not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<String>,
}

#[derive(Serialize, JsonSchema, Clone, Debug, Default)]
pub struct Inventory {
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub changed: Listing<String>,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub untracked: Listing<String>,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub deleted: Listing<String>,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub lockfiles: Listing<String>,
    /// Files the run withheld (ignore rules, secret names): not read.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub withheld: usize,
}

impl Inventory {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
            && self.untracked.is_empty()
            && self.deleted.is_empty()
            && self.lockfiles.is_empty()
            && self.withheld == 0
    }
}

/// The totals the Markdown header prints, from the same leaves.
#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Summary {
    pub definitions: usize,
    pub callers: Count,
    pub possible: usize,
    pub folded: usize,
    pub shed: usize,
    pub untested_callers: usize,
    pub files: usize,
    /// Changed definitions whose callers were traced; none with comments or
    /// formatting only is "callers not traced", not "no callers".
    pub traced: usize,
    /// What the answer's absence claims rest on, when it makes any: a zero count
    /// or an empty `unlisted.no_caller` is a fact of the repository under
    /// `precise` and the heuristic model's finding under `model`. `exact` and
    /// `complete` keep saying the static count is closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound: Option<Bound>,
}

/// What an absence claim is bounded by.
#[derive(Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Bound {
    Precise,
    Model,
}

/// The cap the answer was fitted to.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct Fit {
    /// The budget asked for; absent when the run sized the answer itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<u32>,
    pub cap: u32,
    /// What showing everything would take, to the next hundred tokens; absent
    /// until a fit measured it.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub needs: u32,
    /// Set when the least the answer can say still outgrows the cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub least: Option<u32>,
    /// Tokens the cap does not charge: a raw diff, which is input verbatim.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub exempt: u32,
}

#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Provenance {
    pub engine: crate::run_provenance::Engine,
}

#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct ImpactV2 {
    pub schema: &'static str,
    pub name: String,
    pub provenance: Provenance,
    pub range: Range,
    /// The name asked for, on a `--symbol` query.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spelled: Option<Spelled>,
    #[serde(default, skip_serializing_if = "Inventory::is_empty")]
    pub inventory: Inventory,
    pub definitions: Vec<Definition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<Omitted>,
    #[serde(default, skip_serializing_if = "Unlisted::is_empty")]
    pub unlisted: Unlisted,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub contracts: Listing<Contract>,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub stale: Listing<StaleRef>,
    #[serde(default, skip_serializing_if = "Named::is_empty")]
    pub named: Named,
    #[serde(default, skip_serializing_if = "Listing::is_empty")]
    pub deleted_modules: Listing<DeletedModule>,
    pub tests: Tests,
    pub coverage: RunCoverage,
    /// Nothing outside the diff depends on the change, and no search left a gap.
    pub empty: bool,
    pub summary: Summary,
    pub fit: Fit,
}

/// JSON Schema 2020-12 for `diffctx.impact.v2`.
pub fn impact_v2_schema() -> serde_json::Value {
    let mut generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let schema = generator.root_schema_for::<ImpactV2>();
    serde_json::to_value(schema).expect("schema serializes")
}

// ---- v1 -> v2, field by field

pub(crate) fn range_kind(spec: Option<&str>, index_tree: Option<&str>, symbol: bool) -> RangeKind {
    if symbol {
        return RangeKind::Symbol;
    }
    let digits_then_unit = |s: &str| {
        let unit = s.trim_start_matches(|c: char| c.is_ascii_digit());
        unit.len() < s.len() && !unit.is_empty() && unit.chars().all(|c| c.is_ascii_alphabetic())
    };
    match spec {
        _ if index_tree.is_some() => RangeKind::Staged,
        None | Some("HEAD") => RangeKind::Worktree,
        Some(s) if s.contains("..") => RangeKind::Committed,
        Some(s) if digits_then_unit(s) => RangeKind::Window,
        Some(_) => RangeKind::Committed,
    }
}

impl ImpactV2 {
    /// The v2 answer of a v1 one. `hops` is the call depth static test links reach
    /// (the engine's constant). Where v1 did not carry a fact (a change's delta, the
    /// split of shed rows) the field says so by its absence or by `unclassified`.
    pub fn from_v1(v1: &ImpactOutput, hops: usize) -> Self {
        let unread = impact::deliver::unread_gap(&v1.changed);
        let scope = impact::coverage::scope_coverage(v1).with(unread);
        let listing = |items: &[String], omitted: usize| Listing::of(items.to_vec(), omitted);
        let (omitted_entry, listed): (Vec<&ChangedSymbol>, Vec<&ChangedSymbol>) = v1
            .changed
            .iter()
            .partition(|c| matches!(c.unresolved, Some(Unknown::Omitted { .. })));
        let omitted = omitted_entry.first().and_then(|entry| {
            let Some(Unknown::Omitted {
                needs,
                count,
                incomplete,
            }) = &entry.unresolved
            else {
                return None;
            };
            let named = entry
                .omitted
                .iter()
                .map(|d| OmittedDefinition {
                    def: DefRef {
                        lines: d.lines.clone(),
                        ..DefRef::parse(&d.definition)
                    },
                    shed: d.shed,
                    incomplete: d.incomplete,
                })
                .collect::<Vec<_>>();
            let total = *count;
            Some(Omitted {
                definitions: Listing {
                    total: total.max(named.len()),
                    items: named,
                },
                shed: entry.shed,
                needs: *needs,
                incomplete: *incomplete,
            })
        });
        let symbol_query = v1.symbol.is_some();
        let mut doc = Self {
            schema: IMPACT_SCHEMA_V2,
            name: v1.name.clone(),
            provenance: Provenance {
                engine: crate::run_provenance::Engine {
                    name: "diffctx",
                    version: env!("CARGO_PKG_VERSION"),
                    build: option_env!("DIFFCTX_BUILD_SHA"),
                },
            },
            range: Range {
                kind: range_kind(v1.range.as_deref(), v1.index_tree.as_deref(), symbol_query),
                spec: v1.range.clone(),
                index_tree: v1.index_tree.clone(),
                commits: v1.commit_count,
                messages: Vec::new(),
            },
            symbol: v1.symbol.clone(),
            spelled: v1.symbol_named.as_ref().map(|named| Spelled {
                files: named.files,
                rows: named.rows.clone(),
                gap: (!named.unread.is_empty()).then_some(Gap::Unaccounted {
                    reason: decide::gap::Reason::NotRead,
                    files: named.unread.len(),
                    detail: None,
                }),
            }),
            inventory: Inventory {
                changed: listing(&v1.changed_files, v1.changed_files_omitted),
                untracked: listing(&v1.untracked_files, v1.untracked_files_omitted),
                deleted: listing(&v1.deleted_files, 0),
                lockfiles: listing(&v1.lockfile_changes, 0),
                withheld: v1.withheld_files,
            },
            definitions: listed
                .iter()
                .map(|c| definition(c, v1.tests_known, symbol_query))
                .collect(),
            omitted,
            unlisted: Unlisted {
                no_caller: Listing::of(unreached(&v1.untested_unlisted), 0),
                called_in_diff: Listing::of(unreached(&v1.untested_called_in_diff), 0),
                entered_by: Listing::of(
                    v1.entry_unlisted
                        .iter()
                        .map(|text| {
                            let (def, role) = split_role(text);
                            Entered {
                                def: DefRef::parse(def),
                                role: role.as_deref().unwrap_or("").to_string(),
                            }
                        })
                        .collect(),
                    0,
                ),
                layout_only: Listing::of(refs(&v1.layout_only), v1.layout_only_omitted),
            },
            contracts: Listing::of(v1.contracts.clone(), v1.contracts_omitted),
            stale: Listing::of(
                v1.stale_references.iter().map(StaleRef::from).collect(),
                v1.stale_references_omitted,
            ),
            named: Named {
                by_path: Listing::of(
                    v1.named_by
                        .iter()
                        .filter(|r| r.key.is_none())
                        .cloned()
                        .collect(),
                    v1.named_by_path_omitted,
                ),
                by_key: Listing::of(
                    v1.named_by
                        .iter()
                        .filter(|r| r.key.is_some())
                        .cloned()
                        .collect(),
                    v1.named_by_key_omitted,
                ),
                key_searches: v1.key_searches.clone(),
                collections: Listing::of(v1.collection_reads.clone(), v1.collection_reads_omitted),
            },
            deleted_modules: Listing::of(v1.deleted_modules.clone(), v1.deleted_modules_omitted),
            tests: Tests {
                known: v1.tests_known,
                hops,
                definitions_without_link: Count {
                    n: v1.untested_definitions,
                    basis: Basis::of(&scope, None),
                },
            },
            coverage: RunCoverage {
                scope: Search::of(&scope, "", None),
                limits: v1.limits.clone(),
                unanalysed: Listing::of(v1.unanalysed_files.clone(), v1.unanalysed_files_omitted),
                untraced_omitted: v1.untraced_omitted,
                not_searched: v1.unfinished_omitted,
                keys_unsearched: v1.key_files_unsearched.len(),
                keys_unsearched_in: v1.key_files_unsearched.keys().cloned().collect(),
                keys_left_out: v1.key_files_unsearched.values().sum(),
            },
            empty: v1.empty,
            // Filled below from the document's own leaves.
            summary: Summary {
                definitions: 0,
                callers: Count::at_least(0),
                possible: 0,
                folded: 0,
                shed: 0,
                untested_callers: 0,
                files: 0,
                traced: v1.traced_definitions,
                bound: None,
            },
            fit: Fit {
                asked: None,
                cap: v1.cap,
                needs: v1.needs,
                least: v1.budget_needed,
                exempt: 0,
            },
        };
        super::one_row_per_fact(&mut doc.definitions);
        doc.summary = Tally::of(&doc).summary(v1.traced_definitions);
        doc
    }
}

fn refs(labels: &[String]) -> Vec<DefRef> {
    labels.iter().map(|l| DefRef::parse(l)).collect()
}

fn unreached(labels: &[String]) -> Vec<Unreached> {
    labels.iter().map(|l| Unreached::parse(l)).collect()
}
