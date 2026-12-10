//! Root-scoped game launch admission, supervision and diagnostic reads.

#[path = "restricted.rs"]
mod restricted;

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use secrecy::ExposeSecret as _;
use serde::Serialize;
use tokio::sync::{broadcast, watch};
use ts_rs::TS;

use crate::{
    accounts::{AccountService, LaunchAccountView, LaunchConnectivity},
    catalog::CatalogService,
    error::ErrorCode,
    install::{coordination::PackMutationGuard, storage::Storage},
    ipc_types::AccountSessionState,
    modpacks::{
        service::{ModpackService, SupplementAccess},
        store::{ensure_pack_id, read_inventory},
    },
    settings::{GameWindowBehavior, service::SettingsService},
};

use super::{
    arguments::{LaunchIdentity, LaunchInput, build_command},
    console::{ConsolePage, DiagnosticsStore, Sanitizer, StreamKind},
    crash::{CrashBaseline, ReportPage},
    error::LaunchError,
    policy::CachedSessionPolicy,
    preferences::{self, InstanceMemorySettings},
    process::{self, ChildOutcome},
    recovery::{self, ProcessObservation, RecoveryRecord},
    selection,
    state::{
        DataRootRevision, DiagnosticsAvailability, GameSession, InstanceMemoryView,
        InstanceSelector, LaunchAvailability, LaunchStage, LaunchView, PlaySelector, SessionId,
        SessionSnapshot, SessionTransition,
    },
};

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConsoleChanged {
    pub pack_id: String,
    pub data_root_revision: DataRootRevision,
    pub session_id: SessionId,
    #[ts(type = "number")]
    pub latest_sequence: u64,
}

#[derive(Clone)]
pub struct LaunchService(Arc<Inner>);

impl std::fmt::Debug for LaunchService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchService").finish_non_exhaustive()
    }
}

struct Inner {
    settings: Arc<SettingsService>,
    modpacks: ModpackService,
    catalog: CatalogService,
    accounts: Result<AccountService, ErrorCode>,
    cached_session_policy: CachedSessionPolicy,
    home: Option<PathBuf>,
    sessions: Mutex<BTreeMap<String, GameSession>>,
    restricted_sessions: Mutex<BTreeMap<String, restricted::RestrictedSession>>,
    restricted_events: broadcast::Sender<u64>,
    events: broadcast::Sender<SessionSnapshot>,
    console_events: broadcast::Sender<ConsoleChanged>,
    running: watch::Sender<BTreeMap<String, GameWindowBehavior>>,
    diagnostics: DiagnosticsStore,
    restricted_diagnostics: DiagnosticsStore,
}

impl LaunchService {
    pub fn new(
        settings: Arc<SettingsService>,
        modpacks: ModpackService,
        catalog: CatalogService,
        accounts: Result<AccountService, ErrorCode>,
        home: Option<PathBuf>,
    ) -> Self {
        Self::with_cached_session_policy(
            settings,
            modpacks,
            catalog,
            accounts,
            home,
            CachedSessionPolicy::default(),
        )
    }

    /// The synthetic fallback decision is accepted only by a loopback account provider.
    pub fn with_cached_session_policy(
        settings: Arc<SettingsService>,
        modpacks: ModpackService,
        catalog: CatalogService,
        accounts: Result<AccountService, ErrorCode>,
        home: Option<PathBuf>,
        cached_session_policy: CachedSessionPolicy,
    ) -> Self {
        Self(Arc::new(Inner {
            settings,
            modpacks,
            catalog,
            accounts,
            cached_session_policy,
            home,
            sessions: Mutex::default(),
            restricted_sessions: Mutex::default(),
            restricted_events: broadcast::channel(32).0,
            events: broadcast::channel(128).0,
            console_events: broadcast::channel(128).0,
            running: watch::channel(BTreeMap::new()).0,
            diagnostics: DiagnosticsStore::default(),
            restricted_diagnostics: DiagnosticsStore::default(),
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionSnapshot> {
        self.0.events.subscribe()
    }

    pub fn subscribe_console(&self) -> broadcast::Receiver<ConsoleChanged> {
        self.0.console_events.subscribe()
    }

    pub fn subscribe_restricted(&self) -> broadcast::Receiver<u64> {
        self.0.restricted_events.subscribe()
    }

    pub fn subscribe_running(&self) -> watch::Receiver<BTreeMap<String, GameWindowBehavior>> {
        self.0.running.subscribe()
    }

    pub fn requires_supervision(&self) -> bool {
        let active = |session: &GameSession| {
            let stage = session.snapshot().stage;
            !stage.is_terminal() && stage != LaunchStage::RecoveryBlocked
        };
        self.sessions().values().any(active)
            || self
                .restricted_sessions()
                .values()
                .any(|entry| active(&entry.session))
    }

    pub async fn view(&self, pack_id: &str) -> Result<LaunchView, LaunchError> {
        ensure_pack_id(pack_id).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        let lease = self
            .0
            .settings
            .lease_data_root()
            .map_err(|error| error.code())?;
        let root_revision = DataRootRevision::try_from(lease.revision().to_owned())?;
        let storage = Storage::new(lease.path()).map_err(|_| ErrorCode::InstallDataUnavailable)?;
        let account = self.account_view().await;
        let inventory =
            read_inventory(&storage, pack_id).map_err(|_| ErrorCode::InstallMetadataInvalid)?;
        let instance_selector = inventory
            .as_ref()
            .filter(|value| selection::complete(value))
            .map(|inventory| InstanceSelector {
                pack_id: pack_id.to_owned(),
                data_root_revision: root_revision.clone(),
                generation: inventory.generation,
            });
        let guard = self.0.modpacks.admit_launch(
            self.0
                .settings
                .lease_data_root()
                .map_err(|error| error.code())?,
            pack_id,
        );
        let latest_session = self.latest(pack_id, &root_revision);
        let mut memory = None;
        let availability = match (
            &guard,
            inventory
                .as_ref()
                .filter(|value| selection::complete(value)),
        ) {
            (Err(error), _) => Err(*error),
            (Ok(_), None) => Err(ErrorCode::InstallTargetUnavailable.into()),
            (Ok(guard), Some(inventory)) => {
                let result = preferences::instance_memory(&self.0.settings, guard);
                if let Ok(settings) = result {
                    memory = Some(self.memory_view(settings));
                }
                let preferences = result.and_then(|value| {
                    if self.0.settings.bounds().contains(value.effective_max_mib) {
                        account_status(&account)
                    } else {
                        Err(ErrorCode::MemoryOutOfRange.into())
                    }
                });
                if preferences.is_ok() {
                    self.check_local_release(guard, inventory).await
                } else {
                    preferences
                }
            }
        };
        if self.account_view().await != account
            || read_inventory(&storage, pack_id).map_err(|_| ErrorCode::InstallMetadataInvalid)?
                != inventory
        {
            return Err(ErrorCode::LaunchSelectionStale.into());
        }
        let play_selector = availability.ok().and_then(|()| {
            Some(PlaySelector {
                instance: instance_selector.clone()?,
                account_selection_revision: account.as_ref().ok()?.selection_revision,
            })
        });
        let latest_session = if guard
            .as_ref()
            .is_err_and(|e| e.code == ErrorCode::LaunchRecoveryBlocked)
        {
            recovery::session_id(storage.root(), pack_id)
                .and_then(|id| SessionId::try_from(id).ok())
                .map(|id| {
                    GameSession::recovery_blocked(pack_id.to_owned(), root_revision.clone(), id)
                        .snapshot()
                })
                .or(latest_session)
        } else {
            latest_session
        };
        drop(lease);
        Ok(LaunchView {
            pack_id: pack_id.to_owned(),
            data_root_revision: root_revision,
            instance_selector,
            play_selector,
            availability: match availability {
                Ok(()) => LaunchAvailability::Available,
                Err(error) => LaunchAvailability::Blocked {
                    issue: error.to_ipc(),
                },
            },
            latest_session,
            memory,
        })
    }

    async fn check_local_release(
        &self,
        guard: &PackMutationGuard,
        inventory: &crate::modpacks::model::Inventory,
    ) -> Result<(), LaunchError> {
        if !selection::installed(inventory) {
            return Err(ErrorCode::InstallTargetUnavailable.into());
        }
        let release = self
            .0
            .modpacks
            .launch_release(guard.root(), inventory)
            .await?;
        self.0
            .catalog
            .check_known_eligibility(&release)
            .await
            .map_err(|issue| issue.code.into())
    }

    pub fn set_instance_memory(
        &self,
        selection: &InstanceSelector,
        max_memory_mib: Option<u32>,
    ) -> Result<InstanceMemoryView, LaunchError> {
        let guard = self.admit(selection)?;
        let memory = preferences::set_instance_memory(
            &self.0.settings,
            &guard,
            selection.data_root_revision.as_str(),
            selection.generation,
            max_memory_mib,
        )?;
        Ok(self.memory_view(memory))
    }

    pub async fn start(&self, selection: PlaySelector) -> Result<SessionSnapshot, LaunchError> {
        self.start_inner(selection, None).await
    }

    pub async fn start_with_supplement(
        &self,
        selection: PlaySelector,
        access: SupplementAccess,
    ) -> Result<SessionSnapshot, LaunchError> {
        self.start_inner(selection, Some(access)).await
    }

    async fn start_inner(
        &self,
        selection: PlaySelector,
        access: Option<SupplementAccess>,
    ) -> Result<SessionSnapshot, LaunchError> {
        let guard = self.admit(&selection.instance)?;
        let current = self.account_view().await;
        account_status(&current)?;
        if current?.selection_revision != selection.account_selection_revision {
            return Err(ErrorCode::LaunchSelectionStale.into());
        }
        let preferences = preferences::resolve(&self.0.settings, &guard)?;
        let session = GameSession::new(&selection.instance);
        let initial = session.snapshot();
        {
            let mut sessions = self.sessions();
            if sessions
                .get(&initial.pack_id)
                .is_some_and(|session| !session.snapshot().stage.is_terminal())
            {
                return Err(ErrorCode::LaunchBusy.into());
            }
            self.0
                .diagnostics
                .begin(&initial.pack_id, initial.session_id.as_str());
            sessions.insert(initial.pack_id.clone(), session);
            let _ = self.0.events.send(initial.clone());
        }
        let service = self.clone();
        let accepted = initial.clone();
        tokio::spawn(async move {
            let result =
                Box::pin(service.run(guard, selection, &accepted, preferences, access)).await;
            if let Err(error) = result {
                service.transition(&accepted, SessionTransition::StartFailed(error));
            }
        });
        Ok(initial)
    }

    pub fn console(
        &self,
        pack_id: &str,
        root: &DataRootRevision,
        session: &SessionId,
        after: Option<u64>,
        through: Option<u64>,
    ) -> Result<ConsolePage, LaunchError> {
        let _lease = self.diagnostic_lease(pack_id, root, session)?;
        self.0
            .diagnostics
            .console_through(pack_id, session.as_str(), after, through)
            .ok_or_else(|| ErrorCode::LaunchDiagnosticUnavailable.into())
    }

    pub fn report(
        &self,
        pack_id: &str,
        root: &DataRootRevision,
        session: &SessionId,
        cursor: Option<u32>,
    ) -> Result<ReportPage, LaunchError> {
        let _lease = self.diagnostic_lease(pack_id, root, session)?;
        self.0
            .diagnostics
            .report(pack_id, session.as_str(), cursor)
            .ok_or_else(|| ErrorCode::LaunchDiagnosticUnavailable.into())
    }

    fn diagnostic_lease(
        &self,
        pack_id: &str,
        root: &DataRootRevision,
        session: &SessionId,
    ) -> Result<crate::settings::service::DataRootLease, LaunchError> {
        let lease = self
            .0
            .settings
            .lease_data_root()
            .map_err(|error| error.code())?;
        if lease.revision() != root.as_str()
            || !self
                .latest(pack_id, root)
                .is_some_and(|value| &value.session_id == session)
        {
            return Err(ErrorCode::LaunchSelectionStale.into());
        }
        Ok(lease)
    }

    fn admit(&self, selection: &InstanceSelector) -> Result<PackMutationGuard, LaunchError> {
        let lease = self
            .0
            .settings
            .lease_data_root()
            .map_err(|error| error.code())?;
        if lease.revision() != selection.data_root_revision.as_str() {
            return Err(ErrorCode::LaunchSelectionStale.into());
        }
        let guard = self.0.modpacks.admit_launch(lease, &selection.pack_id)?;
        if !guard
            .inventory()
            .map_err(|error| error.code)?
            .is_some_and(|inventory| {
                selection::complete(&inventory) && inventory.generation == selection.generation
            })
        {
            return Err(ErrorCode::LaunchSelectionStale.into());
        }
        Ok(guard)
    }

    async fn account_view(&self) -> Result<LaunchAccountView, LaunchError> {
        self.0
            .accounts
            .as_ref()
            .map_err(|error| *error)?
            .launch_account_view()
            .await
            .map_err(Into::into)
    }

    fn memory_view(&self, value: InstanceMemorySettings) -> InstanceMemoryView {
        InstanceMemoryView {
            instance_max_mib: value.override_max_mib,
            global_max_mib: value.global_max_mib,
            effective_max_mib: value.effective_max_mib,
            bounds: self.0.settings.bounds(),
        }
    }

    fn sessions(&self) -> MutexGuard<'_, BTreeMap<String, GameSession>> {
        self.0
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn latest(&self, pack: &str, root: &DataRootRevision) -> Option<SessionSnapshot> {
        self.sessions()
            .get(pack)
            .map(GameSession::snapshot)
            .filter(|snapshot| &snapshot.data_root_revision == root)
    }

    fn update(&self, expected: &SessionSnapshot, change: impl FnOnce(&mut GameSession) -> bool) {
        let mut sessions = self.sessions();
        if let Some(session) = sessions.get_mut(&expected.pack_id)
            && session.snapshot().session_id == expected.session_id
            && change(session)
        {
            let _ = self.0.events.send(session.snapshot());
        }
    }

    fn transition(&self, expected: &SessionSnapshot, transition: SessionTransition) {
        self.update(expected, |session| session.transition(transition));
    }

    fn publish_diagnostics(&self, current: &SessionSnapshot) {
        let pack = &current.pack_id;
        let id = current.session_id.as_str();
        if let Some(available) = self.0.diagnostics.availability(pack, id) {
            self.update(current, |session| {
                session.update_diagnostics(DiagnosticsAvailability {
                    console_available: available.has_console,
                    console_truncated: available.truncated,
                    report_available: available.has_report,
                })
            });
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "holds one instance admission from preflight through final guarded spawn"
    )]
    async fn run(
        &self,
        guard: PackMutationGuard,
        selection: PlaySelector,
        session: &SessionSnapshot,
        preferences: preferences::EffectivePreferences,
        access: Option<SupplementAccess>,
    ) -> Result<(), LaunchError> {
        let verified = self
            .0
            .modpacks
            .verify_public_selection(&guard, selection.instance.generation)
            .await?;
        self.transition(session, SessionTransition::CheckingAccount);
        let accounts = self.0.accounts.as_ref().map_err(|error| *error)?;
        let account = accounts
            .acquire_launch_account(
                selection.account_selection_revision,
                self.0.cached_session_policy,
            )
            .await?;
        let supplement = if let Some(access) = &access {
            access
                .authorize_launch(&guard, &verified.release, &account)
                .await
        } else {
            None
        };
        self.transition(session, SessionTransition::Starting);
        let pack = session.pack_id.as_str();
        let id = session.session_id.as_str();
        let root = guard.root();
        let directory = root.join("instances").join(pack);
        let (baseline, boot) = tokio::task::spawn_blocking(move || {
            (CrashBaseline::capture(&directory), recovery::boot_id())
        })
        .await
        .map_err(|_| ErrorCode::Internal)?;
        let record = RecoveryRecord::intent(pack, id, boot);
        record
            .save(root)
            .map_err(|_| ErrorCode::LaunchRecoveryBlocked)?;
        let spawn =
            |token: &secrecy::SecretString,
             eligible: Option<&crate::access::catalog::VerifiedSupplement>| {
                ModpackService::reconcile_public_launch(
                    &guard,
                    selection.instance.generation,
                    &verified.release,
                    eligible,
                )?;
                let inputs = LaunchInput {
                    handoff: &verified.handoff,
                    metadata: &verified.metadata,
                    data_root: root,
                    instance: guard.pack(),
                    max_memory_mib: preferences.memory.effective_max_mib,
                    identity: LaunchIdentity {
                        player_name: account.username(),
                        uuid: account.uuid(),
                        minecraft_access_token: token,
                        client_id: Some(account.client_id()),
                        xuid: account.xuid(),
                    },
                    server: if account.connectivity() == LaunchConnectivity::Online {
                        verified.release.manifest().server_address.as_ref()
                    } else {
                        None
                    },
                };
                let command = build_command(inputs)?;
                let diagnostics = eligible.is_none().then(|| {
                    Sanitizer::new(
                        self.0.home.as_deref(),
                        &[token.expose_secret(), account.xuid().unwrap_or_default()],
                    )
                });
                process::spawn_verified(&command)
                    .map(|child| (child, diagnostics))
                    .map_err(|_| LaunchError::from(ErrorCode::LaunchSpawnFailed))
            };
        let started = self
            .0
            .catalog
            .with_known_eligibility(&verified.release, async {
                if let (Some(access), Some(supplement)) = (&access, &supplement)
                    && let Ok(result) = access
                        .catalog_access()
                        .with_supplement_game_credential(supplement, |token| {
                            spawn(token, Some(supplement))
                        })
                        .await
                {
                    return result;
                }
                accounts
                    .with_launch_credential(&account, |token| spawn(token, None))
                    .await
                    .map_err(LaunchError::from)?
            })
            .await
            .map_err(|issue| LaunchError::from(issue.code))
            .and_then(|result| result);

        let (child, sanitizer) = match started {
            Ok(started) => started,
            Err(error) => {
                recovery::clear(root, pack).map_err(|_| ErrorCode::LaunchRecoveryBlocked)?;
                return Err(error);
            }
        };
        if let Some(pid) = child.id()
            && let ProcessObservation::Present(identity) = recovery::observe(pid)
            && record.with_child(identity).save(root).is_err()
        {
            tracing::warn!("game child identity could not be saved");
        }

        Box::pin(self.monitor(
            session,
            guard,
            child,
            sanitizer.map(|sanitizer| (sanitizer, baseline)),
            preferences.window_behavior,
        ))
        .await;
        Ok(())
    }

    async fn monitor(
        &self,
        session: &SessionSnapshot,
        guard: PackMutationGuard,
        child: tokio::process::Child,
        diagnostics: Option<(Sanitizer, CrashBaseline)>,
        behavior: GameWindowBehavior,
    ) {
        let pack = session.pack_id.as_str();
        let id = session.session_id.as_str();
        let root = guard.root();
        self.transition(session, SessionTransition::Running);
        self.0.running.send_modify(|running| {
            running.insert(id.to_owned(), behavior);
        });
        let outcome = if let Some((sanitizer, baseline)) = diagnostics {
            let [stdout, stderr] = [StreamKind::Stdout, StreamKind::Stderr]
                .map(|kind| self.0.diagnostics.stream(pack, id, kind, sanitizer.clone()));
            let outcome = {
                let watcher = self.console_updates(session);
                tokio::pin!(watcher);
                let supervise = process::supervise_child(child, Some((stdout, stderr)));
                tokio::pin!(supervise);
                tokio::select! {
                    outcome = &mut supervise => outcome,
                    () = &mut watcher => supervise.await,
                }
            };
            if outcome != ChildOutcome::Normal
                && let Ok(Some(report)) =
                    tokio::task::spawn_blocking(move || baseline.select()?.read(&sanitizer)).await
            {
                self.0.diagnostics.set_report(pack, id, report);
            }
            outcome
        } else {
            // A public session with an eligible supplement can expose protected filenames.
            process::supervise_child(child, None).await
        };
        self.0.diagnostics.mark_terminal(pack, id);
        if outcome != ChildOutcome::Uncertain && recovery::clear(root, pack).is_err() {
            tracing::warn!("game launch recovery record could not be cleared");
        }
        drop(guard);
        self.transition(
            session,
            if outcome == ChildOutcome::Normal {
                SessionTransition::ExitedNormally
            } else {
                SessionTransition::Crashed
            },
        );
        self.publish_diagnostics(session);
        if let Some(diagnostics) = self.0.diagnostics.availability(pack, id) {
            self.notify_console(session, diagnostics.latest_sequence);
        }
        self.0.running.send_modify(|running| {
            running.remove(id);
        });
    }

    async fn console_updates(&self, session: &SessionSnapshot) {
        let Some(mut updates) = self
            .0
            .diagnostics
            .subscribe(&session.pack_id, session.session_id.as_str())
        else {
            return;
        };
        while updates.changed().await.is_some() {
            tokio::time::sleep(Duration::from_millis(100)).await;
            self.publish_diagnostics(session);
            self.notify_console(session, updates.latest());
        }
    }

    fn notify_console(&self, session: &SessionSnapshot, latest_sequence: u64) {
        let _ = self.0.console_events.send(ConsoleChanged {
            pack_id: session.pack_id.clone(),
            data_root_revision: session.data_root_revision.clone(),
            session_id: session.session_id.clone(),
            latest_sequence,
        });
    }
}

fn account_status(account: &Result<LaunchAccountView, LaunchError>) -> Result<(), LaunchError> {
    let account = account.as_ref().map_err(|error| *error)?;
    match account.state {
        Some(
            AccountSessionState::Checking
            | AccountSessionState::Ready
            | AccountSessionState::Unavailable,
        ) => Ok(()),
        Some(AccountSessionState::Offline) => Err(ErrorCode::NetworkUnavailable.into()),
        Some(AccountSessionState::RemovalPending) => Err(ErrorCode::AccountRemovalPending.into()),
        Some(AccountSessionState::ReauthenticationRequired) | None => {
            Err(ErrorCode::ReauthenticationRequired.into())
        }
    }
}
