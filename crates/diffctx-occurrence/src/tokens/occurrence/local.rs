//! The accounts of a name that is no definition: a local its enclosing body binds, which nothing
//! outside that body can spell, and a module its importers bind. Every spelling in the files is one
//! record, sealed like a definition's.

use std::collections::HashSet;
use std::ops::Range;

#[cfg(debug_assertions)]
use diffctx_facts::facts::Name;
use diffctx_facts::facts::{DefKind, Fact, FileFacts, Local, Span};
use diffctx_resolve::resolve::{Relation, USES};
use diffctx_snapshot::snapshot::{Bytes, Loss, RepoPath, SideTag};

use super::debug::quoted;
use super::{
    Account, Accounted, Basis, Case, Entry, Outcome, Reason, Sealed, Unread, Verdict, Witness, scan,
};

/// The sealed account of `local`, which lives in `body`. `calls` are the spellings the scope reading
/// found calling it, `hidden` those another local of the name holds (with its site), `beyond` those it
/// puts where the local is not in force. Any other spelling in the body is a candidate; one outside it
/// is another name.
pub fn account_local(
    file: &FileFacts,
    text: &[u8],
    local: &Local,
    body: &Range<u32>,
    calls: &[Range<u32>],
    hidden: &[(Range<u32>, Span)],
    beyond: &[Range<u32>],
) -> [Sealed; 6] {
    let found = scan(
        file,
        text,
        &[local.name.as_str()],
        Case::of(file.language()),
    );
    let lost = found.lost;
    let declared = |at: &Range<u32>| {
        file.blob.facts.iter().find_map(|fact| match fact {
            Fact::LocalBinding(bound) if bound.site.bytes == *at => Some(Basis::LocalSite),
            Fact::Definition(def) if def.name_span.bytes == *at => Some(Basis::DefinitionName),
            _ => None,
        })
    };
    let not_ours = |witness| (None, Outcome::NotOurs { witness }, Basis::Witnessed);
    let read = |at: &Range<u32>| {
        if lost {
            return (None, Outcome::Candidate(Reason::FileLost), Basis::Unproven);
        }
        if let Some(basis) = declared(at) {
            return (None, Outcome::Declaration, basis);
        }
        if calls.contains(at) {
            return (Some(Relation::Calls), Outcome::Ours, Basis::Resolved);
        }
        if let Some((_, site)) = hidden.iter().find(|(held, _)| held == at) {
            return not_ours(Witness::Local(site.clone()));
        }
        if beyond.contains(at) || at.start < body.start || body.end < at.end {
            return not_ours(Witness::Scope(local.site.clone()));
        }
        (
            None,
            Outcome::Candidate(Reason::Unexplained),
            Basis::Unproven,
        )
    };
    let entries: Vec<Entry> = found
        .code
        .into_iter()
        .map(|occurrence| {
            let (relation, outcome, basis) = read(&occurrence.bytes);
            Entry {
                occurrence,
                relation,
                outcome,
                basis,
                passed_to: None,
            }
        })
        .collect();
    #[cfg(debug_assertions)]
    if let Some(mut ledger) =
        super::identity::Ledger::open(&format!("{}::{}", file.path, local.name.as_str()), "head")
    {
        ledger.name(&local.name, None);
        ledger.file(
            &local.name,
            file,
            text,
            &entries,
            found.mentions.len(),
            found.comments,
        );
        ledger.finish(0);
    }
    let used = entries.iter().any(|entry| {
        !matches!(
            entry.outcome,
            Outcome::Declaration | Outcome::NotOurs { .. }
        )
    });
    let strings = (found.mentions.iter())
        .filter(|mention| quoted(text, &mention.bytes))
        .count();
    seal(
        |relation| Account::over(relation, DefKind::Function, &entries),
        !used,
        strings,
    )
}

/// Each relation of use sealed over the account `of` it makes.
fn seal(of: impl Fn(Relation) -> Account, unused: bool, quoted: usize) -> [Sealed; 6] {
    let hedges = USES
        .into_iter()
        .flat_map(|relation| match of(relation).verdict() {
            Verdict::Partial(stuck) => stuck
                .into_iter()
                .map(|hedge| (relation, hedge))
                .collect::<Vec<_>>(),
            Verdict::Complete(_) => Vec::new(),
        })
        .collect();
    let accounted = Accounted {
        hedges,
        definitions: 1,
        unused,
        elsewhere: HashSet::new(),
        quoted,
    };
    accounted.settle(&[], |relation, _| relation).by_relation
}

/// The sealed account of the module `module` over the Python `files` of the head, each with what was
/// read of it, spelled `name` where code names it. `imports` are the import sites the resolver
/// landed on a module, as (importing file, bytes of the site, module). A spelling inside a site that
/// lands on `module` is a use, one inside a site that lands elsewhere is another module's, any other
/// spelling is a candidate: a qualified use, a string-built path, a name another thing shares.
pub fn account_module(
    module: &RepoPath,
    name: &str,
    files: &[(RepoPath, Option<(FileFacts, Bytes)>)],
    imports: &[(RepoPath, Range<u32>, RepoPath)],
) -> [Sealed; 6] {
    #[cfg(debug_assertions)]
    let mut ledger = super::identity::Ledger::open(module.as_str(), "head");
    #[cfg(debug_assertions)]
    if let Some(ledger) = &mut ledger {
        ledger.name(&Name::from(name), None);
    }
    let (mut entries, mut unread, mut quoted_in_strings) = (Vec::new(), Vec::new(), 0);
    for (path, read) in files {
        let Some((facts, text)) = read else {
            unread.push(Unread {
                file: path.clone(),
                loss: Loss::ReadFailed {
                    path: path.clone(),
                    side: SideTag::Head,
                },
            });
            #[cfg(debug_assertions)]
            if let Some(ledger) = &mut ledger {
                ledger.unread(&Name::from(name), path, None);
            }
            continue;
        };
        let found = scan(facts, text, &[name], Case::of(facts.language()));
        let landed = |at: &Range<u32>| -> Vec<&RepoPath> {
            (imports.iter())
                .filter(|(file, site, _)| {
                    file == path && site.start <= at.start && at.end <= site.end
                })
                .map(|(_, _, lands)| lands)
                .collect()
        };
        #[cfg(debug_assertions)]
        let first = entries.len();
        for occurrence in found.code {
            let lands = landed(&occurrence.bytes);
            let (relation, outcome, basis) = if found.lost {
                (None, Outcome::Candidate(Reason::FileLost), Basis::Unproven)
            } else if lands.contains(&module) {
                (Some(Relation::Imports), Outcome::Ours, Basis::Resolved)
            } else if let Some(other) = lands.first() {
                let witness = Witness::OtherModule((*other).clone());
                (None, Outcome::NotOurs { witness }, Basis::Witnessed)
            } else {
                (
                    None,
                    Outcome::Candidate(Reason::Unexplained),
                    Basis::Unproven,
                )
            };
            entries.push(Entry {
                occurrence,
                relation,
                outcome,
                basis,
                passed_to: None,
            });
        }
        quoted_in_strings += (found.mentions.iter())
            .filter(|mention| quoted(text, &mention.bytes))
            .count();
        #[cfg(debug_assertions)]
        if let Some(ledger) = &mut ledger {
            ledger.file(
                &Name::from(name),
                facts,
                text,
                &entries[first..],
                found.mentions.len(),
                found.comments,
            );
        }
    }
    #[cfg(debug_assertions)]
    if let Some(ledger) = ledger {
        ledger.finish(0);
    }
    seal(
        |relation| {
            let mut account = Account::new(relation);
            account.entries.clone_from(&entries);
            account.unread.clone_from(&unread);
            account
        },
        false,
        quoted_in_strings,
    )
}
