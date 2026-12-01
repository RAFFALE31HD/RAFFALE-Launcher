use std::{fs, io::Read, path::Path};

use serde::Deserialize;

use super::publication::{valid_pack_id, valid_version};
use crate::ipc_types::LocalState;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstalledRecord {
    schema_version: u64,
    pack_id: String,
    installed_version: String,
    status: Status,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Complete,
    Incomplete,
}

/// Project read-only installer state for the current data root.
pub fn installed_state(root: Option<&Path>, pack_id: &str, version: &str) -> LocalState {
    use LocalState::{NotInstalled, Unavailable, UpToDate, UpdateAvailable};
    let Some(root) = root.filter(|_| valid_pack_id(pack_id)) else {
        return Unavailable;
    };
    let Ok(root) = root.canonicalize() else {
        return Unavailable;
    };
    let candidate = root.join("instances").join(pack_id).join("instance.json");
    let path = match candidate.canonicalize() {
        Ok(path) if path.starts_with(root) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return NotInstalled,
        Ok(_) | Err(_) => return Unavailable,
    };
    if !fs::metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
        return Unavailable;
    }
    let Ok(file) = fs::File::open(path) else {
        return Unavailable;
    };
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Unavailable;
    }
    let mut bytes = Vec::new();
    if file.take(1024 * 1024 + 1).read_to_end(&mut bytes).is_err() {
        return Unavailable;
    }
    if bytes.len() > 1024 * 1024 {
        return NotInstalled;
    }
    let Ok(record) = serde_json::from_slice::<InstalledRecord>(&bytes) else {
        return NotInstalled;
    };
    if record.schema_version != 1
        || record.pack_id != pack_id
        || record.status != Status::Complete
        || !valid_version(&record.installed_version)
    {
        return NotInstalled;
    }
    if record.installed_version == version {
        UpToDate
    } else {
        UpdateAvailable
    }
}
