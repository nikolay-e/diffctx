//! A [`Solved`] as the bytes a cache keeps. `by_target` is not stored: it is the
//! index of the bindings, rebuilt in their order, and the bindings are stored as
//! `rebind` left them, so a decoded value answers as the one that was encoded.
//! The sets and maps are written as sorted lists: the same state is the same bytes.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use diffctx_facts::facts::DefKey;
use diffctx_snapshot::snapshot::{Loss, RepoPath};

use super::{Binding, Computer, Definition, Solved, index_targets};

#[derive(Serialize, Deserialize)]
struct Stored<'a> {
    definitions: Cow<'a, [Definition]>,
    bindings: Cow<'a, [Binding]>,
    losses: Cow<'a, [Loss]>,
    read: Cow<'a, [RepoPath]>,
    open_routes: Vec<(DefKey, String)>,
    computers: Cow<'a, [Computer]>,
    serialized: Vec<DefKey>,
    metaclass_called: Vec<DefKey>,
}

fn sorted<T: Ord>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.collect();
    items.sort();
    items
}

impl Solved {
    pub(in crate::resolve) fn to_bytes(&self) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec(&Stored {
            definitions: Cow::Borrowed(&self.definitions),
            bindings: Cow::Borrowed(&self.bindings),
            losses: Cow::Borrowed(&self.losses),
            read: Cow::Borrowed(&self.read),
            open_routes: sorted(self.open_routes.iter().map(|(k, v)| (k.clone(), v.clone()))),
            computers: Cow::Borrowed(&self.computers),
            serialized: sorted(self.serialized.iter().cloned()),
            metaclass_called: sorted(self.metaclass_called.iter().cloned()),
        })
    }

    pub(in crate::resolve) fn from_bytes(bytes: &[u8]) -> serde_json::Result<Self> {
        let stored: Stored<'_> = serde_json::from_slice(bytes)?;
        let bindings = stored.bindings.into_owned();
        Ok(Self {
            by_target: index_targets(&bindings),
            definitions: stored.definitions.into_owned(),
            bindings,
            losses: stored.losses.into_owned(),
            read: stored.read.into_owned(),
            open_routes: stored.open_routes.into_iter().collect(),
            computers: stored.computers.into_owned(),
            serialized: stored.serialized.into_iter().collect(),
            metaclass_called: stored.metaclass_called.into_iter().collect(),
        })
    }
}
