//! The accounting of every changed definition's occurrences. It runs for every
//! answer and its hedges are what stands in the way of `Complete`
//! (`Coverage::close`). Under `DIFFCTX_DEBUG_OCCURRENCES=<file>` it also appends
//! one JSON line per occurrence and per (definition, relation).

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::Arc;

use serde_json::json;

use super::alias::alias_use;
use super::rows::{CONFINED, Confined};
use super::{
    Account, Accounted, Alias, AliasScope, Basis, Class, Entry, Implicit, Known, Occurrence,
    Outcome, Reason, Unread, ValuePlace, Verdict, View, Witness, admitted, callee_of,
    close_aliases, entered, implicit_kinds, outcomes, value_use,
};
use crate::tokens::{Names, TokenIndex};
use diffctx_facts::facts::{
    DefKind, Fact, FactsCache, FileFacts, Language, Name, Visibility, facts_of, text_of_facts,
};
use diffctx_resolve::resolve::{Definition, Relation, USES, UnresolvedReason};
use diffctx_resolve::vocabulary::family::{Family, Group};
use diffctx_snapshot::snapshot::{AnalysisContext, Loss, RepoPath, SideTag};

const ENV: &str = "DIFFCTX_DEBUG_OCCURRENCES";

/// The file the knob names, opened for appending; `None` when it is unset.
pub fn sink() -> Option<File> {
    let path = std::env::var_os(ENV)?;
    let file = OpenOptions::new().create(true).append(true).open(path);
    file.map_err(|error| eprintln!("{ENV}: {error}")).ok()
}

/// The lines already written: a definition's occurrences once per side, a pair
/// once per relation, however many times the cell asks.
pub type Written = HashSet<(String, String, Option<&'static str>)>;

fn append(out: &mut File, lines: &str) {
    if let Err(error) = out.write_all(lines.as_bytes()) {
        eprintln!("{ENV}: {error}");
    }
}

/// What the cell knows of one changed definition's group, as the accounting asks. The cell is the
/// only caller and the seal is as sound as what it supplies here: the names, the reach, the lost files.
pub struct Shadow<'a> {
    pub ctx: &'a AnalysisContext,
    pub cache: &'a FactsCache,
    pub family: Family,
    pub view: &'a View<'a>,
    /// The head's files the resolver read, by path.
    pub files: &'a [FileFacts],
    /// What the run lost of a file: it is unread, whatever its facts say.
    pub lost: &'a dyn Fn(&RepoPath) -> Option<Loss>,
    pub tokens: &'a TokenIndex,
    /// Uses named in code a shell script hands to the definition's runtime, found once.
    pub embedded: OnceCell<Vec<Entry>>,
    pub reach: &'a dyn Fn(&str) -> bool,
    /// Files the resolver read that no extension puts in the group.
    pub outside: &'a [RepoPath],
    /// The reference names of the definition.
    pub names: &'a [String],
    /// What else stands in the way of every relation of use: the run's gaps.
    pub gaps: &'a [&'a dyn Display],
    /// The changed definitions nested in this one, and whether every one is whole
    /// and unused (only asked for when the lines are written).
    pub held: usize,
    pub nested: bool,
    /// Where the account's reach was cut, when the identity is checked on this path.
    #[cfg(debug_assertions)]
    pub identity: Option<super::identity::Bounds<'a>>,
}

#[derive(Default)]
struct Found {
    entries: Vec<Entry>,
    unread: HashMap<RepoPath, Loss>,
    quoted: usize,
    elsewhere: HashSet<(RepoPath, u32)>,
    #[cfg(debug_assertions)]
    identity: Option<super::identity::Ledger>,
}

/// Whether `bytes` of `text` is a whole quoted string.
pub(super) fn quoted(text: &[u8], bytes: &std::ops::Range<u32>) -> bool {
    let (start, end) = (bytes.start as usize, bytes.end as usize);
    let open = start.checked_sub(1).and_then(|at| text.get(at));
    open.is_some_and(|quote| b"\"'`".contains(quote)) && text.get(end) == open
}

/// Whether an import binds `name`, or takes it under another.
fn binds(fact: &Fact, name: &Name) -> bool {
    matches!(fact, Fact::Import(import) if import.default.as_ref() == Some(name)
        || import.names.iter().any(|(own, alias)| own == name || alias.as_ref() == Some(name)))
}

fn label(definition: &Definition) -> String {
    let local = &definition.key.local;
    let names = local.container.iter().chain([&local.name]);
    let path: Vec<&str> = names.map(Name::as_str).collect();
    format!("{}::{}", definition.file, path.join("."))
}

impl Shadow<'_> {
    /// Accounts each of `definitions` at its side and merges what was found.
    pub fn write_all<'d>(
        &self,
        mut out: Option<File>,
        written: &mut Written,
        definitions: impl IntoIterator<Item = (&'d Definition, SideTag, Known)>,
    ) -> Accounted {
        let mut all = Accounted {
            hedges: Vec::new(),
            definitions: 0,
            unused: true,
            elsewhere: HashSet::new(),
            quoted: 0,
        };
        for (definition, side, known) in definitions {
            let done = self.write(out.as_mut(), written, definition, side, known);
            all.hedges.extend(done.hedges);
            all.definitions = all.definitions.saturating_add(done.definitions);
            all.unused &= done.unused;
            all.elsewhere.extend(done.elsewhere);
            all.quoted = all.quoted.saturating_add(done.quoted);
        }
        all
    }

    /// Accounts `definition`, read at `side`, and appends its lines to `out` when
    /// there is one.
    fn write(
        &self,
        out: Option<&mut File>,
        written: &mut Written,
        definition: &Definition,
        side: SideTag,
        known: Known,
    ) -> Accounted {
        let writing = out.is_some();
        let (def, side_text, family) = (
            label(definition),
            format!("{side:?}").to_lowercase(),
            format!("{:?}", self.family).to_lowercase(),
        );
        let mut once = |relation: Option<Relation>| {
            writing
                && written.insert((def.clone(), side_text.clone(), relation.map(Relation::name)))
        };
        // The relations of use, then those an unexplained occurrence may be a use
        // through that the answer has no coverage of.
        let unanswered = admitted(definition.kind)
            .iter()
            .filter(|relation| !USES.contains(relation))
            .map(|relation| (*relation, &[][..]));
        let pairs: Vec<(Relation, &[&dyn Display])> = (USES.iter())
            .map(|relation| (*relation, self.gaps))
            .chain(unanswered)
            .collect();
        let first = once(None);
        let mut found = Found::default();
        #[cfg(debug_assertions)]
        {
            found.identity = (self.identity.as_ref())
                .and_then(|_| super::identity::Ledger::open(&def, &side_text));
        }
        let names: Vec<Name> = self
            .names
            .iter()
            .map(|name| Name::from(name.as_str()))
            .collect();
        let (_, alias_bound) = close_aliases(&names, |name, scope| {
            self.account_name(&mut found, definition, name, scope)
        });
        #[cfg(debug_assertions)]
        let matched = found.entries.len();
        found.entries.extend(self.unnamed(definition));
        let embedded = self.embedded.get_or_init(|| self.embedded_uses(definition));
        found.entries.extend_from_slice(embedded);
        #[cfg(debug_assertions)]
        if let (Some(mut ledger), Some(bounds)) = (found.identity.take(), &self.identity) {
            let group = self.tokens.group(self.family.group());
            let listing: Vec<RepoPath> = (self.cache.listing(&self.ctx.head).ok())
                .map(|listing| listing.entries.iter().map(|e| e.path.clone()).collect())
                .unwrap_or_default();
            ledger.universe(&super::identity::Universe {
                group: group.files(),
                outside: self.outside,
                listing,
                read: &|path: &RepoPath| self.ctx.head.read(path).ok().flatten(),
                bounds,
            });
            ledger.finish(found.entries[matched..].len());
        }
        let admits_calls = admitted(definition.kind).contains(&Relation::Calls);
        let leaks_into = if definition.kind == DefKind::Class
            && matches!(self.family, Family::Python | Family::TypeScript)
        {
            Some(Relation::Instantiates)
        } else {
            admits_calls.then_some(Relation::Calls)
        };
        let container = definition.key.local.container.first().map(Name::as_str);
        let consumed_by_reading = match self.family {
            Family::Config => definition.kind == DefKind::Object,
            // A module's output: the readers the repository holds are never all of them.
            Family::Terraform => container == Some("output"),
            _ => false,
        };
        let implicit = match facts_of(self.ctx, side, self.cache, &definition.file) {
            Ok(Some(home)) => home
                .defs()
                .find(|def| home.key(&def.local) == definition.key)
                .map_or_else(Vec::new, |def| {
                    let known = Known {
                        consumed_outside: known.consumed_outside && consumed_by_reading,
                        exported: self.view.exported(&definition.key),
                        ..known
                    };
                    let mut kinds = implicit_kinds(&home, def, known);
                    if entered(&home, def) {
                        kinds.retain(|kind| *kind != Implicit::Entry);
                    }
                    kinds
                }),
            _ => Vec::new(),
        };
        let unread: Vec<Unread> = (found.unread.iter())
            .map(|(file, loss)| Unread {
                file: file.clone(),
                loss: loss.clone(),
            })
            .collect();
        let mut lines = String::new();
        let mut trees = HashMap::new();
        for entry in found.entries.iter().filter(|_| first) {
            let at = &entry.occurrence;
            lines.push_str(
                &json!({
                    "def": def, "side": side_text, "family": family,
                    "file": at.file.as_str(), "line": at.line,
                    "bytes": [at.bytes.start, at.bytes.end],
                    "class": at.class.as_str(), "outcome": entry.outcome.as_str(),
                    "basis": entry.basis_str(),
                    "relation": entry.relation.map(Relation::name),
                    "detail": format!("{:?}", entry.outcome),
                    "position": self.position(&mut trees, at),
                })
                .to_string(),
            );
            lines.push('\n');
        }
        let (mut whole, mut hedges) = (true, Vec::new());
        let unused = found.entries.iter().all(|entry| {
            matches!(
                entry.outcome,
                Outcome::Declaration | Outcome::NotOurs { .. }
            )
        });
        for (relation, gaps) in pairs {
            let mut account = Account::over(relation, definition.kind, &found.entries);
            account.unread.clone_from(&unread);
            account.implicit.clone_from(&implicit);
            account.admits_calls = admits_calls;
            account.leaks_into = leaks_into;
            account.consumed_by_reading = consumed_by_reading;
            account.alias_bound = alias_bound;
            let verdict = account.verdict();
            let complete = verdict.is_complete() && gaps.is_empty();
            whole &= complete;
            if let Verdict::Partial(stuck) = &verdict {
                hedges.extend(stuck.iter().map(|hedge| (relation, hedge.clone())));
            }
            if !once(Some(relation)) {
                continue;
            }
            let reasons: Vec<String> = match &verdict {
                Verdict::Complete(_) => Vec::new(),
                Verdict::Partial(stuck) => stuck.iter().map(ToString::to_string).collect(),
            };
            let gaps: Vec<String> = gaps.iter().map(ToString::to_string).collect();
            lines.push_str(
                &json!({
                    "def": def, "side": side_text, "relation": relation.name(),
                    "occurrences": verdict.as_str(),
                    "reasons": reasons, "gaps": gaps, "complete": complete,
                })
                .to_string(),
            );
            lines.push('\n');
        }
        whole &= self.nested;
        if writing
            && self.held > 0
            && written.insert((def.clone(), side_text.clone(), Some("holder")))
        {
            let line = json!({
                "def": def, "side": side_text, "holder": true, "held": self.held,
                "complete": whole,
            });
            lines.push_str(&format!("{line}\n"));
        }
        if let Some(out) = out {
            append(out, &lines);
        }
        Accounted {
            hedges,
            definitions: 1,
            unused,
            quoted: found.quoted,
            elsewhere: if side == SideTag::Head {
                found.elsewhere
            } else {
                HashSet::new()
            },
        }
    }

    /// Accounts the occurrences of one name, a reference name of the definition
    /// (`scope` is `None`) or an alias found before, and returns the aliases they
    /// make. A use of an alias is a use of the definition: it is read as a value
    /// position or an alias again; a call through it is a candidate no row settles
    /// until one lists its site, and else it stays `ours`.
    fn account_name(
        &self,
        found: &mut Found,
        definition: &Definition,
        name: &Name,
        scope: Option<&AliasScope>,
    ) -> Vec<Alias> {
        let mut aliases = Vec::new();
        #[cfg(debug_assertions)]
        if let Some(ledger) = &mut found.identity {
            ledger.name(name, scope);
        }
        let alone = OnceCell::new();
        for file in self.spelling(name) {
            if matches!(scope, Some(AliasScope::File(only)) if *only != file) {
                continue;
            }
            let lost = (self.lost)(&file);
            let Some((facts, text)) = self.read(&file).filter(|_| lost.is_none()) else {
                #[cfg(debug_assertions)]
                if let Some(ledger) = &mut found.identity {
                    let text = self.ctx.head.read(&file).ok().flatten();
                    ledger.unread(name, &file, text.as_deref());
                }
                let loss = lost.unwrap_or_else(|| self.unread(&file));
                found.unread.entry(file).or_insert(loss);
                continue;
            };
            let done = outcomes(self.view, facts, &text, definition, &[name.as_str()]);
            let other_project = self.view.manifests_whole()
                && !(self.ctx.workspace).may_reference(file.as_str(), definition.file.as_str());
            found.quoted = found.quoted.saturating_add(done.quoted);
            #[cfg(debug_assertions)]
            let (first, mentions, comments) = (found.entries.len(), done.mentions, done.comments);
            if done.lost && done.entries.is_empty() {
                #[cfg(debug_assertions)]
                if let Some(ledger) = &mut found.identity {
                    ledger.unread(name, &file, Some(&text));
                }
                let loss =
                    (facts.losses().into_iter().next()).unwrap_or_else(|| self.unread(&file));
                found.unread.entry(file).or_insert(loss);
                continue;
            }
            let confined = (CONFINED.iter()).find(|row| {
                scope.is_none()
                    && row.0 == self.family
                    && facts.path != definition.file
                    && self.family.has(facts.language())
                    && !facts.blob.facts.iter().any(|fact| binds(fact, name))
                    && *alone.get_or_init(|| self.confined(definition, row.1))
            });
            for mut entry in done.entries {
                let witness = match &entry.outcome {
                    Outcome::Candidate(_) if other_project => {
                        Some(Witness::OtherProject(definition.file.clone()))
                    }
                    Outcome::Candidate(reason)
                        if confined.is_some_and(|row| match row.1 {
                            Confined::AllBut(_) => true,
                            Confined::TopLevel => reason.by_name_alone(),
                            // A builder generated from a private field is called by its name.
                            Confined::Member => {
                                reason.by_name_alone()
                                    && (definition.kind != DefKind::Field
                                        || matches!(
                                            entry.relation,
                                            Some(Relation::Reads | Relation::Writes)
                                        ))
                            }
                        }) =>
                    {
                        Some(Witness::OtherModule(facts.path.clone()))
                    }
                    _ => None,
                };
                if let Some(witness) = witness {
                    entry.outcome = Outcome::NotOurs { witness };
                    entry.basis = Basis::Witnessed;
                }
                let through = scope
                    .is_some_and(|scope| alias_use(self.files, facts, &text, name, scope, &entry));
                if through {
                    entry.outcome = Outcome::Ours;
                    entry.basis = Basis::Resolved;
                }
                if matches!(entry.outcome, Outcome::Ours) {
                    let relation = entry.relation.filter(|_| !through);
                    let bytes = &entry.occurrence.bytes;
                    if let Some((outcome, basis)) =
                        value_use(facts, &text, bytes, definition.kind, relation)
                    {
                        if matches!(outcome, Outcome::Leak(ValuePlace::Argument)) {
                            entry.passed_to = callee_of(&text, bytes);
                        }
                        entry.outcome = outcome;
                        entry.basis = basis;
                        if matches!(entry.outcome, Outcome::Candidate(_)) {
                            entry.relation = Some(if definition.kind == DefKind::Class {
                                Relation::Instantiates
                            } else {
                                Relation::Calls
                            });
                        }
                    } else if through
                        && matches!(
                            entry.relation,
                            Some(Relation::Calls | Relation::Instantiates)
                        )
                    {
                        // The row of this use goes to the alias's own variable, never to the
                        // definition: unsettled until a resolved use lists its site.
                        entry.outcome = Outcome::Candidate(Reason::Unexplained);
                        entry.basis = Basis::Unproven;
                    }
                }
                if let Outcome::Alias(alias) = &entry.outcome {
                    aliases.push(alias.clone());
                }
                // The answer also searches a page's markup as text.
                let page = matches!(facts.language(), Language::Html | Language::Astro);
                let other = match &entry.outcome {
                    Outcome::NotOurs {
                        witness: Witness::OtherDefinition(_),
                    } => page || quoted(&text, &entry.occurrence.bytes),
                    Outcome::Declaration => page,
                    _ => false,
                };
                if other {
                    found
                        .elsewhere
                        .insert((entry.occurrence.file.clone(), entry.occurrence.line));
                }
                found.entries.push(entry);
            }
            #[cfg(debug_assertions)]
            if let Some(ledger) = found.identity.as_mut() {
                ledger.file(
                    name,
                    facts,
                    &text,
                    &found.entries[first..],
                    mentions,
                    comments,
                );
            }
        }
        aliases
    }

    /// A candidate at each use that spells no name, in files in reach that may
    /// reference the definition.
    fn unnamed<'s>(&'s self, definition: &'s Definition) -> impl Iterator<Item = Entry> + 's {
        let may = |file: &RepoPath| {
            (self.reach)(file.as_str())
                && self
                    .ctx
                    .workspace
                    .may_reference(file.as_str(), definition.file.as_str())
        };
        self.view
            .unnamed(definition.kind)
            .filter(move |binding| may(&binding.file))
            .map(|binding| Entry {
                occurrence: Occurrence {
                    file: binding.file.clone(),
                    bytes: binding.site.bytes.clone(),
                    line: binding.site.lines.0,
                    class: Class::Code,
                },
                relation: Some(binding.relation),
                outcome: Outcome::Candidate(Reason::Unresolved(UnresolvedReason::Opaque)),
                basis: Basis::Unproven,
                passed_to: None,
            })
    }

    /// The shell scripts that run the definition's runtime on code naming it
    /// (`python - <<EOF`, `node -e`), each at its command: nothing reads that code,
    /// so the use is a candidate (#427).
    fn embedded_uses(&self, definition: &Definition) -> Vec<Entry> {
        let runtime = diffctx_base::languages::runtime_of(definition.file.as_str());
        if !matches!(runtime.as_str(), "python" | "js") {
            return Vec::new();
        }
        let scripts = self.tokens.group(Group::Family(Family::Shell));
        let spelling = scripts.spelling(&Names::new(self.names.iter().map(String::as_str)));
        // A read past the run's deadline fails: the walk ends there at no cost.
        (spelling.into_iter())
            .map(|at| &scripts.files()[at as usize])
            .filter(|file| (self.reach)(file.as_str()))
            .filter_map(|file| {
                let text = self.ctx.head.read(file).ok().flatten()?;
                let text = String::from_utf8_lossy(&text);
                let (line, bytes) =
                    (self.tokens).embedded_naming(file, &text, &runtime, self.names)?;
                Some(Entry {
                    occurrence: Occurrence {
                        file: file.clone(),
                        bytes,
                        line,
                        class: Class::Code,
                    },
                    relation: None,
                    outcome: Outcome::Candidate(Reason::Embedded),
                    basis: Basis::Unproven,
                    passed_to: None,
                })
            })
            .collect()
    }

    /// The files of the group in reach that spell `name`, or could not be tokenised.
    fn spelling(&self, name: &Name) -> Vec<RepoPath> {
        let tokens = self.tokens.group(self.family.group());
        let mut at = tokens.spelling(&Names::new([name.as_str()]));
        at.extend_from_slice(tokens.unread());
        at.sort_unstable();
        at.dedup();
        at.into_iter()
            .map(|at| &tokens.files()[at as usize])
            .chain(self.outside)
            .filter(|file| (self.reach)(file.as_str()))
            .cloned()
            .collect()
    }

    /// Why no occurrence of `file` was read: the listing names it as not read as
    /// source (too large, a symlink, ...), else no extractor reads its language,
    /// else the read failed.
    fn unread(&self, file: &RepoPath) -> Loss {
        let listed = match self.cache.listing(&self.ctx.head) {
            Ok(listing) => (listing.not_analysed.iter())
                .find(|(path, _)| path == file)
                .map(|(_, reason)| *reason),
            Err(_) => None,
        };
        listed.map_or_else(
            || {
                if self.facts_of(file).is_none() {
                    Loss::Unsupported { path: file.clone() }
                } else {
                    Loss::ReadFailed {
                        path: file.clone(),
                        side: SideTag::Head,
                    }
                }
            },
            |reason| Loss::NotAnalysed {
                path: file.clone(),
                reason,
            },
        )
    }

    fn facts_of(&self, file: &RepoPath) -> Option<&FileFacts> {
        let at = self.files.partition_point(|facts| facts.path < *file);
        self.files.get(at).filter(|facts| facts.path == *file)
    }

    /// Whether only the file of `definition` can name it (a row of `CONFINED`), on either side of
    /// the change. A private name its file also writes as a property may be read off the object.
    fn confined(&self, definition: &Definition, what: Confined) -> bool {
        let Some((home, text)) = self.read(&definition.file) else {
            return false;
        };
        let local = &definition.key.local;
        let hidden = |facts: &FileFacts| {
            (facts.defs()).all(|def| {
                def.local != *local
                    || match what {
                        Confined::AllBut(kept) => {
                            !(def.signature.as_deref()).is_some_and(|line| line.starts_with(kept))
                        }
                        _ => def.visibility == Visibility::Private,
                    }
            })
        };
        let name = local.name.as_str();
        let word =
            |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || b"_$".contains(b));
        let property = |at: usize| {
            let (before, after) = (&text[..at], &text[at + name.len()..]);
            let (open, close) = (before.trim_ascii_end(), after.trim_ascii_start());
            let is = |byte: Option<&u8>, of: &[u8]| byte.is_some_and(|b| of.contains(b));
            !(home.defs())
                .any(|def| def.local == *local && def.name_span.bytes.start as usize == at)
                && ![before.last(), after.first()].into_iter().any(word)
                && (is(open.last(), b".\"'`")
                    || is(close.first(), b":")
                    || is(open.last(), b"{,") && is(close.first(), b",}"))
        };
        let base = facts_of(self.ctx, SideTag::Base, self.cache, &definition.file);
        let module = |fact| matches!(fact, &Fact::Import(_) | &Fact::Export(_));
        let private = hidden(home) && base.is_ok_and(|base| base.is_none_or(|base| hidden(&base)));
        if what != Confined::TopLevel {
            return private && (what != Confined::Member || !local.container.is_empty());
        }
        private
            && local.container.is_empty()
            && !home.path.as_str().contains(".d.")
            && home.blob.facts.iter().any(module)
            && !(0..text.len()).any(|at| text[at..].starts_with(name.as_bytes()) && property(at))
    }

    fn read(&self, file: &RepoPath) -> Option<(&FileFacts, Arc<[u8]>)> {
        let facts = self.facts_of(file)?;
        let text = self.ctx.head.read(file).ok().flatten()?;
        Some((facts, text_of_facts(&text)))
    }

    /// The grammar's parent node kind and field of the identifier: a re-parse of
    /// the file, once per file, here only.
    fn position(
        &self,
        trees: &mut HashMap<RepoPath, Option<diffctx_facts::parsers::Syntax>>,
        at: &Occurrence,
    ) -> Option<String> {
        let tree = trees.entry(at.file.clone()).or_insert_with(|| {
            let text = self.ctx.head.read(&at.file).ok().flatten()?;
            let text = std::str::from_utf8(&text).ok()?;
            diffctx_facts::parsers::Syntax::of_file(at.file.as_str(), text)
        });
        tree.as_ref()?
            .position(at.bytes.start as usize, at.bytes.end as usize)
    }
}
