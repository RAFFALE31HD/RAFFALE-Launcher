//! Validate saved actions against the installed baseline and signed target.

use std::io;

use super::{
    diff::{
        self, Action, Baseline, FileIdentity, ManagedEntry, Observations, Plan, PlanError,
        PriorState, Target,
    },
    error::ModpackError,
    journal::Journal,
    model::Inventory,
    release::VerifiedRelease,
    snapshot::{Desired, Destination, SnapshotError},
};
use crate::{
    error::ErrorCode,
    install::model::{Digest, HashAlgorithm},
};

impl From<PlanError> for ModpackError {
    fn from(error: PlanError) -> Self {
        match error {
            PlanError::Conflict { path } | PlanError::OwnershipMismatch { path } => {
                Self::conflict(&path)
            }
            PlanError::GenerationMismatch { .. } => ErrorCode::InstallTargetChanged.into(),
            _ => ErrorCode::InstallMetadataInvalid.into(),
        }
    }
}

impl From<SnapshotError> for ModpackError {
    fn from(error: SnapshotError) -> Self {
        match error {
            SnapshotError::Layout(error) => error.into(),
            SnapshotError::Storage(error) => Self::storage(&error),
        }
    }
}

pub(super) fn check_release(
    journal: &Journal<Action>,
    release: &VerifiedRelease,
) -> Result<(), ModpackError> {
    if release.pack_id() != journal.pack_id
        || release.version() != journal.target.version
        || release.catalog_revision() != journal.target.catalog_revision
        || release.manifest_digest() != journal.target.manifest_digest
    {
        return Err(ErrorCode::InstallTargetChanged.into());
    }
    Ok(())
}

pub(super) fn validate_action(action: &Action) -> io::Result<()> {
    let prior = match action {
        Action::Place { .. } => return Ok(()),
        Action::Keep { prior, .. }
        | Action::Remove { prior, .. }
        | Action::Replace { prior, .. } => prior,
        Action::Relocate { from, to, prior } => {
            if from == to || from.logical_path() != to.logical_path() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid relocation",
                ));
            }
            prior
        }
    };
    if let PriorState::File(identity) = prior
        && identity.digests.len() <= 3
        && sha512(identity).is_some()
    {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid action identity",
        ))
    }
}

pub(super) fn baseline(inventory: Option<&Inventory>) -> Result<Baseline, ModpackError> {
    let Some(inventory) = inventory else {
        return Ok(Baseline::default());
    };
    let entries = inventory
        .entries
        .iter()
        .map(|entry| {
            let mut digests = vec![Digest::new(HashAlgorithm::Sha512, &entry.blob)?];
            if entry.hash.len() == 64 {
                digests.push(Digest::sha256(&entry.hash)?);
            }
            Ok::<_, ModpackError>(ManagedEntry {
                destination: Destination::new(&entry.path, entry.placement)?,
                last_installed: FileIdentity {
                    size: entry.size,
                    digests,
                },
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Baseline {
        generation: Some(inventory.generation).filter(|g| *g != 0),
        entries,
    })
}

/// Replan against the prior states recorded before the first live write. Current files
/// are checked individually before each replayed action, including completed actions.
pub(super) fn restore_observations(
    observations: &mut Observations,
    actions: &[Action],
) -> Result<(), ModpackError> {
    let mut restore = |destination: &Destination, prior: PriorState| {
        let observation = observations
            .get_mut(destination)
            .ok_or(ErrorCode::InstallTargetChanged)?;
        if matches!(prior, PriorState::File(_))
            && observation.owner.as_deref() != Some(destination.logical_path())
        {
            return Err(ModpackError::from(ErrorCode::InstallTargetChanged));
        }
        observation.state = prior;
        Ok(())
    };
    for action in actions {
        match action {
            Action::Keep { .. } => {}
            Action::Place { destination, .. } => restore(destination, PriorState::Absent)?,
            Action::Replace {
                destination, prior, ..
            }
            | Action::Remove { destination, prior } => {
                restore(destination, prior.clone())?;
            }
            Action::Relocate { from, to, prior } => {
                restore(from, prior.clone())?;
                restore(to, PriorState::Absent)?;
            }
        }
    }
    Ok(())
}

/// Reuse already-approved intent unless an unmodified target still has a new player edit.
pub(super) fn replan(
    target: Target,
    baseline: &Baseline,
    desired: &Desired,
    current: &Observations,
    journal: &Journal<Action>,
    replay: bool,
) -> Result<(Plan, Vec<String>), ModpackError> {
    if !replay {
        let plan = diff::plan(
            target,
            journal.baseline_generation,
            baseline,
            desired,
            current,
        )?;
        let paths = plan
            .force_request()
            .into_iter()
            .flat_map(|request| request.configs)
            .map(|config| config.replacement_destination.logical_path().to_owned())
            .collect();
        return Ok((plan, paths));
    }

    let mut prior = current.clone();
    restore_observations(&mut prior, &journal.actions)?;
    let original = diff::plan(
        target.clone(),
        journal.baseline_generation,
        baseline,
        desired,
        &prior,
    )?;
    if original.actions() != journal.actions {
        return Err(ErrorCode::InstallTargetChanged.into());
    }

    let mut affected = Vec::new();
    for config in original
        .force_request()
        .into_iter()
        .flat_map(|request| request.configs)
    {
        let present = &current[&config.previous_destination].state;
        if let PriorState::File(identity) = present
            && identity != &config.observed
            && !(config.previous_destination == config.replacement_destination
                && identity.matches(&config.replacement))
        {
            prior
                .get_mut(&config.previous_destination)
                .ok_or(ErrorCode::InstallTargetChanged)?
                .state = present.clone();
            affected.push(config.replacement_destination.logical_path().to_owned());
        }
    }
    if affected.is_empty() {
        return Ok((original, affected));
    }
    let plan = diff::plan(
        target,
        journal.baseline_generation,
        baseline,
        desired,
        &prior,
    )?;
    Ok((plan, affected))
}

pub(super) fn sha512(identity: &FileIdentity) -> Option<&str> {
    identity
        .digests
        .iter()
        .find(|digest| digest.algorithm() == HashAlgorithm::Sha512)
        .map(Digest::expected)
}

pub(super) fn prior_digest(prior: &PriorState) -> Result<&str, ModpackError> {
    match prior {
        PriorState::File(identity) => {
            sha512(identity).ok_or_else(|| ErrorCode::InstallMetadataInvalid.into())
        }
        PriorState::Absent => Err(ErrorCode::InstallMetadataInvalid.into()),
    }
}
