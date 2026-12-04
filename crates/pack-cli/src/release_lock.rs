//! Private, exact provider resolutions retained across builds of an authored release.

use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    bundle::{MANIFEST_LIMIT, sha256},
    error::{Error, Result},
    workspace::Workspace,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedFile {
    pub provider: String,
    pub project: String,
    pub version: String,
    pub file: String,
    pub url: String,
    pub size: u64,
    pub sha1: Option<String>,
    pub sha512: String,
    pub dependencies: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseLock {
    schema_version: u32,
    description_sha256: String,
    pub files: BTreeMap<String, LockedFile>,
    inventory_sha256: String,
}

impl ReleaseLock {
    pub fn acquire(root: &Path, key: &str) -> Result<File> {
        let workspace = Workspace::create(&root.join(".pack-cli-resolutions"))?;
        let path = workspace.prepare_path(&format!("{key}.lock"))?;
        let guard = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|_| invalid())?;
        guard.try_lock().map_err(|_| {
            Error::new(
                "Resolution",
                "Another build is resolving this release. Retry when it finishes.",
            )
        })?;
        Ok(guard)
    }

    pub fn read(root: &Path, key: &str, description: &str) -> Result<Option<Self>> {
        let store = root.join(".pack-cli-resolutions");
        if !store.try_exists().map_err(|_| invalid())? {
            return Ok(None);
        }
        let workspace = Workspace::open(&store)?;
        let Some(raw) = workspace.optional_read(&format!("{key}.json"), MANIFEST_LIMIT)? else {
            return Ok(None);
        };
        let lock: Self = serde_json::from_slice(&raw).map_err(|_| invalid())?;
        if lock.schema_version != 1 || lock.inventory_sha256 != inventory_hash(&lock.files)? {
            return Err(invalid());
        }
        if lock.description_sha256 != description {
            return Err(Error::new(
                "Resolution",
                "The locked authoring input changed. Use --refresh-resolution after reviewing the new inputs.",
            ));
        }
        Ok(Some(lock))
    }

    pub fn write(
        root: &Path,
        key: &str,
        description: &str,
        files: BTreeMap<String, LockedFile>,
    ) -> Result<()> {
        let lock = Self {
            schema_version: 1,
            description_sha256: description.to_owned(),
            inventory_sha256: inventory_hash(&files)?,
            files,
        };
        let raw = serde_json::to_vec_pretty(&lock).map_err(|_| invalid())?;
        if raw.len() > MANIFEST_LIMIT {
            return Err(invalid());
        }
        Workspace::create(&root.join(".pack-cli-resolutions"))?.write(&format!("{key}.json"), &raw)
    }
}

fn inventory_hash(entries: &BTreeMap<String, LockedFile>) -> Result<String> {
    let bytes = serde_json::to_vec(entries).map_err(|_| invalid())?;
    Ok(sha256(&bytes))
}

fn invalid() -> Error {
    Error::new("Resolution", "The private resolution receipt is invalid.")
}
