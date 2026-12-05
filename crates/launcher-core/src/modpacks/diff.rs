//! Deterministic modpack planning against a pinned inventory and observed files.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::install::model::{Digest, HashAlgorithm};

use super::snapshot::{ArchiveInput, Desired, DesiredFile, Destination, PayloadSource, Placement};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub pack_id: String,
    pub version: String,
    pub publication_revision: u64,
    pub manifest_digest: Digest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIdentity {
    pub size: u64,
    pub digests: Vec<Digest>,
}

impl FileIdentity {
    /// Treat every advertised digest and the expected length as binding.
    pub fn matches(&self, expected: &Self) -> bool {
        self.size == expected.size
            && expected.has_strong_digest()
            && expected
                .digests
                .iter()
                .all(|digest| self.digests.contains(digest))
    }

    pub(crate) fn has_strong_digest(&self) -> bool {
        self.digests
            .iter()
            .any(|digest| digest.algorithm() != HashAlgorithm::Sha1)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Baseline {
    pub generation: Option<u64>,
    pub entries: Vec<ManagedEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedEntry {
    pub destination: Destination,
    pub last_installed: FileIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PriorState {
    Absent,
    File(FileIdentity),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    /// The canonical logical path from the baseline, including for a missing owned file.
    pub owner: Option<String>,
    pub state: PriorState,
}

pub type Observations = BTreeMap<Destination, Observation>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acquisition {
    pub expected: FileIdentity,
    pub source: PayloadSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Keep {
        destination: Destination,
        prior: PriorState,
    },
    Place {
        destination: Destination,
        acquisition: usize,
    },
    Replace {
        destination: Destination,
        prior: PriorState,
        acquisition: usize,
    },
    Remove {
        destination: Destination,
        prior: PriorState,
    },
    Relocate {
        from: Destination,
        to: Destination,
        prior: PriorState,
    },
}
// The destination must be absent for Place and the receiving side of Relocate.

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForcedConfig {
    pub previous_destination: Destination,
    pub replacement_destination: Destination,
    pub observed: FileIdentity,
    pub replacement: FileIdentity,
}

/// The complete context that the approval layer must bind to the player's confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForceRequest {
    pub target: Target,
    pub baseline_generation: Option<u64>,
    pub configs: Vec<ForcedConfig>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    target: Target,
    baseline_generation: Option<u64>,
    options: BTreeMap<String, bool>,
    acquisitions: Vec<Acquisition>,
    archives: BTreeMap<usize, ArchiveInput>,
    actions: Vec<Action>,
    next_entries: Vec<ManagedEntry>,
    forced_configs: Vec<ForcedConfig>,
}

impl Plan {
    pub fn target(&self) -> &Target {
        &self.target
    }

    pub fn baseline_generation(&self) -> Option<u64> {
        self.baseline_generation
    }

    pub fn options(&self) -> &BTreeMap<String, bool> {
        &self.options
    }

    /// The executor checks verified local storage for each requirement before fetching.
    pub fn acquisitions(&self) -> &[Acquisition] {
        &self.acquisitions
    }

    pub fn archives(&self) -> &BTreeMap<usize, ArchiveInput> {
        &self.archives
    }

    pub fn actions(&self) -> &[Action] {
        &self.actions
    }

    pub fn next_entries(&self) -> &[ManagedEntry] {
        &self.next_entries
    }

    pub fn force_request(&self) -> Option<ForceRequest> {
        (!self.forced_configs.is_empty()).then(|| ForceRequest {
            target: self.target.clone(),
            baseline_generation: self.baseline_generation,
            configs: self.forced_configs.clone(),
        })
    }

    /// Call with the confirmed request after replanning under the instance lock.
    pub fn approval_matches(&self, approval: Option<&ForceRequest>) -> bool {
        self.force_request().as_ref() == approval
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlanError {
    #[error("baseline generation changed")]
    GenerationMismatch {
        expected: Option<u64>,
        actual: Option<u64>,
    },
    #[error("the normalized input does not match the target")]
    TargetMismatch,
    #[error("invalid managed baseline")]
    InvalidBaseline,
    #[error("invalid modpack input at {path}")]
    InvalidInput { path: String },
    #[error("conflicting modpack destination at {path}")]
    Conflict { path: String },
    #[error("no observation for {path}")]
    MissingObservation { path: String },
    #[error("observation ownership changed at {path}")]
    OwnershipMismatch { path: String },
}

pub fn plan(
    target: Target,
    expected_generation: Option<u64>,
    baseline: &Baseline,
    desired: &Desired,
    observations: &Observations,
) -> Result<Plan, PlanError> {
    if expected_generation != baseline.generation {
        return Err(PlanError::GenerationMismatch {
            expected: expected_generation,
            actual: baseline.generation,
        });
    }
    if target.pack_id != desired.pack_id() || target.version != desired.version() {
        return Err(PlanError::TargetMismatch);
    }

    let layout = super::snapshot::layout(baseline, desired)?;
    for (destination, owner) in layout {
        let path = destination.logical_path();
        let observation = observations
            .get(&destination)
            .ok_or_else(|| PlanError::MissingObservation { path: path.into() })?;
        if observation.owner != owner {
            return Err(PlanError::OwnershipMismatch { path: path.into() });
        }
        if owner.is_none() && observation.state != PriorState::Absent {
            return Err(PlanError::Conflict { path: path.into() });
        }
    }

    let mut result = Plan {
        target,
        baseline_generation: baseline.generation,
        options: desired.options().clone(),
        acquisitions: Vec::new(),
        archives: BTreeMap::new(),
        actions: Vec::new(),
        next_entries: Vec::new(),
        forced_configs: Vec::new(),
    };
    let mut entries = BTreeMap::new();
    for entry in &baseline.entries {
        entries.insert(entry.destination.canonical_path(), (Some(entry), None));
    }
    for (key, file) in desired.files() {
        entries.entry(key.clone()).or_default().1 = Some(file);
    }
    for (previous, wanted) in entries.into_values() {
        let existing = previous.and_then(|entry| match &observations[&entry.destination].state {
            PriorState::Absent => None,
            PriorState::File(actual) => Some(Existing { entry, actual }),
        });
        match (existing, wanted) {
            (Some(existing), None) => result.drop_file(&existing),
            (None, Some(file)) if file.enabled() => result.install(None, file, desired),
            (Some(existing), Some(file)) if file.enabled() => {
                if existing.actual.matches(&file.expected) {
                    result.retain(&existing, &file.destination, &file.expected);
                } else if existing.is_edited_config() && !file.force_overwrite {
                    result.retain(&existing, &file.destination, &existing.entry.last_installed);
                } else {
                    result.install(Some(&existing), file, desired);
                }
            }
            (Some(existing), Some(file)) => result.disable(&existing, file),
            (None, _) => {}
        }
    }
    Ok(result)
}

struct Existing<'a> {
    entry: &'a ManagedEntry,
    actual: &'a FileIdentity,
}

impl Existing<'_> {
    fn prior(&self) -> PriorState {
        PriorState::File(self.actual.clone())
    }

    fn is_edited_config(&self) -> bool {
        self.entry
            .destination
            .canonical_path()
            .starts_with("config/")
            && !self.actual.matches(&self.entry.last_installed)
    }

    fn remove(&self) -> Action {
        Action::Remove {
            destination: self.entry.destination.clone(),
            prior: self.prior(),
        }
    }
}

impl Plan {
    fn drop_file(&mut self, existing: &Existing<'_>) {
        let action = if existing.is_edited_config() {
            Action::Keep {
                destination: existing.entry.destination.clone(),
                prior: existing.prior(),
            }
        } else {
            existing.remove()
        };
        self.actions.push(action);
    }

    fn disable(&mut self, existing: &Existing<'_>, file: &DesiredFile) {
        if existing.actual.matches(&file.expected) {
            self.retain(existing, &file.destination, &file.expected);
        } else if existing.is_edited_config()
            || existing.actual.matches(&existing.entry.last_installed)
        {
            self.retain(existing, &file.destination, &existing.entry.last_installed);
        } else {
            self.actions.push(existing.remove());
        }
    }

    fn retain(
        &mut self,
        existing: &Existing<'_>,
        destination: &Destination,
        last_installed: &FileIdentity,
    ) {
        let prior = existing.prior();
        self.actions
            .push(if &existing.entry.destination == destination {
                Action::Keep {
                    destination: destination.clone(),
                    prior,
                }
            } else {
                Action::Relocate {
                    from: existing.entry.destination.clone(),
                    to: destination.clone(),
                    prior,
                }
            });
        self.next_entries.push(ManagedEntry {
            destination: destination.clone(),
            last_installed: last_installed.clone(),
        });
    }

    fn install(&mut self, existing: Option<&Existing<'_>>, file: &DesiredFile, desired: &Desired) {
        let destination = &file.destination;
        debug_assert_eq!(destination.placement(), Placement::Active);

        if let Some(existing) = existing.filter(|existing| existing.is_edited_config()) {
            self.forced_configs.push(ForcedConfig {
                previous_destination: existing.entry.destination.clone(),
                replacement_destination: destination.clone(),
                observed: existing.actual.clone(),
                replacement: file.expected.clone(),
            });
        }

        if let PayloadSource::Archive { index, .. } = &file.source {
            self.archives
                .entry(*index)
                .or_insert_with(|| desired.archives()[*index].clone());
        }
        let acquisition = self.acquisitions.len();
        self.acquisitions.push(Acquisition {
            expected: file.expected.clone(),
            source: file.source.clone(),
        });
        if let Some(existing) =
            existing.filter(|existing| existing.entry.destination == *destination)
        {
            self.actions.push(Action::Replace {
                destination: destination.clone(),
                prior: existing.prior(),
                acquisition,
            });
        } else {
            self.actions.push(Action::Place {
                destination: destination.clone(),
                acquisition,
            });
            if let Some(existing) = existing {
                self.actions.push(existing.remove());
            }
        }
        self.next_entries.push(ManagedEntry {
            destination: destination.clone(),
            last_installed: file.expected.clone(),
        });
    }
}
