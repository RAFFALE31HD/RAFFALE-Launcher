//! Verify the installed generation and the signed content that will be launched.

use crate::{
    error::ErrorCode,
    install::{launch::LaunchHandoff, mojang::LaunchMetadata, storage::Storage},
    modpacks::{
        diff::PriorState,
        model::{Inventory, InventoryStatus, Placement},
        release::VerifiedRelease,
        snapshot::{Desired, Destination, observe_state},
    },
};

use super::error::LaunchError;

#[derive(Debug)]
pub struct VerifiedSelection {
    pub release: VerifiedRelease,
    pub handoff: LaunchHandoff,
    pub metadata: LaunchMetadata,
}

pub(crate) fn installed(inventory: &Inventory) -> bool {
    complete(inventory)
        && inventory.release_evidence.is_some()
        && inventory.prepared_game_generation.is_some()
}

pub(crate) fn complete(inventory: &Inventory) -> bool {
    inventory.status == InventoryStatus::Complete && inventory.generation != 0
}

pub(crate) fn verify_files(
    storage: &Storage,
    inventory: &Inventory,
    desired: &Desired,
) -> Result<(), LaunchError> {
    let invalid = ErrorCode::InstallIntegrityFailed;
    if desired.options() != &inventory.optional_choices {
        return Err(invalid.into());
    }
    for (logical, file) in desired.files() {
        // Disabled payloads may be absent from the cache and never contribute to the game.
        let active = Destination::new(logical, Placement::Active).map_err(|_| invalid)?;
        let state = observe_state(storage, &inventory.pack_id, &active).map_err(|_| invalid)?;
        match state {
            PriorState::Absent if !file.enabled() => {}
            PriorState::File(actual)
                if file.enabled()
                    && (actual.matches(&file.expected)
                        || (logical.starts_with("config/") && !file.force_overwrite)) => {}
            _ => return Err(invalid.into()),
        }
    }
    Ok(())
}
