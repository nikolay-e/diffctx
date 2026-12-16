//! The walk up a class's bases, and what a builtin base owns on it: `class
//! Trail(list, Queue)` runs `list.append`, whatever `Queue` defines.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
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

/// A class on the way of a member lookup: one of the repository, or the base at a place of a
/// class's header that is none, which its last name tells from another.
#[derive(Clone)]
pub(super) enum Stop {
    Class(usize),
    Base(usize, usize, Option<Name>),
}

impl PartialEq for Stop {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Class(a), Self::Class(b)) => a == b,
            (Self::Base(_, _, a), Self::Base(_, _, b)) => a == b,
            _ => false,
        }
    }
}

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
    /// The members called `name` of the first class, in the resolution
    /// order of its bases, that has any, and what stood in the way.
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
        let mut members = Members::default();
        let order = self.order(class);
        for (i, stop) in order.iter().enumerate().skip(usize::from(bases_only)) {
            let (of, at, base) = match stop {
                Stop::Class(current) => {
                    let own = self.own_members(*current, name);
                    if own.is_empty() {
                        continue;
                    }
                    members.found = own;
                    break;
                }
                Stop::Base(of, at, base) => (*of, *at, base),
            };
            let entity = &self.bases(of)[at];
            if builtins_own {
                match self.stand(of, at, entity, name, i + 1 < order.len()) {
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
            members.opaque |= *entity != Entity::Builtin;
            if *entity == Entity::Unknown {
                members.unbound.extend(base.clone());
            }
        }
        members
    }

    /// The class and what it inherits, in the order Python looks a member up (C3): a base
    /// after every class that inherits it, the bases of a header in their order.
    pub(super) fn order(&self, class: usize) -> Rc<Vec<Stop>> {
        if let Some(known) = self.orders.borrow().get(&class) {
            return Rc::clone(known);
        }
        let bases = self.bases(class);
        let mut order = vec![Stop::Class(class)];
        // What a class that inherits itself reads on the way round.
        let own = Rc::new(order.clone());
        self.orders.borrow_mut().insert(class, own);
        let header = bases.iter().enumerate().map(|(at, base)| match base {
            Entity::Class(base) => Stop::Class(*base),
            _ => Stop::Base(class, at, self.base_name(class, at)),
        });
        let header: Vec<Stop> = header.collect();
        let above = header.iter().map(|stop| match stop {
            Stop::Class(base) => self.order(*base).to_vec(),
            Stop::Base(..) => vec![stop.clone()],
        });
        let mut rows: Vec<Vec<Stop>> = above.collect();
        rows.push(header);
        loop {
            let mut heads = rows.iter().filter_map(|row| row.first());
            let free = |head: &&Stop| {
                !rows
                    .iter()
                    .any(|row| row.iter().skip(1).any(|s| s == *head))
            };
            // Python refuses a header no order fits: any order does.
            let Some(next) = heads.clone().find(free).or_else(|| heads.next()).cloned() else {
                break;
            };
            for row in &mut rows {
                row.retain(|stop| *stop != next);
            }
            order.push(next);
        }
        let order = Rc::new(order);
        self.orders.borrow_mut().insert(class, Rc::clone(&order));
        order
    }

    /// `later`: whether the lookup has a class to go on to.
    fn stand(&self, class: usize, at: usize, base: &Entity, name: &Name, later: bool) -> Stand {
        let Some(row) = self.row_of(class, at, base) else {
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
