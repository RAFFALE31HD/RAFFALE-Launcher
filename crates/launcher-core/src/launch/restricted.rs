//! Launch and supervise an installed restricted release under its owner's live decision.

use std::{
    collections::BTreeMap,
    sync::{MutexGuard, PoisonError},
};

use secrecy::ExposeSecret as _;
use tokio_util::sync::CancellationToken;

use crate::{
    access::{AccessScope, catalog::CatalogAccess},
    error::{AccessError, ErrorCode},
};

use super::{
    ConsolePage, CrashBaseline, DiagnosticsAvailability, GameSession, InstanceSelector,
    LaunchIdentity, LaunchInput, LaunchService, ProcessObservation, RecoveryRecord, ReportPage,
    Sanitizer, SessionId, SessionSnapshot, SessionTransition, StreamKind, build_command,
    process::{self, ChildOutcome},
    recovery,
};

pub(super) struct RestrictedSession {
    generation: u64,
    pub(super) session: GameSession,
}

impl LaunchService {
    #[expect(
        clippy::too_many_lines,
        reason = "holds the exact restricted release admission through guarded spawn"
    )]
    pub async fn start_restricted(
        &self,
        access: &CatalogAccess,
        scope: &AccessScope,
        selection: &InstanceSelector,
        cancel: &CancellationToken,
    ) -> Result<SessionSnapshot, AccessError> {
        let lease = self
            .0
            .settings
            .lease_data_root()
            .map_err(|error| error.code())?;
        if selection.data_root_revision.as_str() != lease.revision() {
            return Err(AccessError::ViewChanged);
        }
        let (guard, receipt) = self
            .0
            .modpacks
            .admit_restricted_launch(lease, access, scope, &selection.pack_id)
            .await?;
        if receipt.generation() != selection.generation {
            return Err(AccessError::ViewChanged);
        }
        let (handoff, metadata) = self
            .0
            .modpacks
            .verify_restricted_launch_game(&guard, &receipt)
            .await?;
        let authorized = access
            .revalidate_installed(scope, receipt.owner(), receipt.signed(), cancel)
            .await?;
        let key = recovery::restricted_key(guard.pack());
        let mut session = GameSession::new(selection);
        let identity = session.snapshot().session_id;
        let settings = self.0.settings.view();
        let directory = guard.root().join(guard.pack().as_str());
        let (boot, baseline) = tokio::task::spawn_blocking(move || {
            (recovery::boot_id(), CrashBaseline::capture(&directory))
        })
        .await
        .map_err(|_| ErrorCode::Internal)?;
        let record = RecoveryRecord::intent(&key, identity.as_str(), boot);
        let spawn = access.with_installed_game_credential(&authorized, |account, token| {
            if cancel.is_cancelled() {
                return Err(AccessError::ViewChanged);
            }
            let command = build_command(LaunchInput {
                handoff: &handoff,
                metadata: &metadata,
                data_root: guard.root(),
                instance: guard.pack(),
                max_memory_mib: settings.max_memory_mib,
                identity: LaunchIdentity {
                    player_name: account.username(),
                    uuid: account.uuid(),
                    minecraft_access_token: token,
                    client_id: Some(account.client_id()),
                    xuid: account.xuid(),
                },
                server: None,
            })
            .map_err(|error| error.code)?;
            record
                .save_restricted(guard.root())
                .map_err(|_| ErrorCode::LaunchRecoveryBlocked)?;
            if let Ok(child) = process::spawn_verified(&command) {
                let sanitizer = Sanitizer::new(
                    self.0.home.as_deref(),
                    &[token.expose_secret(), account.xuid().unwrap_or_default()],
                );
                Ok((child, sanitizer))
            } else {
                recovery::clear_restricted(guard.root(), &key)
                    .map_err(|_| ErrorCode::LaunchRecoveryBlocked)?;
                Err(ErrorCode::LaunchSpawnFailed.into())
            }
        });
        let (child, sanitizer) = self
            .0
            .catalog
            .with_unconflicted_restricted(scope, guard.lease(), &selection.pack_id, async {
                spawn.await?
            })
            .await?;
        if let Some(pid) = child.id()
            && let ProcessObservation::Present(identity) = recovery::observe(pid)
            && record
                .with_child(identity)
                .save_restricted(guard.root())
                .is_err()
        {
            tracing::warn!("restricted game child identity could not be saved");
        }
        session.transition(SessionTransition::CheckingAccount);
        session.transition(SessionTransition::Starting);
        session.transition(SessionTransition::Running);
        let result = session.snapshot();
        self.restricted_sessions().insert(
            key.clone(),
            RestrictedSession {
                generation: selection.generation,
                session,
            },
        );
        self.0.restricted_diagnostics.begin(&key, identity.as_str());
        self.0.running.send_modify(|running| {
            running.insert(identity.as_str().to_owned(), settings.game_window_behavior);
        });
        let service = self.clone();
        let access = access.clone();
        let scope = scope.clone();
        tokio::spawn(async move {
            service
                .monitor_restricted(
                    guard,
                    key,
                    identity,
                    child,
                    (sanitizer, baseline),
                    (access, scope),
                )
                .await;
        });
        Ok(result)
    }

    async fn monitor_restricted(
        &self,
        guard: crate::install::coordination::PackMutationGuard,
        key: String,
        identity: SessionId,
        child: tokio::process::Child,
        (sanitizer, baseline): (Sanitizer, CrashBaseline),
        (access, scope): (CatalogAccess, AccessScope),
    ) {
        let id = identity.as_str();
        let [stdout, stderr] = [StreamKind::Stdout, StreamKind::Stderr].map(|kind| {
            self.0
                .restricted_diagnostics
                .stream(&key, id, kind, sanitizer.clone())
        });
        let outcome = process::supervise_child(child, Some((stdout, stderr))).await;
        self.0.restricted_diagnostics.mark_terminal(&key, id);
        if outcome != ChildOutcome::Normal
            && let Ok(Some(report)) =
                tokio::task::spawn_blocking(move || baseline.select()?.read(&sanitizer)).await
        {
            self.0.restricted_diagnostics.set_report(&key, id, report);
        }
        if outcome != ChildOutcome::Uncertain
            && recovery::clear_restricted(guard.root(), &key).is_err()
        {
            tracing::warn!("restricted game recovery record could not be cleared");
        }
        {
            let mut sessions = self.restricted_sessions();
            if let Some(session) = sessions.get_mut(&key).map(|entry| &mut entry.session)
                && session.snapshot().session_id == identity
            {
                let transition = if outcome == ChildOutcome::Normal {
                    SessionTransition::ExitedNormally
                } else {
                    SessionTransition::Crashed
                };
                session.transition(transition);
                if let Some(available) = self.0.restricted_diagnostics.availability(&key, id) {
                    session.update_diagnostics(DiagnosticsAvailability {
                        console_available: available.has_console,
                        console_truncated: available.truncated,
                        report_available: available.has_report,
                    });
                }
            }
        }
        self.0.running.send_modify(|running| {
            running.remove(identity.as_str());
        });
        let _ = self
            .0
            .catalog
            .with_restricted_owner(&access, &scope, guard.lease(), || {
                let _ = self.0.restricted_events.send(scope.selection_revision());
            })
            .await;
    }

    pub async fn restricted_session(
        &self,
        access: &CatalogAccess,
        scope: &AccessScope,
        selection: &InstanceSelector,
    ) -> Result<Option<SessionSnapshot>, AccessError> {
        let lease = self
            .0
            .settings
            .lease_data_root()
            .map_err(|error| error.code())?;
        if lease.revision() != selection.data_root_revision.as_str() {
            return Err(AccessError::ViewChanged);
        }
        let pack_id = &selection.pack_id;
        let Some(receipt) = self
            .0
            .modpacks
            .read_restricted_installation(&lease, access, scope, pack_id)
            .await?
        else {
            return Ok(None);
        };
        if receipt.generation() != selection.generation {
            return Err(AccessError::ViewChanged);
        }
        self.0
            .catalog
            .with_restricted_owner(access, scope, &lease, || {
                let instance = crate::install::archive::RelativePath::new(&format!(
                    "restricted-instances/{}/{pack_id}",
                    receipt.owner()
                ))
                .map_err(|_| AccessError::ViewChanged)?;
                Ok(self
                    .restricted_sessions()
                    .get(&recovery::restricted_key(&instance))
                    .filter(|entry| entry.generation == selection.generation)
                    .map(|entry| entry.session.snapshot())
                    .filter(|snapshot| snapshot.data_root_revision == selection.data_root_revision))
            })
            .await?
    }

    pub async fn restricted_console(
        &self,
        access: &CatalogAccess,
        scope: &AccessScope,
        selection: &InstanceSelector,
        session: &SessionId,
        after: Option<u64>,
    ) -> Result<ConsolePage, AccessError> {
        self.restricted_diagnostic(
            access,
            scope,
            selection,
            session,
            &CancellationToken::new(),
            |key| {
                self.0
                    .restricted_diagnostics
                    .console(key, session.as_str(), after)
            },
        )
        .await
    }

    /// Provide only the owner's worlds directory for local recovery after access is lost.
    pub async fn with_restricted_worlds_path<T>(
        &self,
        access: &CatalogAccess,
        scope: &AccessScope,
        selection: &InstanceSelector,
        open: impl FnOnce(&std::path::Path) -> T,
    ) -> Result<T, AccessError> {
        use crate::install::{archive::RelativePath, storage::Storage};

        let lease = self
            .0
            .settings
            .lease_data_root()
            .map_err(|error| error.code())?;
        if lease.revision() != selection.data_root_revision.as_str() {
            return Err(AccessError::ViewChanged);
        }
        let pack_id = &selection.pack_id;
        let receipt = self
            .0
            .modpacks
            .read_restricted_recovery(&lease, access, scope, pack_id)
            .await?
            .ok_or(AccessError::ResourceUnavailable)?;
        if receipt.generation() != selection.generation {
            return Err(AccessError::ViewChanged);
        }
        self.0
            .catalog
            .with_restricted_owner(access, scope, &lease, || {
                let storage =
                    Storage::new(lease.path()).map_err(|_| ErrorCode::InstallDataUnavailable)?;
                let saves = RelativePath::new(&format!(
                    "restricted-instances/{}/{pack_id}/saves",
                    receipt.owner()
                ))
                .map_err(|_| ErrorCode::InstallMetadataInvalid)?;
                let path = storage
                    .directory(&saves)
                    .map_err(|_| AccessError::ResourceUnavailable)?;
                if !path.is_dir() {
                    return Err(AccessError::ResourceUnavailable);
                }
                Ok(open(&path))
            })
            .await?
    }

    pub async fn restricted_report(
        &self,
        access: &CatalogAccess,
        scope: &AccessScope,
        selection: &InstanceSelector,
        session: &SessionId,
        cursor: Option<u32>,
    ) -> Result<ReportPage, AccessError> {
        self.restricted_diagnostic(
            access,
            scope,
            selection,
            session,
            &CancellationToken::new(),
            |key| {
                self.0
                    .restricted_diagnostics
                    .report(key, session.as_str(), cursor)
            },
        )
        .await
    }

    async fn restricted_diagnostic<T>(
        &self,
        access: &CatalogAccess,
        scope: &AccessScope,
        selection: &InstanceSelector,
        session_id: &SessionId,
        cancel: &CancellationToken,
        read: impl FnOnce(&str) -> Option<T>,
    ) -> Result<T, AccessError> {
        let lease = self
            .0
            .settings
            .lease_data_root()
            .map_err(|error| error.code())?;
        if lease.revision() != selection.data_root_revision.as_str() {
            return Err(AccessError::ViewChanged);
        }
        let receipt = self
            .0
            .modpacks
            .read_restricted_installation(&lease, access, scope, &selection.pack_id)
            .await?
            .ok_or(AccessError::ResourceUnavailable)?;
        if receipt.generation() != selection.generation {
            return Err(AccessError::ViewChanged);
        }
        let instance = crate::install::archive::RelativePath::new(&format!(
            "restricted-instances/{}/{}",
            receipt.owner(),
            selection.pack_id
        ))
        .map_err(|_| AccessError::ViewChanged)?;
        let key = recovery::restricted_key(&instance);
        let authorization = access
            .revalidate_installed(scope, receipt.owner(), receipt.signed(), cancel)
            .await?;
        let read = access.with_installed_authorization(&authorization, || {
            let sessions = self.restricted_sessions();
            let valid = sessions
                .get(&key)
                .filter(|entry| entry.generation == selection.generation)
                .map(|entry| entry.session.snapshot())
                .is_some_and(|snapshot| {
                    &snapshot.session_id == session_id
                        && snapshot.data_root_revision == selection.data_root_revision
                });
            if !valid {
                return Err(AccessError::ViewChanged);
            }
            read(&key).ok_or_else(|| ErrorCode::LaunchDiagnosticUnavailable.into())
        });
        self.0
            .catalog
            .with_unconflicted_restricted(scope, &lease, &selection.pack_id, async { read.await? })
            .await
    }

    pub(super) fn restricted_sessions(
        &self,
    ) -> MutexGuard<'_, BTreeMap<String, RestrictedSession>> {
        self.0
            .restricted_sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
