//! The members a class declares again over one its base class holds.

use super::super::{Binding, Evidence, EvidenceKind, Relation, Resolution};
use super::Engine;
use diffctx_facts::facts::DefKind;

impl<'a> Engine<'a> {
    /// A method, or a field a subclass redeclares, that replaces a member of a class it extends.
    pub(super) fn overrides(&self, out: &mut Vec<Binding>) {
        for (id, rec) in self.ix.defs.iter().enumerate() {
            if !matches!(
                rec.def.kind,
                DefKind::Method | DefKind::Property | DefKind::Field
            ) || rec.path.len() < 2
            {
                continue;
            }
            if self.ix.owner(rec.file, &rec.path) != Some(id) {
                continue;
            }
            let Some(class) = self.ix.owner(rec.file, &rec.path[..rec.path.len() - 1]) else {
                continue;
            };
            if self.ix.defs[class].def.kind != DefKind::Class {
                continue;
            }
            let (found, _) = self.class_members(class, &rec.def.local.name, true);
            let Some(base) = self.ix.primary(&found, false) else {
                continue;
            };
            if !self.reachable(rec.file, base) {
                continue;
            }
            let file = self.path_of(rec.file);
            let name = &rec.def.local.name;
            let resolution = Resolution::Resolved {
                target: self.ix.defs[base].key.clone(),
                evidence: Evidence::new(EvidenceKind::Overridden),
            };
            out.push(Binding::declared(
                file,
                &rec.def,
                Relation::Overrides,
                name,
                resolution,
            ));
        }
    }
}
