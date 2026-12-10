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
        Self::acquire_instance(lease, pack, storage, true)
    }

    pub(super) fn acquire_restricted(
        lease: DataRootLease,
        instance: &RelativePath,
        storage: Storage,
    ) -> Result<Self, InstallFailure> {
        restricted_instance(instance).ok_or(ErrorCode::InstallMetadataInvalid)?;
        Self::acquire_instance(lease, instance, storage, false)
    }

    fn acquire_instance(
        lease: DataRootLease,
        pack: &RelativePath,
        storage: Storage,
        public: bool,
    ) -> Result<Self, InstallFailure> {
        let key = PackKey::new(&storage, pack);
        if !active_packs().insert(key.clone()) {
            return Err(ErrorCode::InstallBusy.into());
        }
        let guard = Self(Arc::new(Admission {
            key,
            storage,
            lease,
        }));
        let blocked = if public {
            crate::launch::recovery::blocked(guard.root(), pack.as_str())
        } else {
            crate::launch::recovery::blocked_restricted(guard.root(), pack)
        };
        if blocked.unwrap_or(true) {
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

    pub(crate) fn lease(&self) -> &DataRootLease {
        &self.0.lease
    }

    pub(super) fn storage(&self) -> &Storage {
        &self.0.storage
    }

    pub(crate) fn inventory(&self) -> Result<Option<Inventory>, InstallFailure> {
        ensure_pack_id(self.pack().as_str()).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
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

/// Public selectors remain single IDs. Only private admission takes an account-qualified path.
pub(crate) fn instance_directory(instance: &RelativePath) -> io::Result<String> {
    if ensure_pack_id(instance.as_str()).is_ok() {
        Ok(format!("instances/{instance}"))
    } else if restricted_instance(instance).is_some() {
        Ok(instance.to_string())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid installation instance",
        ))
    }
}

fn restricted_instance(instance: &RelativePath) -> Option<()> {
    let mut components = instance.as_str().split('/');
    if components.next()? != "restricted-instances" {
        return None;
    }
    let owner = components.next()?;
    let pack = components.next()?;
    (components.next().is_none()
        && crate::modpacks::store::valid_digest(owner, 32)
        && ensure_pack_id(pack).is_ok())
    .then_some(())
}
