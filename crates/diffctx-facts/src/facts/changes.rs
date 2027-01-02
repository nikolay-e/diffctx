//! What a range did to the definitions, from the facts of both snapshots and not
//! from the text between them: a definition moved to another file is one move, a
//! reformat is a change with nothing in its delta (#442, #540, #593, #648).
//!
//! A definition is the same on both sides when their keys are equal: a changed
//! signature is the same definition. Among the definitions left unmatched, a move
//! or a rename is declared only on an equal body hash and an unambiguous pairing;
//! an ambiguous one is `Unknown`, never a guess. Git's rename detection decides
//! only which files are read, never what is claimed about their contents.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::facts::cache::FactsCache;
use crate::facts::extractor::expired;
use crate::facts::file::{facts_of, facts_of_each};
use crate::facts::ids::Name;
use crate::facts::language::Language;
use crate::facts::model::{Def, DefKey, DefKind, Disambig, FileFacts, LocalKey};
use diffctx_snapshot::snapshot::{
    AnalysisContext, Change, ChangeKind, Decision, Loss, RepoPath, Result, SideTag, SnapshotError,
    Stage,
};

/// How many changes have their files read side by side before the walk takes
/// them: a deadline met in between costs no more than these.
const WAVE: usize = 64;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Origin {
    Same,
    /// The same definition in another module or container, name unchanged. The
    /// module change is visible in the keys: a git R100 is evidence of a moved
    /// file, not of an unchanged API.
    Moved {
        from: DefKey,
    },
    Renamed {
        from: DefKey,
    },
}

/// What differs between the two sides. All false with `Changed`: only the layout
/// (whitespace, comments) or only the place changed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Delta {
    pub signature: bool,
    pub body: bool,
    pub doc: bool,
    pub visibility: bool,
    pub decorators: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DefChange {
    Added,
    Removed,
    Changed {
        origin: Origin,
        delta: Delta,
    },
    /// Not known what happened to it, and why.
    Unknown {
        loss: Loss,
    },
}

/// One definition's change, with the files it was read from.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SemanticDef {
    /// A removed definition is under its base key, the rest under their head key.
    pub key: DefKey,
    pub change: DefChange,
    /// The file holding the definition in the base: set for a removal, a change,
    /// a move or a rename, and for an `Unknown` found on the base side.
    pub base: Option<RepoPath>,
    /// The file holding it in the head: set for an addition, a change, a move or
    /// a rename, and for an `Unknown` found on the head side.
    pub head: Option<RepoPath>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SemanticChangeSet {
    /// Sorted by key.
    pub defs: Vec<SemanticDef>,
    /// Head key to base key of each overload that another one's removal or addition
    /// renumbered, changed itself or not.
    pub renumbered: HashMap<DefKey, DefKey>,
    /// What the answer is partial for.
    pub losses: Vec<Loss>,
}

/// A definition with the file it was read from and its key on its side.
struct Item {
    path: RepoPath,
    key: DefKey,
    def: Def,
    /// Where git says the file came from, for a head item of a renamed file.
    renamed_from: Option<RepoPath>,
}

#[derive(Default)]
struct Walk {
    base: Vec<Item>,
    head: Vec<Item>,
    losses: Vec<Loss>,
    seen: HashSet<String>,
    /// Files the extractor could not fully read, on either side: a definition
    /// missing there may only be one it lost.
    unsure: HashMap<RepoPath, Loss>,
    stopped: bool,
    /// What was read ahead and not yet taken.
    ahead: HashMap<(SideTag, RepoPath), Result<Option<FileFacts>>>,
}

pub fn semantic_changes(ctx: &AnalysisContext, cache: &FactsCache) -> Result<SemanticChangeSet> {
    let mut walk = Walk::default();
    let changes = &ctx.changes.changes;
    for (at, change) in changes.iter().enumerate() {
        if !walk.stopped && expired(&ctx.run) {
            walk.stopped = true;
        }
        if walk.stopped {
            break;
        }
        if at % WAVE == 0 {
            walk.read_ahead(ctx, cache, &changes[at..changes.len().min(at + WAVE)]);
        }
        match change.decision {
            Decision::Admit => walk.collect(ctx, cache, change)?,
            Decision::NotAnalysed(reason) => {
                if Language::from_path(&change.path).is_some() {
                    walk.lose(Loss::NotAnalysed {
                        path: change.path.clone(),
                        reason,
                    });
                }
            }
            Decision::Withhold(_) => {}
        }
    }
    if ctx.changes.withheld > 0 {
        walk.lose(Loss::Withheld {
            count: ctx.changes.withheld,
        });
    }
    if walk.stopped {
        walk.lose(Loss::Deadline {
            stage: Stage::Extraction,
        });
    }
    Ok(walk.finish())
}

impl Walk {
    fn lose(&mut self, loss: Loss) {
        if self.seen.insert(format!("{loss:?}")) {
            self.losses.push(loss);
        }
    }

    /// A test that strikes the n-th read needs the reads in the walk's own order.
    fn read_ahead(&mut self, ctx: &AnalysisContext, cache: &FactsCache, wave: &[Change]) {
        if ctx.run.read_fault.is_some() || expired(&ctx.run) {
            return;
        }
        let (before, after): (Vec<_>, Vec<_>) = wave
            .iter()
            .filter(|change| matches!(change.decision, Decision::Admit))
            .map(sides)
            .unzip();
        for (side, paths) in [(SideTag::Base, before), (SideTag::Head, after)] {
            let paths: Vec<&RepoPath> = paths.into_iter().flatten().collect();
            let read = facts_of_each(ctx, side, cache, &paths);
            let keys = paths.into_iter().map(|path| (side, path.clone()));
            self.ahead.extend(keys.zip(read));
        }
    }

    fn collect(
        &mut self,
        ctx: &AnalysisContext,
        cache: &FactsCache,
        change: &Change,
    ) -> Result<()> {
        let (before, after) = sides(change);
        let old = match before {
            Some(path) => self.items(ctx, cache, SideTag::Base, path)?,
            None => Some(Vec::new()),
        };
        let new = match after {
            Some(path) => self.items(ctx, cache, SideTag::Head, path)?,
            None => Some(Vec::new()),
        };
        // A file read on one side only would read as added or removed.
        let (Some(old), Some(mut new)) = (old, new) else {
            return Ok(());
        };
        if change.kind == ChangeKind::Renamed {
            for item in &mut new {
                item.renamed_from.clone_from(&change.from);
            }
        }
        self.base.extend(old);
        self.head.extend(new);
        Ok(())
    }

    /// The definitions of one side of a file; none when that side was not read, which is a loss
    /// of the file and not of the languages beside it.
    fn items(
        &mut self,
        ctx: &AnalysisContext,
        cache: &FactsCache,
        side: SideTag,
        path: &RepoPath,
    ) -> Result<Option<Vec<Item>>> {
        let read = self.ahead.remove(&(side, path.clone()));
        match read.unwrap_or_else(|| facts_of(ctx, side, cache, path)) {
            Ok(Some(file)) => {
                for loss in file.losses() {
                    if matches!(
                        loss,
                        Loss::ParseError { .. }
                            | Loss::GrammarOutdated { .. }
                            | Loss::ExtractorFailed { .. }
                            | Loss::Deadline { .. }
                    ) {
                        self.unsure.insert(path.clone(), loss.clone());
                    }
                    self.lose(loss);
                }
                Ok(Some(
                    file.defs()
                        .map(|def| Item {
                            path: path.clone(),
                            key: file.key(&def.local),
                            def: def.clone(),
                            renamed_from: None,
                        })
                        .collect(),
                ))
            }
            Ok(None) => {
                let unsupported = Language::from_path(path)
                    .is_some_and(|language| cache.registry().get(language).is_none());
                if unsupported {
                    self.lose(Loss::Unsupported { path: path.clone() });
                }
                Ok(Some(Vec::new()))
            }
            Err(error) if error.is_interruption() => {
                self.stopped = true;
                Ok(None)
            }
            Err(SnapshotError::TooLarge { size, .. }) => {
                self.lose(Loss::TooLarge {
                    path: path.clone(),
                    size,
                });
                Ok(None)
            }
            Err(SnapshotError::Io(_)) if side == SideTag::Head => {
                self.lose(Loss::ReadFailed {
                    path: path.clone(),
                    side,
                });
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn finish(self) -> SemanticChangeSet {
        let mut found: Vec<SemanticDef> = Vec::new();
        let overloads = self.pair_overloads();
        let renumbered = (overloads.iter())
            .filter_map(|(before, after)| {
                Some((&self.head[(*after)?].key, &self.base[*before].key))
            })
            .filter(|(head, base)| head != base)
            .map(|(head, base)| (head.clone(), base.clone()))
            .collect();
        let (removed, added) = self.pair_by_key(&mut found, &overloads);
        let (removed, added) = self.pair_by_body(&mut found, removed, added);
        for index in removed {
            let item = &self.base[index];
            let change = self.unmatched(item, DefChange::Removed);
            found.push(entry(&item.key, change, Some(&item.path), None));
        }
        for index in added {
            let item = &self.head[index];
            let change = self.unmatched(item, DefChange::Added);
            found.push(entry(&item.key, change, None, Some(&item.path)));
        }
        found.sort_by(|a, b| {
            a.key
                .cmp(&b.key)
                .then_with(|| rank(&a.change).cmp(&rank(&b.change)))
        });
        SemanticChangeSet {
            defs: found,
            renumbered,
            losses: self.losses,
        }
    }

    /// An unmatched definition of a file the parser could not fully read may only
    /// be one it lost.
    fn unmatched(&self, item: &Item, plain: DefChange) -> DefChange {
        match self.unsure.get(&item.path) {
            Some(loss) => DefChange::Unknown { loss: loss.clone() },
            None => plain,
        }
    }

    /// Pairs equal keys, in source order where one key repeats (a redefinition),
    /// the one in the same file first: a package is one module, so a key may
    /// stand in two files, and a pair across them is a move.
    /// Returns what is left of the base and of the head, as indexes.
    fn pair_by_key(
        &self,
        found: &mut Vec<SemanticDef>,
        overloads: &HashMap<usize, Option<usize>>,
    ) -> (Vec<usize>, Vec<usize>) {
        let same_file = |before: &Item, after: &Item| {
            after.path == before.path || after.renamed_from.as_ref() == Some(&before.path)
        };
        let mut taken = vec![false; self.head.len()];
        for at in overloads.values().flatten() {
            taken[*at] = true;
        }
        let mut waiting: HashMap<&DefKey, VecDeque<usize>> = HashMap::new();
        for (index, item) in self.head.iter().enumerate().filter(|(at, _)| !taken[*at]) {
            waiting.entry(&item.key).or_default().push_back(index);
        }
        let mut removed = Vec::new();
        for (index, before) in self.base.iter().enumerate() {
            let known = overloads.get(&index);
            // An overload its own file lost may stand in another one.
            let elsewhere = || {
                let queue = waiting.get_mut(&before.key)?;
                let here = |at: &usize| same_file(before, &self.head[*at]);
                let own = queue.iter().position(|at| known.is_none() && here(at));
                let other = || queue.iter().position(|at| !here(at));
                queue.remove(own.or_else(other)?)
            };
            let paired = known.copied().flatten().or_else(elsewhere);
            match paired {
                Some(at) => {
                    taken[at] = true;
                    let after = &self.head[at];
                    let change = if same_file(before, after) {
                        compare(&before.def, &after.def, Origin::Same).or_else(|| {
                            self.reordered(index, at).then(|| DefChange::Changed {
                                origin: Origin::Same,
                                delta: Delta::default(),
                            })
                        })
                    } else {
                        Some(compare_moved(before, after))
                    };
                    if let Some(change) = change {
                        found.push(entry(
                            &after.key,
                            change,
                            Some(&before.path),
                            Some(&after.path),
                        ));
                    }
                }
                None => removed.push(index),
            }
        }
        let added = (0..self.head.len())
            .filter(|index| !taken[*index])
            .collect();
        (removed, added)
    }

    /// The overloads of one name, base index to head index, where a file holds another
    /// number of them on each side: their keys count them in source order, so the ones
    /// after a removed or an added one shift by one, and equal keys are not one overload
    /// (fj#562). What each declares pairs them, then their order where as many are left,
    /// then the key.
    fn pair_overloads(&self) -> HashMap<usize, Option<usize>> {
        let mut families: HashMap<(&RepoPath, DefKey), [Vec<usize>; 2]> = HashMap::new();
        for (side, items) in [&self.base, &self.head].into_iter().enumerate() {
            for (index, item) in items.iter().enumerate() {
                let mut key = item.key.clone();
                if matches!(key.local.disambig, Some(Disambig::Overload(_))) {
                    key.local.disambig = None;
                }
                let path = item.renamed_from.as_ref().unwrap_or(&item.path);
                families.entry((path, key)).or_default()[side].push(index);
            }
        }
        let mut pairs = HashMap::new();
        for [mut before, mut after] in families.into_values() {
            if before.len() == after.len() || before.is_empty() || after.is_empty() {
                continue;
            }
            let mut pair_where = |same: &dyn Fn(&Item, &Item) -> bool| {
                before.retain(|&b| {
                    let fits = |a: &&usize| same(&self.base[b], &self.head[**a]);
                    let own = |a: &&usize| self.base[b].key == self.head[**a].key;
                    let found = (after.iter().filter(fits).find(own)).or(after.iter().find(fits));
                    let Some(&a) = found else { return true };
                    after.retain(|other| *other != a);
                    pairs.insert(b, Some(a));
                    false
                });
                before.len() == after.len()
            };
            let declares =
                |b: &Item, a: &Item| b.def.kind == a.def.kind && b.def.signature == a.def.signature;
            pair_where(&|b, a| declares(b, a) && b.def.text_hash == a.def.text_hash);
            let mut even = pair_where(&|b, a| b.def.signature.is_some() && declares(b, a));
            if !even {
                even = pair_where(&|b, a| b.key == a.key);
            }
            let left = after.into_iter().filter(|_| even).map(Some);
            pairs.extend(before.into_iter().zip(left.chain(std::iter::repeat(None))));
        }
        pairs
    }

    /// Whether a type's data members stand in another order at the head: the
    /// type's layout and the order a positional constructor takes them in, which
    /// neither its own hashes nor its members' see.
    fn reordered(&self, before: usize, after: usize) -> bool {
        let data = |items: &[Item], at: usize| -> Vec<LocalKey> {
            let file: Vec<&Def> = items
                .iter()
                .filter(|item| item.path == items[at].path)
                .map(|item| &item.def)
                .collect();
            members_of(file, &items[at].def)
                .into_iter()
                .filter(|member| holds_data(member.kind))
                .map(|member| member.local.clone())
                .collect()
        };
        matches!(
            self.base[before].def.kind,
            DefKind::Class
                | DefKind::Struct
                | DefKind::Enum
                | DefKind::Trait
                | DefKind::Interface
                | DefKind::Object
        ) && data(&self.base, before) != data(&self.head, after)
    }

    /// Pairs what is left by body hash and kind, where the pairing is the only one.
    fn pair_by_body(
        &self,
        found: &mut Vec<SemanticDef>,
        removed: Vec<usize>,
        added: Vec<usize>,
    ) -> (Vec<usize>, Vec<usize>) {
        let mut groups: BTreeMap<(Language, DefKind, u64), [Vec<usize>; 2]> = BTreeMap::new();
        let mut left = [Vec::new(), Vec::new()];
        for (side, (items, indexes)) in [(&self.base, removed), (&self.head, added)]
            .into_iter()
            .enumerate()
        {
            for index in indexes {
                let item = &items[index];
                if item.def.body_hash == 0 {
                    left[side].push(index);
                } else {
                    let group = (item.key.language, item.def.kind, item.def.body_hash);
                    groups.entry(group).or_default()[side].push(index);
                }
            }
        }
        let [mut left_removed, mut left_added] = left;
        // One with no body to match by (a stored property, a field) moved with its file.
        let mut stayed: HashMap<_, usize> = (left_removed.iter())
            .map(|&b| ((&self.base[b].path, &self.base[b].key.local), b))
            .collect();
        left_added.retain(|&a| {
            let new = &self.head[a];
            let Some(b) =
                (new.renamed_from.as_ref()).and_then(|from| stayed.remove(&(from, &new.key.local)))
            else {
                return true;
            };
            let old = &self.base[b];
            left_removed.retain(|&left| left != b);
            found.push(entry(
                &new.key,
                compare_moved(old, new),
                Some(&old.path),
                Some(&new.path),
            ));
            false
        });
        for (_, [before, after]) in groups {
            let alone = before.len() == 1 && after.len() == 1;
            let (pairs, rest_before, rest_after) = self.narrow(&before, &after);
            for (b, a) in pairs {
                let (old, new) = (&self.base[b], &self.head[a]);
                found.push(entry(
                    &new.key,
                    compare_moved(old, new),
                    Some(&old.path),
                    Some(&new.path),
                ));
            }
            if alone || rest_before.is_empty() || rest_after.is_empty() {
                left_removed.extend(rest_before);
                left_added.extend(rest_after);
                continue;
            }
            for index in rest_before {
                let item = &self.base[index];
                found.push(entry(&item.key, ambiguous(item), Some(&item.path), None));
            }
            for index in rest_after {
                let item = &self.head[index];
                found.push(entry(&item.key, ambiguous(item), None, Some(&item.path)));
            }
        }
        left_removed.sort_unstable();
        left_added.sort_unstable();
        (left_removed, left_added)
    }

    /// The pairs a group of equal bodies allows: the only one of a single pair, or
    /// those whose local keys (container, name, overload) are each other's only
    /// match. What is not paired is returned.
    fn narrow(
        &self,
        before: &[usize],
        after: &[usize],
    ) -> (Vec<(usize, usize)>, Vec<usize>, Vec<usize>) {
        // A directory moved with its manifest is another project at the head, and
        // its files are still git's renames: what moves with the file is paired.
        let same_project = |b: usize, a: usize| {
            self.base[b].key.language == self.head[a].key.language
                && (self.base[b].key.project == self.head[a].key.project
                    || self.head[a].renamed_from.as_ref() == Some(&self.base[b].path))
        };
        if let ([b], [a]) = (before, after) {
            return if same_project(*b, *a) {
                (vec![(*b, *a)], Vec::new(), Vec::new())
            } else {
                (Vec::new(), vec![*b], vec![*a])
            };
        }
        let mut pairs = Vec::new();
        let mut used_after: HashSet<usize> = HashSet::new();
        for &b in before {
            let candidates: Vec<usize> = after
                .iter()
                .copied()
                .filter(|&a| self.base[b].key.local == self.head[a].key.local && same_project(b, a))
                .collect();
            let rivals = before
                .iter()
                .filter(|&&other| {
                    candidates
                        .first()
                        .is_some_and(|&a| self.base[other].key.local == self.head[a].key.local)
                })
                .count();
            if let ([a], 1) = (candidates.as_slice(), rivals) {
                pairs.push((b, *a));
                used_after.insert(*a);
            }
        }
        let paired_before: HashSet<usize> = pairs.iter().map(|(b, _)| *b).collect();
        let rest_before = before
            .iter()
            .copied()
            .filter(|b| !paired_before.contains(b))
            .collect();
        let rest_after = after
            .iter()
            .copied()
            .filter(|a| !used_after.contains(a))
            .collect();
        (pairs, rest_before, rest_after)
    }
}

/// The paths a change is read at, in the base and in the head.
fn sides(change: &Change) -> (Option<&RepoPath>, Option<&RepoPath>) {
    match change.kind {
        ChangeKind::Added | ChangeKind::Copied => (None, Some(&change.path)),
        ChangeKind::Deleted => (Some(&change.path), None),
        ChangeKind::Modified | ChangeKind::TypeChanged => (Some(&change.path), Some(&change.path)),
        ChangeKind::Renamed => (change.from.as_ref(), Some(&change.path)),
    }
}

/// The definitions directly inside `outer`, in source order: its members, not
/// theirs. `defs` are those of `outer`'s file.
pub fn members_of<'a>(defs: impl IntoIterator<Item = &'a Def>, outer: &Def) -> Vec<&'a Def> {
    let span = &outer.span.bytes;
    let mut inner: Vec<&Def> = defs
        .into_iter()
        .filter(|d| {
            d.span.bytes != *span
                && span.start <= d.span.bytes.start
                && d.span.bytes.end <= span.end
        })
        .collect();
    inner.sort_by_key(|d| (d.span.bytes.start, std::cmp::Reverse(d.span.bytes.end)));
    let mut end = span.start;
    inner.retain(|d| {
        let direct = d.span.bytes.start >= end;
        if direct {
            end = d.span.bytes.end;
        }
        direct
    });
    inner
}

/// A member whose place among the others is part of what it means: a field's is
/// the type's layout and a positional constructor's order, a variant's its
/// ordinal.
pub const fn holds_data(kind: DefKind) -> bool {
    matches!(
        kind,
        DefKind::Field
            | DefKind::Variable
            | DefKind::Constant
            | DefKind::Property
            | DefKind::EnumMember
    )
}

fn entry(
    key: &DefKey,
    change: DefChange,
    base: Option<&RepoPath>,
    head: Option<&RepoPath>,
) -> SemanticDef {
    SemanticDef {
        key: key.clone(),
        change,
        base: base.cloned(),
        head: head.cloned(),
    }
}

fn ambiguous(item: &Item) -> DefChange {
    DefChange::Unknown {
        loss: Loss::AmbiguousMatch {
            path: item.path.clone(),
        },
    }
}

/// A definition paired by its body across keys: moved when the name is the same
/// and only the module or container differs, renamed when the name differs.
fn compare_moved(before: &Item, after: &Item) -> DefChange {
    let from = before.key.clone();
    let renamed = before.def.local.name != after.def.local.name;
    let origin = if renamed {
        Origin::Renamed { from }
    } else {
        Origin::Moved { from }
    };
    let names = renamed.then_some((&before.def.local.name, &after.def.local.name));
    changed(&before.def, &after.def, origin, names)
}

fn compare(before: &Def, after: &Def, origin: Origin) -> Option<DefChange> {
    let change = changed(before, after, origin, None);
    let text_differs = before.text_hash != after.text_hash;
    match &change {
        DefChange::Changed {
            origin: Origin::Same,
            delta,
        } if *delta == Delta::default() && !text_differs => None,
        _ => Some(change),
    }
}

fn changed(
    before: &Def,
    after: &Def,
    origin: Origin,
    renamed: Option<(&Name, &Name)>,
) -> DefChange {
    let signature = before.kind != after.kind
        || match renamed {
            None => before.signature != after.signature,
            Some((old, new)) => {
                without(before.signature.as_deref(), old)
                    != without(after.signature.as_deref(), new)
            }
        };
    DefChange::Changed {
        origin,
        delta: Delta {
            signature,
            body: before.body_hash != after.body_hash,
            doc: before.doc_hash != after.doc_hash,
            visibility: before.visibility != after.visibility,
            decorators: before.decorators != after.decorators,
        },
    }
}

/// A signature with its definition's own name taken out, so a rename alone is not
/// a signature change.
fn without(signature: Option<&str>, name: &Name) -> Option<String> {
    signature.map(|text| text.replacen(name.as_str(), "", 1))
}

fn rank(change: &DefChange) -> u8 {
    match change {
        DefChange::Added => 0,
        DefChange::Removed => 1,
        DefChange::Changed { .. } => 2,
        DefChange::Unknown { .. } => 3,
    }
}
