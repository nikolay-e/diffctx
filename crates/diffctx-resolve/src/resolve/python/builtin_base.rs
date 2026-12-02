//! The walk up a class's bases, and what a builtin base owns on it: `class
//! Trail(list, Queue)` runs `list.append`, whatever `Queue` defines.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::LazyLock;

use super::{Engine, Entity, Members, Spec, base_names};
use diffctx_facts::facts::Name;

/// The names each builtin base defines, one row a class (`dir(cls)`).
const ROWS: &str = include_str!("builtin_members.txt");

static TABLE: LazyLock<HashMap<&'static str, HashSet<&'static str>>> = LazyLock::new(|| {
    ROWS.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(": "))
        .map(|(class, names)| (class, names.split(' ').collect()))
        .collect()
});

/// What a base does to a lookup of one name.
enum Stand {
    /// It defines the name: no later base is reached.
    Owns,
    /// A builtin the table has no row for, and a base after it: it may define
    /// anything.
    Unknown,
    Passes,
}

impl Engine<'_> {
    /// The members called `name` of the first class, in breadth-first order of
    /// its bases, that has any, and what stood in the way.
    pub(super) fn class_members(&self, class: usize, name: &Name, bases_only: bool) -> Members {
        self.members_up(class, name, bases_only, true)
    }

    /// `class_members`, with the names builtin bases define reckoned in or not.
    pub(super) fn members_up(
        &self,
        class: usize,
        name: &Name,
        bases_only: bool,
        builtins_own: bool,
    ) -> Members {
        let mut queue = VecDeque::from([class]);
        let mut seen = HashSet::new();
        let mut members = Members::default();
        let mut first = true;
        while let Some(current) = queue.pop_front() {
            if !seen.insert(current) {
                continue;
            }
            if !(first && bases_only) {
                let own = self.own_members(current, name);
                if !own.is_empty() {
                    members.found = own;
                    return members;
                }
            }
            first = false;
            for (at, base) in self.bases(current).iter().enumerate() {
                if builtins_own {
                    match self.stand(current, at, base, name) {
                        Stand::Owns => {
                            members.owned = true;
                            break;
                        }
                        Stand::Unknown => {
                            members.opaque = true;
                            break;
                        }
                        Stand::Passes => {}
                    }
                }
                match base {
                    Entity::Class(b) => queue.push_back(*b),
                    Entity::Builtin => {}
                    Entity::Unknown => {
                        members.opaque = true;
                        members.unbound.extend(self.base_name(current, at));
                    }
                    _ => members.opaque = true,
                }
            }
        }
        members
    }

    fn stand(&self, class: usize, at: usize, base: &Entity, name: &Name) -> Stand {
        let Some(row) = self.row_of(class, at, base) else {
            let later = self.bases(class).len() > at + 1;
            return if later && *base == Entity::Builtin {
                Stand::Unknown
            } else {
                Stand::Passes
            };
        };
        if TABLE
            .get(row.as_str())
            .is_some_and(|names| names.contains(name.as_str()))
        {
            Stand::Owns
        } else {
            Stand::Passes
        }
    }

    /// The table row the base at `at` of `class` stands for: a builtin by its
    /// name, a `collections` class by the import that binds it.
    fn row_of(&self, class: usize, at: usize, base: &Entity) -> Option<String> {
        let rec = &self.ix.defs[class];
        let text = base_names(rec.def.signature.as_deref()?)
            .into_iter()
            .nth(at)?;
        match base {
            Entity::Builtin => TABLE.contains_key(text.as_str()).then_some(text),
            Entity::External => {
                let (head, attribute) = match text.split_once('.') {
                    Some((head, attribute)) => (head, Some(attribute)),
                    None => (text.as_str(), None),
                };
                let head = Name::new(head);
                let scope = &rec.def.local.container;
                let import = (0..=scope.len()).rev().find_map(|depth| {
                    (self.ix.files[rec.file].imports.iter().rev()).find(|import| {
                        import.scope.as_slice() == &scope[..depth]
                            && import.local.as_ref() == Some(&head)
                    })
                })?;
                let named = match (&import.spec, attribute) {
                    (
                        Spec::Member {
                            relative: 0,
                            module,
                            name,
                        },
                        None,
                    ) if module == "collections" => name.as_str(),
                    (
                        Spec::Module {
                            relative: 0,
                            dotted,
                        },
                        Some(attribute),
                    ) if dotted == "collections" => attribute,
                    _ => return None,
                };
                let row = format!("collections.{named}");
                TABLE.contains_key(row.as_str()).then_some(row)
            }
            _ => None,
        }
    }
}
