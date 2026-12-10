//! Deactivate protected placements under the public instance admission guard.

use access_contract::ReleaseBinding;

use crate::{
    error::ErrorCode,
    install::{model::HashAlgorithm, storage::Storage},
    modpacks::{
        diff::{FileIdentity, PriorState},
        error::ModpackError,
        journal::supplement::{self, Entry, Phase, Record},
        model::Placement,
        snapshot::{self, Destination},
        transaction,
    },
};

/// Keep only verified placements of the exact eligible release and owner. An
/// interrupted activation is treated as ineligible and cleaned before retry.
pub(crate) fn public_placements(
    storage: &Storage,
    pack_id: &str,
    eligible: Option<(&str, &ReleaseBinding, u64)>,
    check_public: impl FnOnce(&Record) -> Result<(), ModpackError>,
) -> Result<(), ModpackError> {
    let Some(record) = supplement::read(storage, pack_id)? else {
        return Ok(());
    };
    check_public(&record)?;
    let binding = record
        .binding
        .binding_digest()
        .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
    let keep = record.phase == Phase::Active
        && eligible.is_some_and(|(owner, target, generation)| {
            record.owner == owner && &record.binding == target && record.generation == generation
        });

    let mut active = Vec::new();
    for entry in &record.entries {
        let placed = Destination::new(&entry.path, entry.placement)?;
        if keep
            && entry.placement == Placement::Active
            && matches!(
                snapshot::observe_state(storage, pack_id, &placed)?,
                PriorState::File(identity) if sha512(&identity)? == entry.sha512
            )
        {
            active.push(Entry {
                path: entry.path.clone(),
                sha512: entry.sha512.clone(),
                placement: entry.placement,
            });
        } else {
            deactivate(storage, &record, &binding, entry, &placed)?;
        }
    }
    if active.is_empty() {
        supplement::clear(storage, pack_id)?;
    } else if active.len() != record.entries.len() {
        supplement::write(
            storage,
            &Record {
                entries: active,
                ..record
            },
        )?;
    }
    Ok(())
}

fn deactivate(
    storage: &Storage,
    record: &Record,
    binding: &str,
    entry: &Entry,
    placed: &Destination,
) -> Result<(), ModpackError> {
    let pack_id = &record.binding.pack_id;
    let source = placed.relative_path(pack_id)?;
    if let PriorState::File(identity) = snapshot::observe_state(storage, pack_id, placed)? {
        let actual = sha512(&identity)?;
        if actual != entry.sha512 {
            let retained = supplement::relative(
                pack_id,
                &format!(
                    "retained/{}/{binding}/{actual}/{}",
                    record.owner, entry.path
                ),
            )?;
            // A retry may find a durable copy from a prior interrupted deactivation.
            match snapshot::observe_relative(storage, &retained)? {
                PriorState::File(retained_identity) if sha512(&retained_identity)? == actual => {}
                PriorState::File(_) => return Err(ErrorCode::ModpackUnmanagedConflict.into()),
                PriorState::Absent => transaction::place(
                    storage,
                    &retained,
                    &storage.path(&source)?,
                    None,
                    actual,
                    identity.size,
                )?,
            }
        }
        transaction::prune(storage, &source, actual)?;
    }
    if snapshot::observe_state(storage, pack_id, placed)? != PriorState::Absent {
        return Err(ErrorCode::ModpackUnmanagedConflict.into());
    }
    // Disabled placements are off-tree or adjacent. Ensure the logical loader
    // path did not acquire an untracked file while a disabled placement existed.
    if entry.placement != Placement::Active {
        let loader_path = Destination::new(&entry.path, Placement::Active)?;
        if snapshot::observe_state(storage, pack_id, &loader_path)? != PriorState::Absent {
            return Err(ErrorCode::ModpackUnmanagedConflict.into());
        }
    }
    Ok(())
}

fn sha512(identity: &FileIdentity) -> Result<&str, ModpackError> {
    identity
        .digests
        .iter()
        .find(|digest| digest.algorithm() == HashAlgorithm::Sha512)
        .map(crate::install::model::Digest::expected)
        .ok_or_else(|| ErrorCode::InstallMetadataInvalid.into())
}
