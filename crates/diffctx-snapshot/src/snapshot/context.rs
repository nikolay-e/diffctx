//! One analysis context per question, built once from the range at the door
//! and handed to everything below it: both snapshots as readers, what changed
//! between them, the admission policy, the repository's workspace.

use std::sync::{Arc, OnceLock};

use crate::snapshot::admission::Admission;
use crate::snapshot::changes::{self, ChangeSet};
use crate::snapshot::error::{Result, SnapshotError};
use crate::snapshot::git::RunBudget;
use crate::snapshot::loss::{Loss, SideTag};
use crate::snapshot::range::RangeSpec;
use crate::snapshot::reader::{Side, SnapshotReader};
use crate::snapshot::repo::{RepoRoot, is_ancestor};
use crate::snapshot::types::{ContentId, digest};
use crate::snapshot::workspace::WorkspaceModel;

/// What produced the answers, folded into the context's identity so a changed
/// analyser never reuses an old result. The facade replaces it with its own
/// version and extractor versions.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ToolchainId(pub String);

impl Default for ToolchainId {
    fn default() -> Self {
        Self(concat!("diffctx-snapshot/", env!("CARGO_PKG_VERSION")).to_string())
    }
}

pub struct AnalysisContext {
    pub root: RepoRoot,
    pub range: RangeSpec,
    pub base: SnapshotReader,
    pub head: SnapshotReader,
    pub changes: ChangeSet,
    /// The head's: which project a path belongs to is one answer for both sides.
    pub workspace: WorkspaceModel,
    base_workspace: OnceLock<WorkspaceModel>,
    pub admission: Arc<Admission>,
    pub toolchain: ToolchainId,
    pub run: RunBudget,
}

impl AnalysisContext {
    pub fn new(root: RepoRoot, range: RangeSpec, run: RunBudget) -> Result<Self> {
        Self::with_admission(root, range, run, Arc::new(Admission::default()))
    }

    pub fn with_admission(
        root: RepoRoot,
        range: RangeSpec,
        run: RunBudget,
        admission: Arc<Admission>,
    ) -> Result<Self> {
        let (base_side, head_side) = match &range {
            RangeSpec::Review { base, head } => {
                (Side::Tree(base.clone()), Side::Tree(head.clone()))
            }
            RangeSpec::Pushed { old, new } => {
                if old.is_zero() || !is_ancestor(&root, old.clone(), new.clone())? {
                    return Err(SnapshotError::Range(
                        "a pushed range runs from an ancestor to its descendant; a rewritten \
                         ref is a `Rewritten` range"
                            .into(),
                    ));
                }
                (Side::Tree(old.clone()), Side::Tree(new.clone()))
            }
            RangeSpec::Rewritten { old, new } => (Side::Tree(old.clone()), Side::Tree(new.clone())),
            RangeSpec::Staged { base } => (Side::Tree(base.clone()), Side::Index),
            RangeSpec::WorkingTree { base } => (Side::Tree(base.clone()), Side::WorkingTree),
            RangeSpec::At(side) => (side.clone(), side.clone()),
        };
        let open =
            |side| SnapshotReader::with_budget(&root, side, Arc::clone(&admission), run.clone());
        let head = open(head_side)?;
        // One snapshot answers for both sides: the base is the head, shared,
        // and nothing changed.
        let (base, changes) = if matches!(range, RangeSpec::At(_)) {
            (head.clone(), ChangeSet::default())
        } else {
            let base = open(base_side)?;
            let changes = changes::compute(&base, &head)?;
            (base, changes)
        };
        head.set_role(SideTag::Head);
        base.set_role(SideTag::Base);
        let workspace = workspace_of(&head)?;
        Ok(Self {
            root,
            range,
            base,
            head,
            changes,
            workspace,
            base_workspace: OnceLock::new(),
            admission,
            toolchain: ToolchainId::default(),
            run,
        })
    }

    /// The workspace as `side` has it. A module tree is read from its own side: the head's
    /// holds no file the range deleted, so what used one would have resolved to nothing
    /// at the base too (fj#560).
    pub fn workspace_at(&self, side: SideTag) -> Result<&WorkspaceModel> {
        if side == SideTag::Head || matches!(self.range, RangeSpec::At(_)) {
            return Ok(&self.workspace);
        }
        if let Some(known) = self.base_workspace.get() {
            return Ok(known);
        }
        let read = workspace_of(&self.base)?;
        Ok(self.base_workspace.get_or_init(|| read))
    }

    /// What the question did not get to see, as far as it is known now: the
    /// manifests the workspace model could not read and every read of either
    /// snapshot that failed. Listings add theirs (`Listing::losses`).
    pub fn losses(&self) -> Vec<Loss> {
        let mut losses = self.workspace.losses().to_vec();
        losses.extend(self.head.losses());
        if !matches!(self.range, RangeSpec::At(_)) {
            losses.extend(self.base.losses());
        }
        losses
    }

    /// `hash(base snapshot, head snapshot, admission, toolchain)`: two contexts
    /// of one question with the same identity read the same things.
    pub fn identity(&self) -> ContentId {
        ContentId(digest(&[
            self.base.id().0.as_bytes(),
            self.head.id().0.as_bytes(),
            &self.admission.hash().to_le_bytes(),
            self.toolchain.0.as_bytes(),
        ]))
    }
}

fn workspace_of(reader: &SnapshotReader) -> Result<WorkspaceModel> {
    WorkspaceModel::read(reader).map_err(|e| {
        let text = e.to_string();
        match e.cause.downcast::<SnapshotError>() {
            Ok(cause) if cause.is_interruption() => *cause,
            _ => SnapshotError::Workspace(text),
        }
    })
}
