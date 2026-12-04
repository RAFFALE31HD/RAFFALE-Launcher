use std::path::Path;

use crate::{
    install::storage::Storage,
    ipc_types::LocalState,
    modpacks::{model::InventoryStatus, store::read_projection},
};

/// Project read-only installer state for the current data root.
pub fn installed_state(root: Option<&Path>, pack_id: &str, version: &str) -> LocalState {
    use LocalState::{NotInstalled, Unavailable, UpToDate, UpdateAvailable};
    let Some(storage) = root.and_then(|root| Storage::new(root).ok()) else {
        return Unavailable;
    };
    match read_projection(&storage, pack_id) {
        Ok(Some(record)) if record.status == InventoryStatus::Complete => {
            match record.installed_version.as_deref() {
                Some(installed) if installed == version => UpToDate,
                Some(_) => UpdateAvailable,
                None => NotInstalled,
            }
        }
        Ok(_) => NotInstalled,
        Err(_) => Unavailable,
    }
}
