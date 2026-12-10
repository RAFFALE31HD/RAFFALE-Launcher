//! Shared operation state for modpack installation and maintenance.

#[path = "protected.rs"]
mod protected;
pub use protected::{ProtectedInstallation, RestrictedInstalledReceipt};
#[path = "supplement.rs"]
mod supplement;
pub use supplement::SupplementAccess;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
    },
};

use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;

use super::{
    error::ModpackError,
    progress::{ModpackConfirmation, ModpackOperationState, ModpackPhase, ModpackProgress},
};
use crate::{catalog::CatalogService, error::ErrorCode, install::service::InstallationService};

#[derive(Debug, Clone)]
pub struct ModpackService(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    game: InstallationService,
    catalog: CatalogService,
    operations: Mutex<BTreeMap<String, Operation>>,
    next_id: AtomicU32,
    events: broadcast::Sender<ModpackProgress>,
}

#[derive(Debug)]
struct Operation {
    root: PathBuf,
    snapshot: ModpackProgress,
    cancellation: CancellationToken,
    decision: Option<oneshot::Sender<bool>>,
}

#[derive(Debug, Clone)]
struct Work {
    id: u32,
    pack_id: String,
    cancellation: CancellationToken,
}

impl ModpackService {
    pub fn new(game: InstallationService, catalog: CatalogService) -> Self {
        let (events, _) = broadcast::channel(128);
        Self(Arc::new(Inner {
            game,
            catalog,
            operations: Mutex::default(),
            next_id: AtomicU32::new(1),
            events,
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ModpackProgress> {
        self.0.events.subscribe()
    }

    fn operations(&self) -> MutexGuard<'_, BTreeMap<String, Operation>> {
        self.0
            .operations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn begin(&self, root: &Path, pack_id: &str) -> Result<(Work, ModpackProgress), ModpackError> {
        let mut operations = self.operations();
        if operations
            .get(pack_id)
            .is_some_and(|op| op.snapshot.state.active())
        {
            return Err(ErrorCode::InstallBusy.into());
        }
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
        let cancellation = CancellationToken::new();
        let snapshot = ModpackProgress {
            operation_id: id,
            pack_id: pack_id.to_owned(),
            snapshot_revision: 1,
            phase: ModpackPhase::Planning,
            state: ModpackOperationState::Running,
            completed_files: 0,
            total_files: None,
            completed_bytes: 0,
            total_bytes: None,
            bytes_per_second: 0,
            confirmation: None,
            issue: None,
        };
        operations.insert(
            pack_id.to_owned(),
            Operation {
                root: root.to_path_buf(),
                snapshot: snapshot.clone(),
                cancellation: cancellation.clone(),
                decision: None,
            },
        );
        let _ = self.0.events.send(snapshot.clone());
        Ok((
            Work {
                id,
                pack_id: pack_id.to_owned(),
                cancellation,
            },
            snapshot,
        ))
    }

    fn report(&self, work: &Work, change: impl FnOnce(&mut Operation)) {
        let mut operations = self.operations();
        if let Some(operation) = operations
            .get_mut(&work.pack_id)
            .filter(|op| op.snapshot.operation_id == work.id)
        {
            change(operation);
            self.emit(operation);
        }
    }

    fn emit(&self, operation: &mut Operation) -> ModpackProgress {
        operation.snapshot.snapshot_revision =
            operation.snapshot.snapshot_revision.saturating_add(1);
        let snapshot = operation.snapshot.clone();
        let _ = self.0.events.send(snapshot.clone());
        snapshot
    }

    fn phase(&self, work: &Work, phase: ModpackPhase) {
        self.report(work, |operation| {
            operation.snapshot.phase = phase;
        });
    }

    fn finish(&self, work: &Work, result: Result<(), ModpackError>) {
        self.report(work, |operation| {
            operation.decision = None;
            operation.snapshot.confirmation = None;
            match result {
                Ok(()) => operation.snapshot.state = ModpackOperationState::Succeeded,
                Err(_) if work.cancellation.is_cancelled() => {
                    operation.snapshot.state = ModpackOperationState::Cancelled;
                }
                Err(error) => {
                    operation.snapshot.state = ModpackOperationState::Failed;
                    operation.snapshot.issue = Some(error.to_ipc());
                }
            }
        });
    }

    pub fn cancel(&self, operation_id: u32) -> Result<ModpackProgress, ModpackError> {
        let mut operations = self.operations();
        let operation = operations
            .values_mut()
            .find(|op| op.snapshot.operation_id == operation_id && op.snapshot.state.active())
            .ok_or(ErrorCode::InstallOperationUnknown)?;
        operation.cancellation.cancel();
        operation.decision = None;
        operation.snapshot.confirmation = None;
        operation.snapshot.state = ModpackOperationState::Cancelling;
        Ok(self.emit(operation))
    }

    pub fn confirm(
        &self,
        operation_id: u32,
        confirmation_id: u32,
        accept: bool,
    ) -> Result<ModpackProgress, ModpackError> {
        let mut operations = self.operations();
        let operation = operations
            .values_mut()
            .find(|op| {
                op.snapshot.operation_id == operation_id
                    && op.snapshot.state == ModpackOperationState::AwaitingConfirmation
                    && op
                        .snapshot
                        .confirmation
                        .as_ref()
                        .is_some_and(|value| value.confirmation_id == confirmation_id)
            })
            .ok_or(ErrorCode::ModpackConfirmationExpired)?;
        let decision = operation
            .decision
            .take()
            .ok_or(ErrorCode::ModpackConfirmationExpired)?;
        if !accept {
            operation.cancellation.cancel();
        }
        decision
            .send(accept)
            .map_err(|_| ErrorCode::ModpackConfirmationExpired)?;
        operation.snapshot.confirmation = None;
        operation.snapshot.state = if accept {
            ModpackOperationState::Running
        } else {
            ModpackOperationState::Cancelling
        };
        Ok(self.emit(operation))
    }

    async fn approval(&self, work: &Work, paths: Vec<String>) -> Result<(), ModpackError> {
        work.check()?;
        let (send, receive) = oneshot::channel();
        self.report(work, |operation| {
            if operation.cancellation.is_cancelled() {
                return;
            }
            operation.decision = Some(send);
            operation.snapshot.confirmation = Some(ModpackConfirmation {
                confirmation_id: operation.snapshot.snapshot_revision.saturating_add(1),
                affected_paths: paths,
            });
            operation.snapshot.state = ModpackOperationState::AwaitingConfirmation;
        });
        tokio::select! {
            result = receive => match result {
                Ok(true) => work.check(),
                _ => Err(ErrorCode::ModpackConfirmationExpired.into()),
            },
            () = work.cancellation.cancelled() => Err(ErrorCode::InstallOperationUnknown.into()),
        }
    }

    fn progress(
        &self,
        work: &Work,
        completed_files: u32,
        total_files: u32,
        completed_bytes: u64,
        total_bytes: u64,
    ) {
        self.report(work, |operation| {
            operation.snapshot.completed_files = completed_files;
            operation.snapshot.total_files = Some(total_files);
            operation.snapshot.completed_bytes = completed_bytes;
            operation.snapshot.total_bytes = Some(total_bytes);
            operation.snapshot.bytes_per_second = 0;
        });
    }

    fn transfer_progress(&self, work: &Work, completed_bytes: u64, rate: u64) {
        self.report(work, |operation| {
            operation.snapshot.completed_bytes = completed_bytes;
            operation.snapshot.bytes_per_second = rate;
        });
    }
}

impl Work {
    fn check(&self) -> Result<(), ModpackError> {
        if self.cancellation.is_cancelled() {
            return Err(ErrorCode::InstallOperationUnknown.into());
        }
        Ok(())
    }
}

use std::{collections::BTreeSet, fs, io};

use super::{
    diff::Action,
    journal::{Journal, JournalIntent, JournalPhase, PinnedTarget, read_journal},
    model::{Inventory, InventoryStatus},
    options,
    progress::{
        ModpackInstanceOptions, ModpackInstanceState, ModpackInstanceView, ModpackInstances,
        ModpackRetainedFolder,
    },
    recovery,
    release::VerifiedRelease,
    remove,
    store::{ensure_pack_id, read_inventory},
};
use crate::{
    install::{
        archive::RelativePath, coordination::PackMutationGuard, platform::CompatibilityMode,
        storage::Storage,
    },
    launch::{
        error::LaunchError,
        selection::{self, VerifiedSelection},
    },
    settings::service::DataRootLease,
};

struct Request {
    journal: Journal<Action>,
    release: VerifiedRelease,
    inventory: Option<Inventory>,
}

enum Selection {
    Latest {
        version: String,
        revision: u64,
        compatibility: CompatibilityMode,
        intent: JournalIntent,
    },
    Pending,
    Installed {
        choice: Option<(u64, String, bool)>,
    },
}

impl ModpackService {
    pub async fn install(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        version: &str,
        revision: u64,
        compatibility: CompatibilityMode,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(
            lease,
            pack_id,
            None,
            Selection::Latest {
                version: version.to_owned(),
                revision,
                compatibility,
                intent: JournalIntent::Install,
            },
        )
        .await
    }

    pub async fn update(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        version: &str,
        revision: u64,
        compatibility: CompatibilityMode,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(
            lease,
            pack_id,
            None,
            Selection::Latest {
                version: version.to_owned(),
                revision,
                compatibility,
                intent: JournalIntent::Update,
            },
        )
        .await
    }

    pub async fn resume(
        &self,
        lease: DataRootLease,
        pack_id: &str,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(lease, pack_id, None, Selection::Pending).await
    }

    pub async fn repair(
        &self,
        lease: DataRootLease,
        pack_id: &str,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(lease, pack_id, None, Selection::Installed { choice: None })
            .await
    }

    pub async fn set_optional(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        generation: u64,
        option_id: &str,
        enabled: bool,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(
            lease,
            pack_id,
            None,
            Selection::Installed {
                choice: Some((generation, option_id.to_owned(), enabled)),
            },
        )
        .await
    }

    /// Apply the public release and its eligible supplement under the same pack admission.
    pub async fn install_with_supplement(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        version: &str,
        revision: u64,
        compatibility: CompatibilityMode,
        access: SupplementAccess,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(
            lease,
            pack_id,
            Some(access),
            Selection::Latest {
                version: version.to_owned(),
                revision,
                compatibility,
                intent: JournalIntent::Install,
            },
        )
        .await
    }

    pub async fn update_with_supplement(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        version: &str,
        revision: u64,
        compatibility: CompatibilityMode,
        access: SupplementAccess,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(
            lease,
            pack_id,
            Some(access),
            Selection::Latest {
                version: version.to_owned(),
                revision,
                compatibility,
                intent: JournalIntent::Update,
            },
        )
        .await
    }

    pub async fn repair_with_supplement(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        access: SupplementAccess,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(
            lease,
            pack_id,
            Some(access),
            Selection::Installed { choice: None },
        )
        .await
    }

    pub async fn resume_with_supplement(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        access: SupplementAccess,
    ) -> Result<ModpackProgress, ModpackError> {
        self.launch(lease, pack_id, Some(access), Selection::Pending)
            .await
    }

    /// Apply a protected selector without projecting private operation state on public events.
    pub async fn set_supplement_optional(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        generation: u64,
        option_id: &str,
        enabled: bool,
        access: SupplementAccess,
    ) -> Result<(), ModpackError> {
        let guard = self.admit(lease, pack_id)?;
        let storage = Storage::new(guard.root())?;
        let inventory = guard
            .inventory()?
            .filter(|inventory| {
                inventory.status == InventoryStatus::Complete && inventory.generation == generation
            })
            .ok_or(ErrorCode::InstallTargetChanged)?;
        if options::option_path(&inventory, option_id).is_ok() {
            return Err(ErrorCode::CatalogOptionInvalid.into());
        }
        if remove::is_removing(&storage, pack_id)?
            || read_journal(&storage, pack_id, recovery::validate_action)?.is_some()
        {
            return Err(ErrorCode::InstallBusy.into());
        }
        let release = self
            .launch_release(guard.root(), &inventory)
            .await
            .map_err(|error| error.code)?;
        access
            .apply(
                &guard,
                &storage,
                &self.0.catalog,
                &release,
                &CancellationToken::new(),
                Some((option_id, enabled)),
            )
            .await
            .map_err(|error| error.code.into())
    }

    async fn launch(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        access: Option<SupplementAccess>,
        selection: Selection,
    ) -> Result<ModpackProgress, ModpackError> {
        let guard = self.admit(lease, pack_id)?;
        let storage = Storage::new(guard.root())?;
        if remove::is_removing(&storage, pack_id)? {
            return Err(ErrorCode::InstallBusy.into());
        }
        let mut request = self.select(&storage, pack_id, selection).await?;
        let (work, initial) = self.begin(storage.root(), pack_id)?;
        request.journal.operation_id = work.id;
        let service = self.clone();
        tokio::spawn(async move {
            let result = service.run(guard, &storage, &work, request, access).await;
            service.0.catalog.invalidate_local_projection().await;
            service.finish(&work, result);
        });
        Ok(initial)
    }

    fn admit(
        &self,
        lease: DataRootLease,
        pack_id: &str,
    ) -> Result<PackMutationGuard, ModpackError> {
        ensure_pack_id(pack_id).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        Ok(self
            .0
            .game
            .admit_pack(lease, &RelativePath::new(pack_id)?)?)
    }

    pub fn admit_launch(
        &self,
        lease: DataRootLease,
        pack_id: &str,
    ) -> Result<PackMutationGuard, LaunchError> {
        self.admit(lease, pack_id)
            .map_err(|error| match error.code {
                ErrorCode::InstallBusy => ErrorCode::LaunchBusy.into(),
                code => code.into(),
            })
    }

    pub async fn verify_launch(
        &self,
        guard: &PackMutationGuard,
        generation: u64,
    ) -> Result<VerifiedSelection, LaunchError> {
        let verified = self.verify_public_selection(guard, generation).await?;
        Self::reconcile_public_launch(guard, generation, &verified.release, None)?;
        Ok(verified)
    }

    pub(crate) async fn verify_public_selection(
        &self,
        guard: &PackMutationGuard,
        generation: u64,
    ) -> Result<VerifiedSelection, LaunchError> {
        let inventory = guard
            .inventory()
            .map_err(|error| error.code)?
            .filter(selection::installed)
            .ok_or(ErrorCode::InstallTargetUnavailable)?;
        if inventory.generation != generation {
            return Err(ErrorCode::LaunchSelectionStale.into());
        }
        let release = self.launch_release(guard.root(), &inventory).await?;
        // Failed refresh leaves the last accepted signed publication authoritative.
        let _ = self.0.catalog.refresh().await;
        self.0
            .catalog
            .check_known_eligibility(&release)
            .await
            .map_err(|issue| issue.code)?;
        let target = executor::game_target(guard, &release, inventory.compatibility_mode)
            .await
            .map_err(|error| error.code)?;
        let prepared = inventory
            .prepared_game_generation
            .as_deref()
            .ok_or(ErrorCode::InstallTargetUnavailable)?;
        let (handoff, metadata) = self
            .0
            .game
            .launch_handoff(guard, prepared, &target)
            .await
            .map_err(|error| error.code)?;

        let storage = Storage::new(guard.root()).map_err(|_| ErrorCode::InstallDataUnavailable)?;
        let desired = super::snapshot::normalize_with_jar_policy(
            release.manifest(),
            &inventory.optional_choices,
            executor::jar_disable_policy(&release),
        )
        .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        tokio::task::spawn_blocking(move || {
            let pending = read_journal(&storage, &inventory.pack_id, recovery::validate_action)
                .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
            if pending.is_some_and(|journal| {
                matches!(
                    journal.phase,
                    JournalPhase::Applying | JournalPhase::Committed
                )
            }) {
                return Err(ErrorCode::InstallTargetUnavailable.into());
            }
            selection::verify_files(&storage, &inventory, &desired)
        })
        .await
        .map_err(|_| ErrorCode::Internal)??;
        Ok(VerifiedSelection {
            release,
            handoff,
            metadata,
        })
    }

    /// Check loader-visible protected placements before releasing a spawn callback.
    pub(crate) fn reconcile_public_launch(
        guard: &PackMutationGuard,
        generation: u64,
        release: &VerifiedRelease,
        eligible: Option<&crate::access::catalog::VerifiedSupplement>,
    ) -> Result<(), LaunchError> {
        let inventory = guard
            .inventory()
            .map_err(|error| error.code)?
            .filter(|inventory| {
                selection::installed(inventory) && inventory.generation == generation
            })
            .ok_or(ErrorCode::LaunchSelectionStale)?;
        let storage = Storage::new(guard.root()).map_err(|_| ErrorCode::InstallDataUnavailable)?;
        let desired = super::snapshot::normalize_with_jar_policy(
            release.manifest(),
            &inventory.optional_choices,
            executor::jar_disable_policy(release),
        )
        .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        let eligible = eligible
            .filter(|value| supplement::matches_release(value.binding(), release))
            .map(|value| (value.scope().owner(), value.binding(), generation));
        supplement::reconcile(
            &storage,
            &inventory.pack_id,
            Some(&inventory),
            Some(&desired),
            eligible,
        )
        .map_err(|error| error.code.into())
    }

    pub(crate) async fn launch_release(
        &self,
        root: &Path,
        inventory: &Inventory,
    ) -> Result<VerifiedRelease, LaunchError> {
        let evidence = inventory
            .release_evidence
            .as_deref()
            .ok_or(ErrorCode::InstallTargetUnavailable)?;
        let release = self
            .0
            .catalog
            .load_release_evidence(root, evidence)
            .await
            .map_err(|issue| issue.code)?;
        if release.pack_id() != inventory.pack_id
            || Some(release.version()) != inventory.installed_version.as_deref()
            || Some(release.manifest_digest()) != inventory.manifest_digest.as_deref()
        {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        Ok(release)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "selection validates all entry points before creating a journal"
    )]
    async fn select(
        &self,
        storage: &Storage,
        pack_id: &str,
        selection: Selection,
    ) -> Result<Request, ModpackError> {
        let inventory = read_inventory(storage, pack_id)?;
        let pending = read_journal(storage, pack_id, recovery::validate_action)?;
        if let (
            Selection::Latest {
                version,
                revision,
                compatibility: CompatibilityMode::X64Emulation,
                intent,
            },
            Some(journal),
        ) = (&selection, &pending)
            && journal.phase == JournalPhase::PreparingGame
            && journal.compatibility_mode == CompatibilityMode::Native
            && journal.last_error == Some(ErrorCode::InstallJavaUnavailable)
            && journal.intent == *intent
            && journal.target.version == *version
            && journal.target.catalog_revision == *revision
        {
            let mut journal = journal.clone();
            let release = self
                .0
                .catalog
                .load_release_evidence(storage.root(), &journal.target.evidence_id)
                .await?;
            recovery::check_release(&journal, &release)?;
            journal.compatibility_mode = CompatibilityMode::X64Emulation;
            return Ok(Request {
                journal,
                release,
                inventory,
            });
        }
        if matches!(selection, Selection::Pending)
            || (matches!(selection, Selection::Installed { choice: None }) && pending.is_some())
        {
            let journal = pending.ok_or(ErrorCode::InstallTargetUnavailable)?;
            let release = self
                .0
                .catalog
                .load_release_evidence(storage.root(), &journal.target.evidence_id)
                .await?;
            recovery::check_release(&journal, &release)?;
            return Ok(Request {
                journal,
                release,
                inventory,
            });
        }
        if matches!(
            pending.as_ref().map(|journal| journal.phase),
            Some(JournalPhase::PreparingGame | JournalPhase::Applying | JournalPhase::Committed)
        ) || inventory
            .as_ref()
            .is_some_and(|inv| inv.status == InventoryStatus::Incomplete)
        {
            return Err(ErrorCode::InstallTargetChanged.into());
        }
        let (release, evidence_id, choices, compatibility_mode, intent, preference_write) =
            match selection {
                Selection::Latest {
                    version,
                    revision,
                    compatibility,
                    intent,
                } => {
                    if (intent == JournalIntent::Install) != inventory.is_none()
                        || inventory
                            .as_ref()
                            .and_then(|inv| inv.installed_version.as_deref())
                            == Some(version.as_str())
                    {
                        return Err(ErrorCode::InstallTargetChanged.into());
                    }
                    let release = self
                        .0
                        .catalog
                        .pin_release(pack_id, revision, &version)
                        .await
                        .map_err(|issue| match issue.code {
                            ErrorCode::CatalogPublicationChanged => {
                                ModpackError::from(ErrorCode::InstallTargetChanged)
                            }
                            _ => issue.into(),
                        })?;
                    let choices = self.0.catalog.release_choices(&release).await?;
                    let evidence_id = release.persist(storage.root())?;
                    (release, evidence_id, choices, compatibility, intent, None)
                }
                Selection::Installed { choice } => {
                    let installed = inventory
                        .as_ref()
                        .ok_or(ErrorCode::InstallTargetUnavailable)?;
                    let evidence_id = installed
                        .release_evidence
                        .clone()
                        .ok_or(ErrorCode::InstallTargetUnavailable)?;
                    let release = self
                        .0
                        .catalog
                        .load_release_evidence(storage.root(), &evidence_id)
                        .await?;
                    if release.pack_id() != pack_id
                        || installed.manifest_digest.as_deref() != Some(release.manifest_digest())
                        || installed.installed_version.as_deref() != Some(release.version())
                    {
                        return Err(ErrorCode::InstallTargetChanged.into());
                    }
                    let mut choices = installed.optional_choices.clone();
                    let (intent, preference_write) = if let Some((generation, id, enabled)) = choice
                    {
                        if installed.generation != generation || pending.is_some() {
                            return Err(ErrorCode::InstallTargetChanged.into());
                        }
                        let path = options::option_path(installed, &id)?;
                        choices.insert(path.clone(), enabled);
                        (JournalIntent::SetOption, Some(path))
                    } else {
                        (JournalIntent::Repair, None)
                    };
                    (
                        release,
                        evidence_id,
                        choices,
                        installed.compatibility_mode,
                        intent,
                        preference_write,
                    )
                }
                Selection::Pending => return Err(ErrorCode::InstallTargetUnavailable.into()),
            };
        let journal = Journal {
            operation_id: 0,
            intent,
            pack_id: pack_id.to_owned(),
            baseline_generation: inventory
                .as_ref()
                .map(|inv| inv.generation)
                .filter(|g| *g != 0),
            target: PinnedTarget {
                version: release.version().to_owned(),
                catalog_revision: release.catalog_revision(),
                manifest_digest: release.manifest_digest().to_owned(),
                evidence_id,
            },
            choices,
            compatibility_mode,
            preference_write,
            actions: Vec::new(),
            staged_blobs: Vec::new(),
            prepared_game_generation: None,
            phase: JournalPhase::Staging,
            last_error: None,
            committed_generation: None,
        };
        Ok(Request {
            journal,
            release,
            inventory,
        })
    }

    pub async fn instances(&self, root: &Path) -> Result<ModpackInstances, ModpackError> {
        let storage = Storage::new(root)?;
        let catalog = self.0.catalog.get().await;
        let advertised: BTreeMap<_, _> = catalog
            .cards
            .into_iter()
            .map(|card| (card.id, card.current_version))
            .collect();
        let mut ids: BTreeSet<String> = directory_ids(&storage, "instances")?;
        ids.extend(directory_ids(&storage, "modpack-work/instances")?);
        let operations: BTreeMap<_, _> = self
            .operations()
            .iter()
            .filter(|(_, operation)| operation.root == storage.root())
            .map(|(id, operation)| (id.clone(), operation.snapshot.clone()))
            .collect();
        ids.extend(operations.keys().cloned());
        let mut instances = Vec::new();
        for pack_id in ids {
            let inventory = match read_inventory(&storage, &pack_id) {
                Ok(inventory) => inventory,
                Err(error) if error.kind() == io::ErrorKind::InvalidData => continue,
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => continue,
                Err(error) => return Err(error.into()),
            };
            let pending = read_journal(&storage, &pack_id, recovery::validate_action)
                .ok()
                .flatten();
            let operation = operations.get(&pack_id).cloned();
            let removing_generation = remove::removing_generation(&storage, &pack_id)?;
            let removing = removing_generation.is_some();
            if inventory.is_none() && pending.is_none() && operation.is_none() && !removing {
                continue;
            }
            let generation =
                removing_generation.or_else(|| inventory.as_ref().map(|inv| inv.generation));
            let status = if removing {
                ModpackInstanceState::Removing
            } else {
                match inventory.as_ref().map(|inv| inv.status) {
                    Some(InventoryStatus::Complete) => ModpackInstanceState::Complete,
                    Some(InventoryStatus::Incomplete) => ModpackInstanceState::Incomplete,
                    None => ModpackInstanceState::Absent,
                }
            };
            let can_open = self.open_folder(root, Some(&pack_id), None).is_ok();
            let latest_eligible = advertised.contains_key(&pack_id);
            instances.push(ModpackInstanceView {
                generation,
                status,
                can_open,
                latest_eligible,
                can_resume: pending.is_some() && latest_eligible && !removing,
                can_repair: inventory.is_some() && latest_eligible && !removing,
                can_remove: inventory.is_some() || removing,
                installed_version: inventory.and_then(|inv| inv.installed_version),
                advertised_version: advertised.get(&pack_id).cloned(),
                pack_id,
                operation,
            });
        }
        Ok(ModpackInstances {
            instances,
            retained_folders: remove::retained(&storage)?,
        })
    }

    pub async fn options(
        &self,
        root: &Path,
        pack_id: &str,
    ) -> Result<ModpackInstanceOptions, ModpackError> {
        let root = root.to_path_buf();
        let pack_id = pack_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let storage = Storage::new(&root)?;
            let inventory =
                read_inventory(&storage, &pack_id)?.ok_or(ErrorCode::InstallTargetUnavailable)?;
            let pending = read_journal(&storage, &pack_id, recovery::validate_action)?;
            Ok(options::view(
                inventory,
                pending.as_ref().map(|journal| &journal.choices),
            ))
        })
        .await
        .map_err(|_| ErrorCode::Internal)?
    }

    pub async fn supplement_options(
        &self,
        lease: &DataRootLease,
        pack_id: &str,
        access: &SupplementAccess,
    ) -> Result<ModpackInstanceOptions, ModpackError> {
        let storage = Storage::new(lease.path())?;
        let inventory =
            read_inventory(&storage, pack_id)?.ok_or(ErrorCode::InstallTargetUnavailable)?;
        let mut view = ModpackInstanceOptions {
            pack_id: inventory.pack_id.clone(),
            generation: inventory.generation,
            items: Vec::new(),
        };
        if inventory.status != InventoryStatus::Complete {
            return Ok(view);
        }
        let release = self
            .launch_release(lease.path(), &inventory)
            .await
            .map_err(|error| error.code)?;
        let supplemental = access.options(lease, &storage, &release).await?;
        if read_inventory(&storage, pack_id)?.as_ref() == Some(&inventory) {
            view.items = supplemental;
        }
        Ok(view)
    }

    pub fn open_folder(
        &self,
        root: &Path,
        pack_id: Option<&str>,
        retained_id: Option<&str>,
    ) -> Result<PathBuf, ModpackError> {
        remove::open_folder(&Storage::new(root)?, pack_id, retained_id)
    }

    pub async fn remove(
        &self,
        lease: DataRootLease,
        pack_id: &str,
        generation: u64,
    ) -> Result<ModpackRetainedFolder, ModpackError> {
        let guard = self.admit(lease, pack_id)?;
        let storage = Storage::new(guard.root())?;
        if let Some(inventory) = guard
            .inventory()?
            .filter(|inventory| inventory.generation == generation)
        {
            supplement::reconcile(&storage, pack_id, Some(&inventory), None, None)?;
        }
        let result = remove::remove(&storage, pack_id, generation);
        if result.is_ok() {
            let mut operations = self.operations();
            if operations
                .get(pack_id)
                .is_some_and(|value| value.root == guard.root())
            {
                operations.remove(pack_id);
            }
        }
        self.0.catalog.invalidate_local_projection().await;
        result
    }
}

fn directory_ids(storage: &Storage, parent: &str) -> Result<BTreeSet<String>, ModpackError> {
    let probe = storage.path(&RelativePath::new(&format!(
        "{parent}/.raffale-directory-probe"
    ))?)?;
    let directory = probe.parent().ok_or(ErrorCode::InstallMetadataInvalid)?;
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => return Err(error.into()),
    };
    let mut ids = BTreeSet::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Ok(name) = entry.file_name().into_string()
            && ensure_pack_id(&name).is_ok()
        {
            ids.insert(name);
        }
    }
    Ok(ids)
}

#[path = "executor.rs"]
mod executor;
