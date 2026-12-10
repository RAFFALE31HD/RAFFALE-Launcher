//! Account-scoped restricted instance installation.

use std::{collections::BTreeMap, path::PathBuf};

use access_contract::{FileSide, LoaderKind, ProtectedFile, ProtectedManifest, SignedVariant};
use tokio_util::sync::CancellationToken;

use super::{DataRootLease, ModpackService, PackMutationGuard};
use crate::{
    access::{
        AccessScope,
        catalog::{CatalogAccess, VerifiedRestrictedPack},
        download::{ProtectedDownloader, StagedProtectedFile},
    },
    error::{AccessError, ErrorCode},
    install::{
        archive::RelativePath,
        launch::LaunchHandoff,
        loaders::LoaderFamily,
        mojang::LaunchMetadata,
        platform::{CompatibilityMode, Platform},
        resolve::InstallTarget,
        storage::Storage,
    },
    modpacks::{
        journal::protected::{self, Installed, Record, State},
        store::{ensure_pack_id, managed_destination, valid_digest},
        transaction,
    },
};

/// The durable generation produced by a guarded restricted installation.
#[derive(Debug)]
pub struct ProtectedInstallation {
    pub generation: u64,
}

/// Verified local release evidence for the active account's restricted instance.
pub struct RestrictedInstalledReceipt {
    owner: String,
    root: PathBuf,
    installed: Installed,
    manifest: ProtectedManifest,
    active: bool,
}

impl std::fmt::Debug for RestrictedInstalledReceipt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RestrictedInstalledReceipt")
            .finish_non_exhaustive()
    }
}

impl RestrictedInstalledReceipt {
    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn generation(&self) -> u64 {
        self.installed.generation
    }

    pub fn signed(&self) -> &SignedVariant {
        &self.installed.release
    }

    pub(crate) fn game(&self) -> Option<&access_contract::GameRelease> {
        self.manifest.game.as_ref()
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }
}

impl ModpackService {
    /// Install or repair an advertised, verified release. Reacquire every grant on retry.
    pub async fn install_restricted(
        &self,
        lease: DataRootLease,
        access: &CatalogAccess,
        downloader: &ProtectedDownloader,
        release: &VerifiedRestrictedPack,
        compatibility: CompatibilityMode,
        cancel: &CancellationToken,
    ) -> Result<ProtectedInstallation, AccessError> {
        let catalog = &self.0.catalog;
        let pack_id = release.selector.pack_id();
        let owner = release.selector.scope.owner();
        let instance = restricted_instance(owner, pack_id)?;
        let guard = self
            .0
            .game
            .admit_restricted_pack(lease, &instance)
            .map_err(|issue| issue.code)?;
        catalog
            .with_restricted_transaction(access, release, guard.lease(), &[], || {
                check_cancel(cancel)
            })
            .await??;
        let storage = Storage::new(guard.lease().path()).map_err(|_| disk_error())?;
        let pending = Pending::load(&storage, owner, pack_id, access, release, compatibility)?;
        let mut staged = Vec::with_capacity(pending.target.len());
        for file in pending.target.values() {
            staged.push(
                catalog
                    .stage_restricted_file(
                        access,
                        downloader,
                        release,
                        &file.id,
                        guard.lease(),
                        cancel,
                    )
                    .await?,
            );
        }

        let target = game_target(instance.clone(), release.manifest(), compatibility).await?;
        catalog
            .with_restricted_transaction(access, release, guard.lease(), &staged, || {
                check_cancel(cancel)?;
                pending.check_destinations(&storage, &instance)?;
                protected::write(&storage, &pending.record).map_err(|_| disk_error())
            })
            .await??;
        let prepared = self
            .prepare_protected_game(&guard, target, release, cancel)
            .await?;

        catalog
            .with_restricted_transaction(access, release, guard.lease(), &staged, || {
                check_cancel(cancel)?;
                pending.activate(&storage, guard.pack(), &staged, prepared)
            })
            .await?
    }

    /// Read locally installed evidence for the active scope without requiring a live grant.
    pub async fn read_restricted_installation(
        &self,
        lease: &DataRootLease,
        access: &CatalogAccess,
        scope: &AccessScope,
        pack_id: &str,
    ) -> Result<Option<RestrictedInstalledReceipt>, AccessError> {
        let receipt = self
            .read_restricted_recovery(lease, access, scope, pack_id)
            .await?;
        if receipt.as_ref().is_some_and(|receipt| !receipt.active) {
            return Err(ErrorCode::InstallTargetUnavailable.into());
        }
        Ok(receipt)
    }

    pub(crate) async fn read_restricted_recovery(
        &self,
        lease: &DataRootLease,
        access: &CatalogAccess,
        scope: &AccessScope,
        pack_id: &str,
    ) -> Result<Option<RestrictedInstalledReceipt>, AccessError> {
        self.0
            .catalog
            .with_restricted_owner(access, scope, lease, || {
                let storage = Storage::new(lease.path()).map_err(|_| disk_error())?;
                installed_receipt(&storage, access, scope.owner(), pack_id)
            })
            .await?
    }

    pub(crate) async fn restricted_installations(
        &self,
        lease: &DataRootLease,
        access: &CatalogAccess,
        scope: &AccessScope,
    ) -> Result<BTreeMap<String, RestrictedInstalledReceipt>, AccessError> {
        self.0
            .catalog
            .with_restricted_owner(access, scope, lease, || {
                let owner = scope.owner();
                let storage = Storage::new(lease.path()).map_err(|_| disk_error())?;
                let directory = storage
                    .directory(&relative(&format!("restricted-state/{owner}"))?)
                    .map_err(|_| disk_error())?;
                let mut receipts = BTreeMap::new();
                let entries = match std::fs::read_dir(directory) {
                    Ok(entries) => entries,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        return Ok(receipts);
                    }
                    Err(_) => return Err(disk_error()),
                };
                for entry in entries {
                    let entry = entry.map_err(|_| disk_error())?;
                    let Ok(pack_id) = entry.file_name().into_string() else {
                        continue;
                    };
                    if !entry.file_type().map_err(|_| disk_error())?.is_dir()
                        || ensure_pack_id(&pack_id).is_err()
                    {
                        continue;
                    }
                    if let Ok(Some(receipt)) = installed_receipt(&storage, access, owner, &pack_id)
                    {
                        receipts.insert(pack_id, receipt);
                    }
                }
                Ok(receipts)
            })
            .await?
    }

    /// Hold account-qualified pack and root admission through verification and spawn.
    pub async fn admit_restricted_launch(
        &self,
        lease: DataRootLease,
        access: &CatalogAccess,
        scope: &AccessScope,
        pack_id: &str,
    ) -> Result<(PackMutationGuard, RestrictedInstalledReceipt), AccessError> {
        let instance = restricted_instance(scope.owner(), pack_id)?;
        let guard = self
            .0
            .game
            .admit_restricted_pack(lease, &instance)
            .map_err(|issue| issue.code)?;
        let receipt = self
            .read_restricted_installation(guard.lease(), access, scope, pack_id)
            .await?
            .ok_or(ErrorCode::InstallTargetUnavailable)?;
        Ok((guard, receipt))
    }

    /// Verify managed content and the pinned game recipe before the caller's live spawn guard.
    pub async fn verify_restricted_launch_game(
        &self,
        guard: &PackMutationGuard,
        receipt: &RestrictedInstalledReceipt,
    ) -> Result<(LaunchHandoff, LaunchMetadata), AccessError> {
        let instance = restricted_instance(receipt.owner(), &receipt.manifest.pack_id)?;
        if guard.pack() != &instance || guard.root() != receipt.root {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        let storage = Storage::new(guard.root()).map_err(|_| disk_error())?;
        let current = read_record(&storage, receipt.owner(), &receipt.manifest.pack_id)?;
        if !matches!(current.map(|record| record.state), Some(State::Active { installed })
            if installed.generation == receipt.generation()
                && installed.release.binding == receipt.signed().binding
                && installed.prepared_game_generation == receipt.installed.prepared_game_generation)
        {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        let target = game_target(
            instance.clone(),
            &receipt.manifest,
            receipt.installed.compatibility,
        )
        .await?;
        let game = self
            .0
            .game
            .launch_handoff(guard, &receipt.installed.prepared_game_generation, &target)
            .await
            .map_err(|issue| issue.code)?;
        let files = selected_files(&receipt.manifest)?
            .into_iter()
            .map(|(path, file)| (path, file.sha512.clone()))
            .collect::<Vec<_>>();
        tokio::task::spawn_blocking(move || {
            for (path, sha512) in files {
                if digest_at(&storage, &destination(&instance, &path)?)?.as_deref() != Some(&sha512)
                {
                    return Err(ErrorCode::InstallIntegrityFailed.into());
                }
            }
            Ok(game)
        })
        .await
        .map_err(|_| ErrorCode::Internal)?
    }

    async fn prepare_protected_game(
        &self,
        guard: &PackMutationGuard,
        target: InstallTarget,
        release: &VerifiedRestrictedPack,
        cancel: &CancellationToken,
    ) -> Result<String, AccessError> {
        let token = cancel.child_token();
        let operation = self.0.game.prepare_restricted_game(guard, target, &token);
        tokio::pin!(operation);
        tokio::select! {
            biased;
            () = release.selector.scope.retired() => {
                token.cancel();
                let _ = operation.await;
                Err(AccessError::ViewChanged)
            }
            result = &mut operation => result.map_err(|issue| issue.code.into()),
        }
    }
}

struct Pending<'a> {
    record: Record,
    prior: BTreeMap<String, ProtectedFile>,
    target: BTreeMap<String, &'a ProtectedFile>,
    replay: bool,
    generation: u64,
}

impl<'a> Pending<'a> {
    fn load(
        storage: &Storage,
        owner: &str,
        pack_id: &str,
        access: &CatalogAccess,
        release: &'a VerifiedRestrictedPack,
        compatibility: CompatibilityMode,
    ) -> Result<Self, AccessError> {
        let record = read_record(storage, owner, pack_id)?;
        let (previous, replay) = match record.map(|record| record.state) {
            None => (None, false),
            Some(State::Active { installed }) => (Some(installed), false),
            Some(State::Applying {
                previous, target, ..
            }) => {
                if target.binding != release.signed().binding {
                    return Err(ErrorCode::InstallTargetChanged.into());
                }
                (previous, true)
            }
        };
        let (prior, generation) = match &previous {
            None => (BTreeMap::new(), 1),
            Some(installed) => {
                let manifest = checked_inventory(access, pack_id, installed)?;
                let prior = selected_files(&manifest)?
                    .into_iter()
                    .map(|(path, file)| (path, file.clone()))
                    .collect();
                let generation = installed
                    .generation
                    .checked_add(1)
                    .ok_or(ErrorCode::InstallMetadataInvalid)?;
                (prior, generation)
            }
        };
        Ok(Self {
            record: Record {
                owner: owner.to_owned(),
                pack_id: pack_id.to_owned(),
                state: State::Applying {
                    previous,
                    target: release.signed().clone(),
                    compatibility,
                },
            },
            prior,
            target: selected_files(release.manifest())?,
            replay,
            generation,
        })
    }

    fn check_destinations(
        &self,
        storage: &Storage,
        instance: &RelativePath,
    ) -> Result<(), AccessError> {
        for (path, prior) in &self.prior {
            let actual = digest_at(storage, &destination(instance, path)?)?;
            if let Some(digest) = actual
                && digest != prior.sha512
                && !(self.replay
                    && self
                        .target
                        .get(path)
                        .is_some_and(|file| digest == file.sha512))
            {
                return Err(ErrorCode::ModpackUnmanagedConflict.into());
            }
        }
        for (path, file) in self
            .target
            .iter()
            .filter(|(path, _)| !self.prior.contains_key(*path))
        {
            let actual = digest_at(storage, &destination(instance, path)?)?;
            if let Some(digest) = actual
                && !(self.replay && digest == file.sha512)
            {
                return Err(ErrorCode::ModpackUnmanagedConflict.into());
            }
        }
        Ok(())
    }

    fn activate(
        mut self,
        storage: &Storage,
        instance: &RelativePath,
        staged: &[StagedProtectedFile],
        prepared_game_generation: String,
    ) -> Result<ProtectedInstallation, AccessError> {
        self.check_destinations(storage, instance)?;
        for ((path, file), staged) in self.target.iter().zip(staged) {
            let destination = destination(instance, path)?;
            let current = digest_at(storage, &destination)?;
            if current.as_deref() == Some(&file.sha512) {
                continue;
            }
            let expected = self.prior.get(path).map(|prior| prior.sha512.as_str());
            if current.is_some() && current.as_deref() != expected {
                return Err(ErrorCode::ModpackUnmanagedConflict.into());
            }
            transaction::place(
                storage,
                &destination,
                &staged.path,
                current.as_deref(),
                &file.sha512,
                file.size,
            )
            .map_err(|issue| issue.code)?;
        }
        for (path, file) in self
            .prior
            .iter()
            .filter(|(path, _)| !self.target.contains_key(*path))
        {
            transaction::prune(storage, &destination(instance, path)?, &file.sha512)
                .map_err(|issue| issue.code)?;
        }
        let State::Applying {
            target,
            compatibility,
            ..
        } = self.record.state
        else {
            return Err(ErrorCode::InstallMetadataInvalid.into());
        };
        self.record.state = State::Active {
            installed: Installed {
                generation: self.generation,
                release: target,
                prepared_game_generation,
                compatibility,
            },
        };
        protected::write(storage, &self.record).map_err(|_| disk_error())?;
        Ok(ProtectedInstallation {
            generation: self.generation,
        })
    }
}

/// The signed manifest is the ownership inventory. Optional and server-only content
/// has no active placement in a default client installation.
fn selected_files(
    manifest: &ProtectedManifest,
) -> Result<BTreeMap<String, &ProtectedFile>, AccessError> {
    manifest
        .files
        .iter()
        .filter(|file| !file.optional && file.side != FileSide::Server)
        .map(|file| {
            let path = managed_destination(&file.destination)
                .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
            Ok((path, file))
        })
        .collect()
}

async fn game_target(
    instance: RelativePath,
    manifest: &ProtectedManifest,
    compatibility: CompatibilityMode,
) -> Result<InstallTarget, AccessError> {
    let game = manifest
        .game
        .as_ref()
        .ok_or(ErrorCode::InstallMetadataInvalid)?;
    let platform = Platform::detect()
        .await
        .map_err(|_| ErrorCode::InstallPlatformUnsupported)?;
    let available = platform.x64_emulation_available();
    let platform = platform
        .with_compatibility(compatibility, available)
        .map_err(|_| ErrorCode::InstallPlatformUnsupported)?;
    let loader = match game.loader {
        LoaderKind::Fabric => LoaderFamily::Fabric,
        LoaderKind::Forge => LoaderFamily::Forge,
        LoaderKind::Neoforge => LoaderFamily::NeoForge,
        LoaderKind::Quilt => LoaderFamily::Quilt,
    };
    Ok(InstallTarget {
        instance,
        minecraft: game.minecraft_version.clone(),
        loader: Some((loader, game.loader_version.clone())),
        pack_version: Some(manifest.version.clone()),
        java_major: None,
        platform,
    })
}

fn restricted_instance(owner: &str, pack_id: &str) -> Result<RelativePath, AccessError> {
    ensure_pack_id(pack_id).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
    if !valid_digest(owner, 32) {
        return Err(ErrorCode::InstallMetadataInvalid.into());
    }
    relative(&format!("restricted-instances/{owner}/{pack_id}"))
}

fn read_record(
    storage: &Storage,
    owner: &str,
    pack_id: &str,
) -> Result<Option<Record>, AccessError> {
    protected::read(storage, owner, pack_id).map_err(|error| {
        crate::modpacks::error::ModpackError::storage(&error)
            .code
            .into()
    })
}

fn installed_receipt(
    storage: &Storage,
    access: &CatalogAccess,
    owner: &str,
    pack_id: &str,
) -> Result<Option<RestrictedInstalledReceipt>, AccessError> {
    let Some(record) = read_record(storage, owner, pack_id)? else {
        return Ok(None);
    };
    let (installed, active) = match record.state {
        State::Active { installed } => (installed, true),
        State::Applying {
            previous: Some(installed),
            ..
        } => (installed, false),
        State::Applying { previous: None, .. } => {
            return Err(ErrorCode::InstallTargetUnavailable.into());
        }
    };
    let manifest = checked_inventory(access, pack_id, &installed)?;
    Ok(Some(RestrictedInstalledReceipt {
        owner: record.owner,
        root: storage.root().to_path_buf(),
        installed,
        manifest,
        active,
    }))
}

fn checked_inventory(
    access: &CatalogAccess,
    pack_id: &str,
    installed: &Installed,
) -> Result<ProtectedManifest, AccessError> {
    if installed.generation == 0
        || installed.release.binding.pack_id != pack_id
        || !valid_digest(&installed.prepared_game_generation, 64)
    {
        return Err(ErrorCode::InstallMetadataInvalid.into());
    }
    access.verify_retained_restricted(&installed.release)
}

fn relative(path: &str) -> Result<RelativePath, AccessError> {
    RelativePath::new(path).map_err(|_| ErrorCode::InstallMetadataInvalid.into())
}

fn destination(instance: &RelativePath, path: &str) -> Result<RelativePath, AccessError> {
    relative(&format!("{instance}/{path}"))
}

fn digest_at(storage: &Storage, path: &RelativePath) -> Result<Option<String>, AccessError> {
    transaction::digest_at(storage, path).map_err(|issue| issue.code.into())
}

fn check_cancel(cancel: &CancellationToken) -> Result<(), AccessError> {
    if cancel.is_cancelled() {
        return Err(AccessError::ViewChanged);
    }
    Ok(())
}

fn disk_error() -> AccessError {
    ErrorCode::InstallDataUnavailable.into()
}
