//! A metaclass `__call__` runs before the constructor of the classes it builds.

use std::collections::HashSet;

use super::Engine;
use diffctx_facts::facts::{DefKey, DefKind, Name};

impl Engine<'_> {
    /// The `__init__` and `__new__` of every class, bases included, whose metaclass
    /// the repository holds and defines `__call__`: `Class()` runs that method
    /// first, and it may never reach them. A metaclass outside the repository
    /// (`ABCMeta`, `EnumMeta`) is not listed.
    pub(super) fn metaclass_called(&self) -> HashSet<DefKey> {
        let call = Name::new("__call__");
        let constructors = [Name::new("__init__"), Name::new("__new__")];
        let mut called = HashSet::new();
        for (class, rec) in self.ix.defs.iter().enumerate() {
            if rec.def.kind != DefKind::Class
                || self.metaclass_members(class, &call).found.is_empty()
            {
                continue;
            }
            for name in &constructors {
                let held = self.class_members(class, name, false);
                called.extend(held.found.iter().map(|id| self.ix.defs[*id].key.clone()));
            }
        }
        called
    }
}
