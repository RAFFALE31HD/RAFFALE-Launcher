//! Supply account-scoped protected files without adding private metadata to public receipts.

use std::{collections::BTreeSet, sync::Arc};

use access_contract::{FileSide, ProtectedFile, ReleaseBinding, TargetKind};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::modpacks::{
    journal::supplement::{self as journal, Entry, Phase, Record},
    model::{Inventory, InventoryStatus, Placement},
    options, reconcile, recovery,
    snapshot::{self, Desired, Destination},
    store::{INVENTORY_BYTE_LIMIT, SCHEMA_VERSION, Versioned, read_bounded, write_record},
    transaction,
};
use crate::{
    access::{
        AccessScope,
        catalog::{CatalogAccess, VerifiedSupplement},
        download::{ProtectedDownloader, StagedProtectedFile},
    },
    accounts::{AuthorizedLaunchAccount, LaunchConnectivity},
    error::{AccessError, ErrorCode},
    install::{coordination::PackMutationGuard, storage::Storage},
    modpacks::{
        diff::PriorState, error::ModpackError, progress::ModpackOption, release::VerifiedRelease,
    },
    settings::service::DataRootLease,
};

use super::executor::jar_disable_policy;

/// Optional access for one captured account and data root. Public callers can omit it.
#[derive(Clone, Debug)]
pub struct SupplementAccess {
    access: CatalogAccess,
    downloader: Arc<ProtectedDownloader>,
    scope: AccessScope,
    root_revision: String,
}

impl SupplementAccess {
    pub fn new(
        access: CatalogAccess,
        downloader: Arc<ProtectedDownloader>,
        scope: AccessScope,
        lease: &DataRootLease,
    ) -> Self {
        Self {
            access,
            downloader,
            scope,
            root_revision: lease.revision().to_owned(),
        }
    }

    pub(crate) async fn authorize_launch(
        &self,
        guard: &PackMutationGuard,
        release: &VerifiedRelease,
        account: &AuthorizedLaunchAccount,
    ) -> Option<VerifiedSupplement> {
        if guard.lease().revision() != self.root_revision
            || account.connectivity() != LaunchConnectivity::Online
            || account.uuid() != self.scope.owner()
        {
            return None;
        }
        let cancel = CancellationToken::new();
        self.access
            .supplement(&self.scope, release, &cancel)
            .await
            .ok()
            .flatten()
    }

    pub(crate) fn catalog_access(&self) -> &CatalogAccess {
        &self.access
    }

    pub(super) async fn options(
        &self,
        lease: &DataRootLease,
        storage: &Storage,
        release: &VerifiedRelease,
    ) -> Result<Vec<ModpackOption>, ModpackError> {
        if lease.revision() != self.root_revision {
            return Ok(Vec::new());
        }
        let cancel = tokio_util::sync::CancellationToken::new();
        let Ok(Some(verified)) = self.access.supplement(&self.scope, release, &cancel).await else {
            return Ok(Vec::new());
        };
        self.access
            .with_supplement_transaction(&verified, &[], || {
                let choices = read_choices(storage, &verified)?;
                Ok(client_files(&verified)
                    .filter(|file| file.optional)
                    .map(|file| ModpackOption {
                        option_id: scoped_option_id(&verified, file),
                        display_path: file.destination.clone(),
                        enabled: choices.enabled.contains(&file.id),
                        pending_enabled: None,
                    })
                    .collect())
            })
            .await
            .unwrap_or_else(|_| Ok(Vec::new()))
    }

    pub(super) async fn apply(
        &self,
        guard: &PackMutationGuard,
        storage: &Storage,
        catalog: &crate::catalog::CatalogService,
        release: &VerifiedRelease,
        cancel: &CancellationToken,
        choice: Option<(&str, bool)>,
    ) -> Result<(), ModpackError> {
        if guard.lease().revision() != self.root_revision {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        check_cancel(cancel)?;
        let Some(verified) = self
            .access
            .supplement(&self.scope, release, cancel)
            .await
            .map_err(AccessError::code)?
        else {
            return choice.map_or(Ok(()), |_| Err(ErrorCode::CatalogOptionInvalid.into()));
        };
        let inventory = guard
            .inventory()?
            .filter(|inventory| {
                inventory.manifest_digest.as_deref() == Some(release.manifest_digest())
                    && inventory.installed_version.as_deref() == Some(release.version())
                    && inventory.status == InventoryStatus::Complete
            })
            .ok_or(ErrorCode::InstallTargetChanged)?;
        let public = snapshot::normalize_with_jar_policy(
            release.manifest(),
            &inventory.optional_choices,
            jar_disable_policy(release),
        )?;
        let choices = Choices::for_apply(storage, &verified, choice)?;
        let selected = client_files(&verified)
            .filter(|file| !file.optional || choices.enabled.contains(&file.id))
            .collect::<Vec<_>>();
        let destinations = selected
            .iter()
            .map(|file| Destination::new(&file.destination, Placement::Active))
            .collect::<Result<Vec<_>, _>>()?;
        snapshot::check_protected_paths(
            &inventory.pack_id,
            &recovery::baseline(Some(&inventory))?,
            Some(&public),
            &destinations,
        )
        .map_err(|_| ErrorCode::ModpackUnmanagedConflict)?;

        let mut staged = Vec::with_capacity(selected.len());
        for file in &selected {
            check_cancel(cancel)?;
            staged.push(
                self.downloader
                    .stage_supplement(&self.access, &verified, storage, file, cancel)
                    .await
                    .map_err(AccessError::code)?,
            );
        }

        let pack_id = &inventory.pack_id;
        let activate = self
            .access
            .with_supplement_transaction(&verified, &staged, || {
                check_cancel(cancel)?;
                reconcile(storage, pack_id, Some(&inventory), Some(&public), None)?;
                for destination in &destinations {
                    if snapshot::observe_state(storage, pack_id, destination)? != PriorState::Absent
                    {
                        return Err(ErrorCode::ModpackUnmanagedConflict.into());
                    }
                }
                let mut record = Record {
                    owner: verified.scope().owner().to_owned(),
                    binding: verified.binding().clone(),
                    generation: inventory.generation,
                    phase: Phase::Applying,
                    entries: selected
                        .iter()
                        .zip(&destinations)
                        .map(|(file, dest)| Entry {
                            path: dest.logical_path().to_owned(),
                            sha512: file.sha512.clone(),
                            placement: Placement::Active,
                        })
                        .collect(),
                };
                activate(storage, &record, &selected, &staged)?;
                if choice.is_some() {
                    write_record(
                        storage,
                        &choice_path(&verified)?,
                        &choices,
                        INVENTORY_BYTE_LIMIT,
                    )?;
                }
                if !selected.is_empty() {
                    record.phase = Phase::Active;
                    journal::write(storage, &record)?;
                }
                Ok(())
            });
        catalog
            .with_known_eligibility(release, activate)
            .await
            .map_err(|error| error.code)?
            .map_err(AccessError::code)?
    }
}

fn activate(
    storage: &Storage,
    record: &Record,
    files: &[&ProtectedFile],
    staged: &[StagedProtectedFile],
) -> Result<(), ModpackError> {
    if files.is_empty() {
        return Ok(());
    }
    journal::write(storage, record)?;
    let pack_id = &record.binding.pack_id;
    for ((entry, file), staged) in record.entries.iter().zip(files).zip(staged) {
        let destination = Destination::new(&entry.path, entry.placement)?;
        if snapshot::observe_state(storage, pack_id, &destination)? != PriorState::Absent {
            return Err(ErrorCode::ModpackUnmanagedConflict.into());
        }
        transaction::place(
            storage,
            &destination.relative_path(pack_id)?,
            &staged.path,
            None,
            &entry.sha512,
            file.size,
        )?;
    }
    Ok(())
}

pub(super) fn reconcile(
    storage: &Storage,
    pack_id: &str,
    inventory: Option<&Inventory>,
    public: Option<&Desired>,
    eligible: Option<(&str, &ReleaseBinding, u64)>,
) -> Result<(), ModpackError> {
    reconcile::public_placements(storage, pack_id, eligible, |record| {
        let placements = record
            .entries
            .iter()
            .map(|entry| Destination::new(&entry.path, entry.placement))
            .collect::<Result<Vec<_>, _>>()?;
        snapshot::check_protected_paths(
            pack_id,
            &recovery::baseline(inventory)?,
            public,
            &placements,
        )?;
        Ok(())
    })
    .map_err(|error| error.code.into())
}

pub(super) fn matches_release(binding: &ReleaseBinding, release: &VerifiedRelease) -> bool {
    binding.kind == TargetKind::Supplement
        && binding.pack_id == release.pack_id()
        && binding.version == release.version()
        && binding.public_manifest_digest.as_deref() == Some(release.manifest_digest())
}

fn client_files(verified: &VerifiedSupplement) -> impl Iterator<Item = &ProtectedFile> {
    verified
        .manifest()
        .files
        .iter()
        .filter(|file| file.side != FileSide::Server)
}

fn scoped_option_id(verified: &VerifiedSupplement, file: &ProtectedFile) -> String {
    let scope = verified.scope();
    options::option_id(&format!(
        "supplement/{}/{}/{}/{}/{}",
        scope.owner(),
        scope.selection_revision(),
        scope.root_revision(),
        verified.binding().signed_manifest_digest,
        file.id,
    ))
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Choices {
    enabled: BTreeSet<String>,
}

impl Choices {
    fn for_apply(
        storage: &Storage,
        verified: &VerifiedSupplement,
        choice: Option<(&str, bool)>,
    ) -> Result<Self, ModpackError> {
        let mut choices = read_choices(storage, verified)?;
        if let Some((id, enabled)) = choice {
            let file = client_files(verified)
                .find(|file| file.optional && scoped_option_id(verified, file) == id)
                .ok_or(ErrorCode::CatalogOptionInvalid)?;
            if enabled {
                choices.enabled.insert(file.id.clone());
            } else {
                choices.enabled.remove(&file.id);
            }
        }
        Ok(choices)
    }
}

fn check_cancel(cancel: &CancellationToken) -> Result<(), ModpackError> {
    if cancel.is_cancelled() {
        return Err(ErrorCode::InstallOperationUnknown.into());
    }
    Ok(())
}

fn choice_path(
    verified: &VerifiedSupplement,
) -> Result<crate::install::archive::RelativePath, ModpackError> {
    let binding = verified.binding();
    let digest = binding
        .binding_digest()
        .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
    let owner = verified.scope().owner();
    Ok(journal::relative(
        &binding.pack_id,
        &format!("choices/{owner}/{digest}.json"),
    )?)
}

fn read_choices(storage: &Storage, verified: &VerifiedSupplement) -> Result<Choices, ModpackError> {
    let path = storage.path(&choice_path(verified)?)?;
    let Some(bytes) = read_bounded(&path, INVENTORY_BYTE_LIMIT)? else {
        return Ok(Choices::default());
    };
    let envelope: Versioned<Choices> =
        serde_json::from_slice(&bytes).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
    if envelope.schema_version != SCHEMA_VERSION {
        return Err(ErrorCode::InstallMetadataInvalid.into());
    }
    Ok(envelope.record)
}
