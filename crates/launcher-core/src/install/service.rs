//! Game installation orchestration and restart-safe inventory queries.

use std::{
    collections::BTreeMap,
    fs, io,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    time::Instant,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio::{sync::broadcast, task::JoinSet};
use tokio_util::sync::CancellationToken;

use super::{
    archive::{ArchiveLimits, RelativePath, check_cancel, extract_native_archive},
    download::Downloader,
    endpoints::Endpoints,
    error::InstallFailure,
    launch::LaunchHandoff,
    model::hex,
    progress::{InstallPhase, InstallProgress, InstallReadiness, InstallState, InstallView},
    resolve::{InstallTarget, Recipe, resolve},
    storage::Storage,
};
use super::{
    loaders::LoaderFamily,
    platform::{CompatibilityMode, Platform},
};
use crate::{
    catalog::{CatalogService, Loader},
    error::ErrorCode,
    settings::service::{DataRootLease, SettingsService},
};

#[derive(Debug, Clone)]
pub struct InstallationService(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    downloader: Downloader,
    endpoints: Endpoints,
    active: Mutex<BTreeMap<RelativePath, Operation>>,
    next: AtomicU32,
    events: broadcast::Sender<InstallProgress>,
    shared: Mutex<Option<Storage>>,
}

#[derive(Debug)]
struct Operation {
    token: CancellationToken,
    snapshot: InstallProgress,
    last_sample: Instant,
    transferred: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GameRecord {
    recipe: Recipe,
    ready: bool,
    derived_files: Vec<DerivedFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DerivedFile {
    path: RelativePath,
    sha256: String,
}

#[derive(Clone, Copy)]
enum RecordSlot {
    Ready,
    Pending,
}

#[derive(Debug)]
enum Work {
    Prepare,
    Resume(Recipe),
    Repair(Recipe),
}

impl InstallationService {
    pub fn new(endpoints: Endpoints) -> io::Result<Self> {
        let downloader = Downloader::new(endpoints.clone())?;
        let (events, _) = broadcast::channel(128);
        Ok(Self(Arc::new(Inner {
            downloader,
            endpoints,
            active: Mutex::default(),
            next: AtomicU32::new(1),
            events,
            shared: Mutex::default(),
        })))
    }

    /// Run the reference recipe in disposable stages without publishing an install record.
    #[cfg(debug_assertions)]
    pub async fn capture_neoforge_reference(
        &self,
        lease: DataRootLease,
        target: InstallTarget,
    ) -> Result<String, InstallFailure> {
        use super::{
            model::ArtifactRole,
            resolve::{NeoForgeReference, resolve_reference},
        };
        let storage = self.storage(lease.path())?;
        let cancel = CancellationToken::new();
        let recipe = resolve_reference(&self.0.downloader, &storage, target, &cancel).await?;
        let plan = recipe
            .processors
            .as_ref()
            .ok_or(ErrorCode::InstallReferenceUnavailable)?;
        for artifact in &recipe.artifacts {
            if matches!(
                artifact.role,
                ArtifactRole::Java | ArtifactRole::JavaMetadata
            ) || artifact.destination == plan.archive
                || plan.inputs.contains(&artifact.destination)
            {
                self.0
                    .downloader
                    .ensure(&storage, artifact, &cancel)
                    .await
                    .map_err(|error| InstallFailure::acquisition(&error))?;
            }
        }
        for executable in &recipe.executables {
            let path = storage
                .path(executable)
                .map_err(|error| InstallFailure::storage(&error))?;
            make_executable(&path).map_err(|error| InstallFailure::storage(&error))?;
        }
        let mut reference = NeoForgeReference::for_recipe(&recipe)?;
        reference.outputs = plan
            .capture_references(&storage, &recipe.handoff.java, &cancel)
            .await?;
        serde_json::to_string_pretty(&reference)
            .map_err(|_| ErrorCode::InstallMetadataInvalid.into())
    }

    pub fn subscribe(&self) -> broadcast::Receiver<InstallProgress> {
        self.0.events.subscribe()
    }

    pub async fn prepare_pack(
        &self,
        settings: &SettingsService,
        catalog: &CatalogService,
        pack_id: &str,
        pack_version: &str,
        publication_revision: u64,
        compatibility_mode: CompatibilityMode,
    ) -> Result<InstallProgress, InstallFailure> {
        let release = catalog
            .installation_release(pack_id, pack_version, publication_revision)
            .await
            .map_err(|issue| match issue.code {
                ErrorCode::CatalogPublicationChanged => ErrorCode::InstallTargetChanged,
                _ => ErrorCode::InstallTargetUnavailable,
            })?;
        let platform = Platform::detect()
            .await
            .map_err(|_| ErrorCode::InstallPlatformUnsupported)?;
        let emulation_available = platform.x64_emulation_available();
        let platform = platform
            .with_compatibility(compatibility_mode, emulation_available)
            .map_err(|_| ErrorCode::InstallPlatformUnsupported)?;
        let loader = match release.loader.id {
            Loader::Fabric => LoaderFamily::Fabric,
            Loader::Forge => LoaderFamily::Forge,
            Loader::Neoforge => LoaderFamily::NeoForge,
            Loader::Quilt => LoaderFamily::Quilt,
        };
        let target = InstallTarget {
            instance: RelativePath::new(&release.pack_id)
                .map_err(|_| ErrorCode::InstallMetadataInvalid)?,
            minecraft: release.minecraft_version.clone(),
            loader: Some((loader, release.loader.version.clone())),
            pack_version: Some(release.version.clone()),
            java_major: release
                .java_major
                .map(u32::try_from)
                .transpose()
                .map_err(|_| ErrorCode::InstallMetadataInvalid)?,
            platform,
        };
        self.start(
            settings
                .lease_data_root()
                .map_err(|error| settings_error(&error))?,
            target,
        )
    }

    pub fn get(&self, root: &Path, pack: &RelativePath) -> Result<InstallView, InstallFailure> {
        let storage = self.storage(root)?;
        let pending = self.read_record(&storage, pack, RecordSlot::Pending)?;
        let ready = self.read_record(&storage, pack, RecordSlot::Ready)?;
        let record = match (pending, ready) {
            (Some(pending), Some(ready)) if ready.ready && pending.recipe == ready.recipe => {
                Some(ready)
            }
            (pending, ready) => pending.or(ready),
        };
        let operation = self.active().get(pack).map(|op| op.snapshot.clone());
        let readiness = match &record {
            None if operation.as_ref().is_some_and(|op| {
                matches!(op.state, InstallState::Running | InstallState::Cancelling)
            }) =>
            {
                InstallReadiness::Incomplete
            }
            None => InstallReadiness::Absent,
            Some(value) if value.ready && record_files_present(&storage, value) => {
                InstallReadiness::Ready
            }
            Some(value) if value.ready || !value.derived_files.is_empty() => {
                InstallReadiness::NeedsRepair
            }
            Some(_) => InstallReadiness::Incomplete,
        };
        Ok(InstallView {
            pack_id: pack.to_string(),
            pack_version: record.and_then(|record| record.recipe.target.pack_version),
            readiness,
            operation,
        })
    }

    pub fn start(
        &self,
        lease: DataRootLease,
        target: InstallTarget,
    ) -> Result<InstallProgress, InstallFailure> {
        self.begin(lease, target, Work::Prepare)
    }

    pub fn resume(
        &self,
        lease: DataRootLease,
        pack: &RelativePath,
    ) -> Result<InstallProgress, InstallFailure> {
        let storage = self.storage(lease.path())?;
        let record = self
            .read_record(&storage, pack, RecordSlot::Pending)?
            .ok_or(ErrorCode::InstallTargetUnavailable)?;
        self.begin(
            lease,
            record.recipe.target.clone(),
            Work::Resume(record.recipe),
        )
    }

    pub fn repair(
        &self,
        lease: DataRootLease,
        pack: &RelativePath,
    ) -> Result<InstallProgress, InstallFailure> {
        let storage = self.storage(lease.path())?;
        let record = self
            .read_record(&storage, pack, RecordSlot::Ready)?
            .ok_or(ErrorCode::InstallTargetUnavailable)?;
        self.begin(
            lease,
            record.recipe.target.clone(),
            Work::Repair(record.recipe),
        )
    }

    pub fn cancel(&self, id: u32) -> Result<InstallProgress, InstallFailure> {
        let mut active = self.active();
        let operation = active
            .values_mut()
            .find(|op| op.snapshot.operation_id == id)
            .ok_or(ErrorCode::InstallOperationUnknown)?;
        if operation.snapshot.state == InstallState::Running {
            operation.token.cancel();
            operation.snapshot.state = InstallState::Cancelling;
            self.publish(operation);
        }
        Ok(operation.snapshot.clone())
    }

    /// Build a launch handoff from a verified local inventory without contacting providers.
    pub async fn offline_handoff(
        &self,
        root: &Path,
        pack: &RelativePath,
    ) -> Result<LaunchHandoff, InstallFailure> {
        let storage = self.storage(root)?;
        let record = self
            .read_record(&storage, pack, RecordSlot::Ready)?
            .filter(|record| record.ready)
            .ok_or(ErrorCode::InstallTargetUnavailable)?;
        let token = CancellationToken::new();
        for artifact in &record.recipe.artifacts {
            let path = storage
                .path(&artifact.destination)
                .map_err(|error| InstallFailure::storage(&error))?;
            if !Downloader::verify(&path, artifact, &token)
                .await
                .map_err(|error| InstallFailure::storage(&error))?
            {
                return Err(ErrorCode::InstallIntegrityFailed.into());
            }
        }
        for entry in &record.derived_files {
            let path = storage
                .path(&entry.path)
                .map_err(|error| InstallFailure::storage(&error))?;
            if hash_file(&path, &token).map_err(|error| InstallFailure::storage(&error))?
                != entry.sha256
            {
                return Err(ErrorCode::InstallIntegrityFailed.into());
            }
        }
        Ok(record.recipe.handoff)
    }

    fn begin(
        &self,
        lease: DataRootLease,
        target: InstallTarget,
        work: Work,
    ) -> Result<InstallProgress, InstallFailure> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| ErrorCode::Internal)?;
        let storage = self.storage(lease.path())?;
        validate_instance(&target.instance).map_err(|error| InstallFailure::storage(&error))?;
        let pack = target.instance.clone();
        let token = CancellationToken::new();
        let mut active = self.active();
        if active.get(&pack).is_some_and(|previous| {
            matches!(
                previous.snapshot.state,
                InstallState::Running | InstallState::Cancelling
            )
        }) {
            return Err(ErrorCode::InstallBusy.into());
        }
        let mut operation = Operation {
            token: token.clone(),
            snapshot: InstallProgress {
                operation_id: self.0.next.fetch_add(1, Ordering::Relaxed),
                pack_id: pack.to_string(),
                snapshot_revision: 0,
                phase: if matches!(work, Work::Repair(_)) {
                    InstallPhase::Checking
                } else {
                    InstallPhase::Resolving
                },
                state: InstallState::Running,
                completed_files: 0,
                total_files: None,
                completed_bytes: 0,
                total_bytes: None,
                bytes_per_second: 0,
                issue: None,
            },
            last_sample: Instant::now(),
            transferred: 0,
        };
        self.publish(&mut operation);
        let first = operation.snapshot.clone();
        active.insert(pack.clone(), operation);
        drop(active);
        let service = self.clone();
        runtime.spawn(async move {
            let result = service.run(&storage, target, work, &token).await;
            drop(lease);
            service.update(&pack, |operation| {
                operation.snapshot.bytes_per_second = 0;
                match result {
                    Ok(()) => operation.snapshot.state = InstallState::Succeeded,
                    Err(_) if token.is_cancelled() => {
                        operation.snapshot.state = InstallState::Cancelled;
                    }
                    Err(issue) => {
                        operation.snapshot.state = InstallState::Failed;
                        operation.snapshot.issue = Some(issue.to_ipc());
                    }
                }
            });
        });
        Ok(first)
    }

    async fn run(
        &self,
        storage: &Storage,
        target: InstallTarget,
        work: Work,
        token: &CancellationToken,
    ) -> Result<(), InstallFailure> {
        let pack = target.instance.clone();
        let previous = self.read_record(storage, &pack, RecordSlot::Ready)?;
        let repairing = matches!(work, Work::Repair(_));
        let recipe = match work {
            Work::Prepare => resolve(&self.0.downloader, storage, target, token).await?,
            Work::Resume(recipe) | Work::Repair(recipe) => recipe,
        };
        self.validate_recipe(&recipe, &pack)?;
        let owned = previous
            .as_ref()
            .map_or_else(Vec::new, |record| record.derived_files.clone());
        let mut next = GameRecord {
            recipe,
            ready: false,
            derived_files: owned.clone(),
        };
        let slot = if repairing {
            RecordSlot::Ready
        } else {
            RecordSlot::Pending
        };
        Self::write_record(storage, &next, slot)?;
        self.update(&pack, |operation| {
            operation.snapshot.phase = if repairing {
                InstallPhase::Checking
            } else {
                InstallPhase::Downloading
            };
            operation.snapshot.total_files = u32::try_from(next.recipe.artifacts.len()).ok();
            operation.snapshot.total_bytes = next
                .recipe
                .artifacts
                .iter()
                .try_fold(0u64, |sum, entry| sum.checked_add(entry.size?));
        });
        self.acquire(storage, &pack, &next.recipe, token).await?;
        self.update(&pack, |op| {
            op.snapshot.phase = InstallPhase::Extracting;
            op.snapshot.bytes_per_second = 0;
        });

        if let Some(processors) = &next.recipe.processors {
            self.update(&pack, |op| op.snapshot.phase = InstallPhase::Processing);
            for path in &next.recipe.executables {
                let executable = storage
                    .path(path)
                    .map_err(|error| InstallFailure::storage(&error))?;
                make_executable(&executable).map_err(|error| InstallFailure::storage(&error))?;
            }
            processors
                .execute(storage, &next.recipe.handoff.java, token)
                .await?;
        }

        let recipe = next.recipe.clone();
        let stage_storage = storage.clone();
        let stage_token = token.clone();
        next.derived_files = tokio::task::spawn_blocking(move || {
            finalize(&stage_storage, &recipe, &owned, &stage_token)
        })
        .await
        .map_err(|_| ErrorCode::Internal)?
        .map_err(|error| InstallFailure::storage(&error))?;
        check_cancel(token).map_err(|error| InstallFailure::storage(&error))?;
        self.update(&pack, |op| op.snapshot.phase = InstallPhase::Finalizing);
        next.ready = true;
        Self::write_record(storage, &next, RecordSlot::Ready)?;
        if !repairing {
            let path = record_path(&pack, RecordSlot::Pending)
                .map_err(|error| InstallFailure::storage(&error))?;
            let path = storage
                .path(&path)
                .map_err(|error| InstallFailure::storage(&error))?;
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(InstallFailure::storage(&error)),
            }
        }
        Ok(())
    }

    async fn acquire(
        &self,
        storage: &Storage,
        pack: &RelativePath,
        recipe: &Recipe,
        token: &CancellationToken,
    ) -> Result<(), InstallFailure> {
        const PER_INSTALLATION: usize = 4;
        let mut queue = recipe.artifacts.iter();
        let mut running = JoinSet::new();
        loop {
            while running.len() < PER_INSTALLATION {
                let Some(artifact) = queue.next().cloned() else {
                    break;
                };
                let downloader = self.0.downloader.clone();
                let storage = storage.clone();
                let token = token.clone();
                let service = self.clone();
                let pack = pack.clone();
                running.spawn(async move {
                    let result = downloader
                        .ensure_observed(&storage, &artifact, &token, |delta| {
                            service.transfer_progress(&pack, delta);
                        })
                        .await;
                    (result, artifact.size.unwrap_or(0))
                });
            }
            let Some(job) = running.join_next().await else {
                break;
            };
            let (result, bytes) = job.map_err(|_| ErrorCode::Internal)?;
            match result {
                Ok(_) => {}
                Err(error) => {
                    running.shutdown().await;
                    return Err(InstallFailure::acquisition(&error));
                }
            }
            self.update(pack, |op| {
                op.snapshot.completed_files = op.snapshot.completed_files.saturating_add(1);
                op.snapshot.completed_bytes = op.snapshot.completed_bytes.saturating_add(bytes);
            });
        }
        Ok(())
    }

    fn transfer_progress(&self, pack: &RelativePath, delta: u64) {
        if let Some(operation) = self.active().get_mut(pack) {
            operation.transferred = operation.transferred.saturating_add(delta);
            let millis = operation.last_sample.elapsed().as_millis();
            if millis >= 100 {
                operation.snapshot.bytes_per_second =
                    u64::try_from(u128::from(operation.transferred) * 1000 / millis)
                        .unwrap_or(u64::MAX);
                operation.last_sample = Instant::now();
                operation.transferred = 0;
                self.publish(operation);
            }
        }
    }

    fn storage(&self, root: &Path) -> Result<Storage, InstallFailure> {
        let root = root
            .canonicalize()
            .map_err(|error| InstallFailure::storage(&error))?;
        let mut shared = self.0.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(current) = shared.as_ref().filter(|entry| entry.root() == root) {
            return Ok(current.clone());
        }
        let storage = Storage::new(&root).map_err(|error| InstallFailure::storage(&error))?;
        *shared = Some(storage.clone());
        Ok(storage)
    }

    fn active(&self) -> MutexGuard<'_, BTreeMap<RelativePath, Operation>> {
        self.0.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn publish(&self, operation: &mut Operation) {
        operation.snapshot.snapshot_revision =
            operation.snapshot.snapshot_revision.saturating_add(1);
        let _ = self.0.events.send(operation.snapshot.clone());
    }

    fn update(&self, pack: &RelativePath, edit: impl FnOnce(&mut Operation)) {
        if let Some(operation) = self.active().get_mut(pack) {
            edit(operation);
            self.publish(operation);
        }
    }

    fn read_record(
        &self,
        storage: &Storage,
        pack: &RelativePath,
        slot: RecordSlot,
    ) -> Result<Option<GameRecord>, InstallFailure> {
        use io::Read as _;
        let path = storage
            .path(&record_path(pack, slot).map_err(|error| InstallFailure::storage(&error))?)
            .map_err(|error| InstallFailure::storage(&error))?;
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(InstallFailure::storage(&error)),
        };
        let mut bytes = Vec::new();
        file.take(64 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|error| InstallFailure::storage(&error))?;
        let record: GameRecord =
            serde_json::from_slice(&bytes).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        self.validate_recipe(&record.recipe, pack)?;
        Ok(Some(record))
    }

    fn write_record(
        storage: &Storage,
        record: &GameRecord,
        slot: RecordSlot,
    ) -> Result<(), InstallFailure> {
        let path = storage
            .prepare(
                &record_path(&record.recipe.target.instance, slot)
                    .map_err(|error| InstallFailure::storage(&error))?,
            )
            .map_err(|error| InstallFailure::storage(&error))?;
        let bytes = serde_json::to_vec(record).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        crate::fsutil::write_atomic(&path, &bytes).map_err(|error| InstallFailure::storage(&error))
    }

    fn validate_recipe(&self, recipe: &Recipe, pack: &RelativePath) -> Result<(), InstallFailure> {
        let prefix = format!("instances/{pack}/");
        let installed: std::collections::BTreeSet<_> = recipe
            .artifacts
            .iter()
            .map(|item| &item.destination)
            .collect();
        let project_allowed = |path: &RelativePath| {
            path.as_str().starts_with("runtimes/")
                || path.as_str().starts_with("assets/virtual/")
                || path.as_str().starts_with(&format!("{prefix}resources/"))
        };
        if recipe.schema_version != 1
            || recipe.target.instance != *pack
            || installed.len() != recipe.artifacts.len()
            || recipe.artifacts.iter().any(|item| {
                item.hashes.is_empty()
                    || !self.0.endpoints.allows(item.role, &item.source)
                    || !["versions/", "libraries/", "runtimes/", "assets/"]
                        .iter()
                        .any(|root| item.destination.as_str().starts_with(root))
            })
            || recipe.projects.iter().any(|entry| {
                !installed.contains(&entry.source) || !project_allowed(&entry.destination)
            })
            || recipe
                .executables
                .iter()
                .any(|path| !path.as_str().starts_with("runtimes/") || !installed.contains(path))
            || recipe.processors.as_ref().is_some_and(|plan| {
                !installed.contains(&plan.archive)
                    || plan.inputs.iter().any(|path| !installed.contains(path))
                    || plan
                        .generated
                        .iter()
                        .any(|output| !output.path.as_str().starts_with("libraries/"))
            })
            || recipe.embedded.iter().any(|entry| {
                !installed.contains(&entry.archive)
                    || !entry.destination.as_str().starts_with("libraries/")
                    || super::model::Digest::sha256(&entry.sha256).is_err()
            })
            || recipe.natives.iter().any(|entry| {
                !installed.contains(&entry.archive)
                    || !entry
                        .output
                        .as_str()
                        .starts_with(&format!("{prefix}game-natives/"))
            })
        {
            return Err(ErrorCode::InstallMetadataInvalid.into());
        }
        Ok(())
    }
}

fn record_files_present(storage: &Storage, record: &GameRecord) -> bool {
    record
        .recipe
        .artifacts
        .iter()
        .map(|artifact| &artifact.destination)
        .chain(record.derived_files.iter().map(|file| &file.path))
        .all(|path| storage.path(path).is_ok_and(|absolute| absolute.is_file()))
}

fn validate_instance(pack: &RelativePath) -> io::Result<()> {
    if pack.as_str().contains('/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid installation instance",
        ));
    }
    Ok(())
}

fn record_path(pack: &RelativePath, slot: RecordSlot) -> io::Result<RelativePath> {
    validate_instance(pack)?;
    let filename = match slot {
        RecordSlot::Ready => "game-install.json",
        RecordSlot::Pending => "game-install-pending.json",
    };
    RelativePath::new(&format!("instances/{pack}/{filename}"))
}

fn finalize(
    storage: &Storage,
    recipe: &Recipe,
    owned: &[DerivedFile],
    token: &CancellationToken,
) -> io::Result<Vec<DerivedFile>> {
    let mut derived = Vec::new();
    for path in &recipe.executables {
        check_cancel(token)?;
        make_executable(&storage.path(path)?)?;
    }
    for project in &recipe.projects {
        check_cancel(token)?;
        let source = storage.path(&project.source)?;
        let destination = storage.prepare(&project.destination)?;
        let sha256 = hash_file(&source, token)?;
        let current = hash_file(&destination, token);
        if current.as_ref().is_ok_and(|current| current == &sha256) {
            if project.executable {
                make_executable(&destination)?;
            }
        } else {
            match current {
                Ok(_)
                    if project.destination.as_str().starts_with("instances/")
                        && !owned.iter().any(|entry| entry.path == project.destination) =>
                {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "player data occupies an asset projection",
                    ));
                }
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            promote_copy(&source, &destination, project.executable)?;
        }
        derived.push(DerivedFile {
            path: project.destination.clone(),
            sha256,
        });
    }
    if let Some(processors) = &recipe.processors {
        for output in &processors.generated {
            let path = storage.path(&output.path)?;
            derived.push(DerivedFile {
                path: output.path.clone(),
                sha256: hash_file(&path, token)?,
            });
        }
    }
    for library in &recipe.embedded {
        check_cancel(token)?;
        let source = storage.path(&library.archive)?;
        let bytes =
            super::loaders::forge::installer_entry(&source, &library.entry, 64 * 1024 * 1024)?
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "embedded library missing")
                })?;
        if hex(&Sha256::digest(&bytes)) != library.sha256 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "embedded library integrity check failed",
            ));
        }
        let lock = storage.destination_lock(&library.destination);
        let _guard = lock.blocking_lock();
        let target = storage.prepare(&library.destination)?;
        if !hash_file(&target, token).is_ok_and(|hash| hash == library.sha256) {
            crate::fsutil::write_atomic(&target, &bytes)?;
        }
        derived.push(DerivedFile {
            path: library.destination.clone(),
            sha256: library.sha256.clone(),
        });
    }
    for native in &recipe.natives {
        check_cancel(token)?;
        let archive = fs::read(storage.path(&native.archive)?)?;
        let stage = tempfile::tempdir_in(storage.root())?;
        let output = stage.path().join("output");
        let excludes: Vec<_> = native.excluded.iter().map(String::as_str).collect();
        extract_native_archive(
            &archive,
            &output,
            &excludes,
            ArchiveLimits::default(),
            token,
        )?;
        promote_native_tree(storage, &output, &native.output, token, &mut derived)?;
    }
    Ok(derived)
}

fn promote_native_tree(
    storage: &Storage,
    directory: &Path,
    prefix: &RelativePath,
    token: &CancellationToken,
    derived: &mut Vec<DerivedFile>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        check_cancel(token)?;
        let entry = entry?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| io::Error::other("invalid native name"))?;
        let path = RelativePath::new(&format!("{prefix}/{name}"))?;
        if entry.file_type()?.is_dir() {
            promote_native_tree(storage, &entry.path(), &path, token, derived)?;
        } else {
            let destination = storage.prepare(&path)?;
            let sha256 = hash_file(&entry.path(), token)?;
            if !hash_file(&destination, token).is_ok_and(|existing| existing == sha256) {
                promote_copy(&entry.path(), &destination, false)?;
            }
            derived.push(DerivedFile { path, sha256 });
        }
    }
    Ok(())
}

fn promote_copy(source: &Path, destination: &Path, executable: bool) -> io::Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("missing copy parent"))?;
    let temporary = tempfile::NamedTempFile::new_in(parent)?;
    fs::copy(source, temporary.path())?;
    if executable {
        make_executable(temporary.path())?;
    }
    temporary.as_file().sync_all()?;
    temporary
        .persist(destination)
        .map_err(|error| error.error)?;
    Ok(())
}

fn hash_file(path: &Path, token: &CancellationToken) -> io::Result<String> {
    use io::Read as _;
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        check_cancel(token)?;
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hex(&hash.finalize()));
        }
        hash.update(&buffer[..read]);
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let permissions = fs::metadata(path)?.permissions();
    if permissions.mode() & 0o100 == 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(permissions.mode() | 0o100))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(path: &Path) -> io::Result<()> {
    fs::metadata(path).map(|_| ())
}

pub fn settings_error(error: &crate::error::CoreError) -> InstallFailure {
    match error.code() {
        ErrorCode::DataDirMoveInProgress => ErrorCode::InstallBusy,
        _ => ErrorCode::InstallDataUnavailable,
    }
    .into()
}
