//! Admission shared by standalone game work and modpack transactions.

use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use crate::{
    error::ErrorCode,
    modpacks::{
        model::Inventory,
        store::{ensure_pack_id, read_inventory},
    },
    settings::service::DataRootLease,
};

use super::{archive::RelativePath, error::InstallFailure, storage::Storage};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct PackKey {
    root: PathBuf,
    pack: RelativePath,
}

impl PackKey {
    pub(super) fn new(storage: &Storage, pack: &RelativePath) -> Self {
        Self {
            root: storage.root().to_path_buf(),
            pack: pack.clone(),
        }
    }
}

static ACTIVE_PACKS: Mutex<BTreeSet<PackKey>> = Mutex::new(BTreeSet::new());

/// Exclusive mutation admission for one pack, with its data root leased until release.
#[derive(Debug)]
pub struct PackMutationGuard(Arc<Admission>);

#[derive(Debug)]
struct Admission {
    key: PackKey,
    storage: Storage,
    lease: DataRootLease,
}

impl PackMutationGuard {
    pub(super) fn acquire(
        lease: DataRootLease,
        pack: &RelativePath,
        storage: Storage,
    ) -> Result<Self, InstallFailure> {
        ensure_pack_id(pack.as_str()).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        let key = PackKey::new(&storage, pack);
        if !active_packs().insert(key.clone()) {
            return Err(ErrorCode::InstallBusy.into());
        }
        let guard = Self(Arc::new(Admission {
            key,
            storage,
            lease,
        }));
        if crate::launch::recovery::blocked(guard.root(), pack.as_str()).unwrap_or(true) {
            return Err(ErrorCode::LaunchRecoveryBlocked.into());
        }
        Ok(guard)
    }

    pub fn root(&self) -> &Path {
        self.storage().root()
    }

    pub fn pack(&self) -> &RelativePath {
        &self.key().pack
    }

    pub(crate) fn root_revision(&self) -> &str {
        self.0.lease.revision()
    }

    /// Compare the accepted plan or journal with the current inventory under admission.
    pub fn check_baseline(&self, expected: Option<u64>) -> Result<(), InstallFailure> {
        let current = self
            .inventory()?
            .map(|inventory| inventory.generation)
            .filter(|generation| *generation != 0);
        if current != expected {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        Ok(())
    }

    pub(super) fn key(&self) -> &PackKey {
        &self.0.key
    }

    pub(super) fn storage(&self) -> &Storage {
        &self.0.storage
    }

    pub(crate) fn inventory(&self) -> Result<Option<Inventory>, InstallFailure> {
        read_inventory(self.storage(), self.pack().as_str()).map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput => {
                ErrorCode::InstallMetadataInvalid.into()
            }
            _ => InstallFailure::storage(&error),
        })
    }

    /// Keep admission through cleanup if the caller drops its waiting future.
    pub(super) fn retain_for_job(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        active_packs().remove(&self.key);
    }
}

fn active_packs() -> MutexGuard<'static, BTreeSet<PackKey>> {
    ACTIVE_PACKS.lock().unwrap_or_else(PoisonError::into_inner)
}
