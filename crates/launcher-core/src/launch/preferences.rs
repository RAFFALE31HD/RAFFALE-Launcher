//! Launch preferences held stable by the same admission as the installed pack.

use std::{
    fs::{self, File},
    io::{self, Read as _},
};

use serde::Serialize;
use ts_rs::TS;

use crate::{
    error::ErrorCode,
    fsutil,
    install::{
        archive::RelativePath, coordination::PackMutationGuard, error::InstallFailure,
        storage::Storage,
    },
    modpacks::{model::InventoryStatus, remove},
    settings::{GameWindowBehavior, service::SettingsService},
};

use super::error::LaunchError;

pub(crate) const MEMORY_FILE: &str = "launch-memory.json";

// A u32 needs at most ten decimal digits. Leave room for JSON whitespace.
const MEMORY_RECORD_LIMIT: u64 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InstanceMemorySettings {
    pub override_max_mib: Option<u32>,
    pub global_max_mib: u32,
    pub effective_max_mib: u32,
}

impl InstanceMemorySettings {
    fn new(override_max_mib: Option<u32>, global_max_mib: u32) -> Self {
        Self {
            override_max_mib,
            global_max_mib,
            effective_max_mib: override_max_mib.unwrap_or(global_max_mib),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectivePreferences {
    pub memory: InstanceMemorySettings,
    pub window_behavior: GameWindowBehavior,
}

/// Read the memory settings even if a saved maximum no longer fits this machine.
pub fn instance_memory(
    settings: &SettingsService,
    guard: &PackMutationGuard,
) -> Result<InstanceMemorySettings, LaunchError> {
    Ok(read_preferences(settings, guard)?.memory)
}

/// Change the override only if the selector still refers to this admitted instance.
pub fn set_instance_memory(
    settings: &SettingsService,
    guard: &PackMutationGuard,
    root_revision: &str,
    generation: u64,
    max_memory_mib: Option<u32>,
) -> Result<InstanceMemorySettings, LaunchError> {
    if guard.root_revision() != root_revision {
        return Err(ErrorCode::LaunchSelectionStale.into());
    }
    let (storage, current_generation) = installed_storage(guard)?;
    if current_generation != generation {
        return Err(ErrorCode::LaunchSelectionStale.into());
    }
    let (global_max_mib, _) = settings.launch_defaults();
    let memory = InstanceMemorySettings::new(max_memory_mib, global_max_mib);
    validate_memory(settings, memory)?;

    let path = memory_path(guard)?;
    if let Some(value) = max_memory_mib {
        let path = storage.prepare(&path).map_err(storage_error)?;
        fsutil::write_atomic(&path, value.to_string().as_bytes()).map_err(storage_error)?;
    } else {
        let path = storage.path(&path).map_err(storage_error)?;
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(storage_error(error)),
        }
    }
    Ok(memory)
}

/// Capture and validate the preferences that will apply to the admitted launch.
pub fn resolve(
    settings: &SettingsService,
    guard: &PackMutationGuard,
) -> Result<EffectivePreferences, LaunchError> {
    let preferences = read_preferences(settings, guard)?;
    validate_memory(settings, preferences.memory)?;
    Ok(preferences)
}

fn installed_storage(guard: &PackMutationGuard) -> Result<(Storage, u64), LaunchError> {
    let inventory = guard
        .inventory()
        .map_err(|failure| failure.code)?
        .filter(|inventory| {
            inventory.status == InventoryStatus::Complete && inventory.generation != 0
        })
        .ok_or(ErrorCode::LaunchSelectionStale)?;
    let storage = Storage::new(guard.root()).map_err(storage_error)?;
    if remove::is_removing(&storage, guard.pack().as_str()).map_err(|failure| failure.code)? {
        return Err(ErrorCode::LaunchSelectionStale.into());
    }
    Ok((storage, inventory.generation))
}

fn read_preferences(
    settings: &SettingsService,
    guard: &PackMutationGuard,
) -> Result<EffectivePreferences, LaunchError> {
    let (storage, _) = installed_storage(guard)?;
    let path = storage.path(&memory_path(guard)?).map_err(storage_error)?;
    let override_max_mib = match File::open(path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(MEMORY_RECORD_LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(storage_error)?;
            if bytes.len() as u64 > MEMORY_RECORD_LIMIT {
                return Err(ErrorCode::LaunchConfigurationInvalid.into());
            }
            Some(
                serde_json::from_slice(&bytes)
                    .map_err(|_| ErrorCode::LaunchConfigurationInvalid)?,
            )
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(storage_error(error)),
    };
    let (global_max_mib, window_behavior) = settings.launch_defaults();
    Ok(EffectivePreferences {
        memory: InstanceMemorySettings::new(override_max_mib, global_max_mib),
        window_behavior,
    })
}

fn validate_memory(
    settings: &SettingsService,
    memory: InstanceMemorySettings,
) -> Result<(), LaunchError> {
    if !settings.bounds().contains(memory.effective_max_mib) {
        return Err(ErrorCode::MemoryOutOfRange.into());
    }
    Ok(())
}

fn memory_path(guard: &PackMutationGuard) -> Result<RelativePath, LaunchError> {
    RelativePath::new(&format!(
        "modpack-work/instances/{}/{MEMORY_FILE}",
        guard.pack()
    ))
    .map_err(|_| ErrorCode::LaunchConfigurationInvalid.into())
}

#[allow(clippy::needless_pass_by_value, reason = "used directly with map_err")]
fn storage_error(error: io::Error) -> LaunchError {
    InstallFailure::storage(&error).code.into()
}
