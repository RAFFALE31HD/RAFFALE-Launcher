//! IPC command adapters. Each command only converts arguments, calls the core and maps errors
//! (constitution, Principle I). Every command must be listed in `build.rs` and granted in
//! `capabilities/main.json`.

// Tauri injects command arguments by value.
#![allow(clippy::needless_pass_by_value)]

use std::path::Path;

use launcher_core::access::desktop::{RestrictedCatalog, RestrictedDesktop};
use launcher_core::data_dir::mover::DataDirRecovered;
use launcher_core::data_dir::preflight::DataDirCandidate;
use launcher_core::error::{AccessError, CoreError, IpcError};
use launcher_core::ipc_types::AppInfo;
use launcher_core::settings::service::SettingsView;
use launcher_core::social_links::SocialLinkView;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::state::AppState;
use crate::window;

/// Error returned to the UI: the stable `{ code, params }` shape from contracts/ipc.md.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct CommandError(IpcError);

impl From<CoreError> for CommandError {
    fn from(err: CoreError) -> Self {
        // English, structured, without secrets; the home directory is redacted by the writer.
        tracing::warn!(code = %err.code(), error = %err, "command failed");
        Self(err.to_ipc())
    }
}

pub type CommandResult<T> = Result<T, CommandError>;

impl From<AccessError> for CommandError {
    fn from(error: AccessError) -> Self {
        Self::from(error.code())
    }
}

const EVENT_PROGRESS: &str = "data-dir-move-progress";
const EVENT_RECOVERED: &str = "data-dir-recovered";

/// The UI rendered its first frame: show the window (research R14).
#[tauri::command]
pub fn app_ready<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) {
    window::reveal(&app, "ui_ready");
    // The UI listens before calling `app_ready`, so the startup recovery notice is not lost.
    let pending = state
        .pending_recovery
        .lock()
        .ok()
        .and_then(|mut p| p.take());
    if let Some(outcome) = pending
        && let Err(err) = app.emit(EVENT_RECOVERED, DataDirRecovered { outcome })
    {
        tracing::warn!(error = %err, "could not emit the recovery event");
    }
}

#[tauri::command]
pub fn app_info() -> AppInfo {
    AppInfo::new(env!("CARGO_PKG_VERSION"))
}

#[tauri::command]
pub fn social_links_list(state: State<'_, AppState>) -> Vec<SocialLinkView> {
    state.social_links.views()
}

/// Open a social link in the system browser. The UI sends only the id; the core resolves and
/// re-checks the URL against the allowlist (FR-007, FR-008, research R11).
#[tauri::command]
pub fn social_link_open<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<()> {
    let url = state.social_links.resolve_url(&id)?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|err| CoreError::BrowserOpenFailed {
            url: url.to_string(),
            reason: err.to_string(),
        })?;
    tracing::info!(id, "social link opened in the system browser");
    Ok(())
}

#[tauri::command]
pub fn settings_get(state: State<'_, AppState>) -> SettingsView {
    state.settings.view()
}

#[tauri::command]
pub fn settings_set_max_memory(
    state: State<'_, AppState>,
    mib: u32,
) -> CommandResult<SettingsView> {
    Ok(state.settings.set_max_memory(mib)?)
}

/// Native folder picker, then the core's checks for the current state (move or adoption). Async: blocking dialogs must not run on the main thread.
/// No custom title: it would be player-facing text outside the UI catalog (Principle IX).
#[tauri::command]
pub async fn data_dir_pick<R: Runtime>(
    app: AppHandle<R>,
) -> CommandResult<Option<DataDirCandidate>> {
    let mut dialog = app.dialog().file();
    if let Some(main) = app.get_webview_window(window::MAIN) {
        dialog = dialog.set_parent(&main);
    }
    let Some(picked) = dialog.blocking_pick_folder() else {
        return Ok(None);
    };
    let path = picked
        .into_path()
        .map_err(|err| CoreError::DataDirNotWritable {
            reason: err.to_string(),
        })?;
    Ok(Some(app.state::<AppState>().settings.candidate_for(&path)?))
}

/// Move the data directory on a blocking worker, streaming progress events (FR-012).
#[tauri::command]
pub async fn data_dir_move<R: Runtime>(
    app: AppHandle<R>,
    to: String,
) -> CommandResult<SettingsView> {
    let worker = app.clone();
    let joined = tauri::async_runtime::spawn_blocking(move || {
        let emitter = worker.clone();
        worker
            .state::<AppState>()
            .settings
            .move_data_dir(Path::new(&to), &mut |progress| {
                let _ = emitter.emit(EVENT_PROGRESS, progress);
            })
    })
    .await
    .map_err(|err| CoreError::DataDirMoveFailed {
        reason: err.to_string(),
    })?;
    Ok(joined?)
}

#[tauri::command]
pub fn data_dir_adopt(
    state: State<'_, AppState>,
    to: Option<String>,
) -> CommandResult<SettingsView> {
    Ok(state
        .settings
        .adopt_data_dir(to.as_deref().map(Path::new))?)
}

/// Open the folder holding the diagnostic logs in the system file manager (FR-019).
#[tauri::command]
pub fn logs_open_folder<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
) -> CommandResult<()> {
    let dir = state.log.dir().unwrap_or_else(|| state.settings.logs_dir());
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|err| CoreError::LogsFolderOpenFailed {
            reason: err.to_string(),
        })?;
    Ok(())
}

use launcher_core::accounts::{
    AccountEvent, AccountService, endpoints::is_browser_authorization_url,
};
use launcher_core::error::ErrorCode;
use launcher_core::ipc_types::{AccountsView, CurrentAttemptView};

impl From<ErrorCode> for CommandError {
    fn from(code: ErrorCode) -> Self {
        Self::from(CoreError::Account(code))
    }
}

fn account_service(state: &AppState) -> CommandResult<&AccountService> {
    state
        .accounts
        .as_ref()
        .map_err(|code| CommandError::from(*code))
}

pub fn start_account_service<R: Runtime>(app: AppHandle<R>, service: AccountService) {
    let mut events = service.subscribe();
    let event_service = service.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(AccountEvent::Attempt(payload)) => {
                    let _ = app.emit_to(window::MAIN, "accounts-attempt-changed", payload);
                }
                Ok(AccountEvent::Progress(payload)) => {
                    let _ = app.emit_to(window::MAIN, "accounts-operation-progress", payload);
                }
                Ok(AccountEvent::Changed) => {
                    let _ = app.emit_to(window::MAIN, "accounts-changed", ());
                }
                Err(_) if !events.is_closed() => {
                    let _ = app.emit_to(window::MAIN, "accounts-changed", ());
                    if let Ok(progress) = event_service.attempt(None) {
                        use launcher_core::ipc_types::{AttemptProgress, AttemptSummary};
                        let summary = progress.attempt.map(|a| AttemptSummary {
                            id: a.id,
                            phase: a.phase,
                        });
                        let _ = app.emit_to(
                            window::MAIN,
                            "accounts-attempt-changed",
                            AttemptProgress {
                                revision: progress.revision,
                                attempt: summary,
                            },
                        );
                    }
                }
                Err(_) => break,
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        if let Err(error) = service.start().await {
            tracing::warn!(code=%error,"account reconciliation deferred");
        }
    });
}

#[tauri::command]
pub fn accounts_list(state: State<'_, AppState>) -> CommandResult<AccountsView> {
    Ok(account_service(&state)?.list()?)
}

fn callback_copy() -> Result<String, ErrorCode> {
    let strings: serde_json::Value =
        serde_json::from_str(include_str!("../../ui/src/i18n/fr.json"))
            .map_err(|_| ErrorCode::Internal)?;
    strings
        .pointer("/accounts/callback")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or(ErrorCode::Internal)
}

#[tauri::command]
pub async fn accounts_add<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    target_uuid: Option<String>,
) -> CommandResult<CurrentAttemptView> {
    let completion = callback_copy()?;
    Ok(account_service(&state)?
        .add(
            target_uuid.as_deref(),
            move |url| {
                is_browser_authorization_url(url)
                    && app.opener().open_url(url.as_str(), None::<&str>).is_ok()
            },
            completion,
        )
        .await?)
}

#[tauri::command]
pub fn accounts_attempt(
    state: State<'_, AppState>,
    id: Option<String>,
) -> CommandResult<CurrentAttemptView> {
    Ok(account_service(&state)?.attempt(id.as_deref())?)
}

#[tauri::command]
pub async fn accounts_use_device_code(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<CurrentAttemptView> {
    Ok(account_service(&state)?.use_device_code(&id).await?)
}

#[tauri::command]
pub async fn accounts_cancel(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<CurrentAttemptView> {
    Ok(account_service(&state)?.cancel(&id).await?)
}

#[tauri::command]
pub async fn accounts_avatar(
    state: State<'_, AppState>,
    uuid: String,
) -> CommandResult<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(
        account_service(&state)?.avatar(&uuid).await?,
    ))
}

#[tauri::command]
pub async fn accounts_select(
    state: State<'_, AppState>,
    uuid: String,
) -> CommandResult<AccountsView> {
    Ok(account_service(&state)?.select(&uuid).await?)
}

#[tauri::command]
pub async fn accounts_remove(
    state: State<'_, AppState>,
    uuid: String,
) -> CommandResult<AccountsView> {
    Ok(account_service(&state)?.remove(&uuid).await?)
}

#[tauri::command]
pub async fn accounts_retry(
    state: State<'_, AppState>,
    uuid: String,
) -> CommandResult<AccountsView> {
    Ok(account_service(&state)?.retry(&uuid).await?)
}

impl From<launcher_core::error::CatalogIssue> for CommandError {
    fn from(issue: launcher_core::error::CatalogIssue) -> Self {
        tracing::warn!(code = %issue.code, "catalog command failed");
        Self(issue.to_ipc())
    }
}

pub fn start_catalog_events<R: Runtime>(
    app: AppHandle<R>,
    catalog: &launcher_core::catalog::CatalogService,
    settings: &launcher_core::settings::service::SettingsService,
) {
    use launcher_core::catalog::CatalogEvent;
    let mut changes = settings.subscribe_data_root();
    let root_app = app.clone();
    tauri::async_runtime::spawn(async move {
        while changes.changed().await.is_ok() {
            let app = root_app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app.state::<AppState>();
                state
                    .catalog
                    .observe_data_root(|| state.settings.available_data_dir())
                    .await;
            });
        }
    });
    let mut events = catalog.subscribe();
    let catalog = catalog.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(CatalogEvent::Changed(change)) => {
                    let _ = app.emit_to(window::MAIN, "catalog-changed", change);
                }
                Ok(CatalogEvent::Progress(progress)) => {
                    let _ = app.emit_to(window::MAIN, "catalog-progress", progress);
                }
                Err(_) if events.is_closed() => break,
                Err(_) => {
                    let snapshot_revision = catalog.get().await.snapshot_revision;
                    let _ = app.emit_to(
                        window::MAIN,
                        "catalog-changed",
                        launcher_core::ipc_types::CatalogChanged { snapshot_revision },
                    );
                }
            }
        }
    });
}

#[tauri::command]
pub async fn catalog_get(
    state: State<'_, AppState>,
) -> CommandResult<launcher_core::ipc_types::CatalogView> {
    Ok(state.catalog.get().await)
}

#[tauri::command]
pub async fn catalog_refresh(
    state: State<'_, AppState>,
) -> CommandResult<launcher_core::ipc_types::CatalogView> {
    Ok(state.catalog.refresh().await)
}

#[tauri::command]
pub async fn catalog_cover(
    state: State<'_, AppState>,
    pack_id: String,
    publication_revision: u64,
) -> CommandResult<tauri::ipc::Response> {
    let bytes = state.catalog.cover(&pack_id, publication_revision).await?;
    Ok(tauri::ipc::Response::new(bytes))
}

fn restricted(state: &AppState) -> CommandResult<&RestrictedDesktop> {
    state
        .restricted
        .as_ref()
        .ok_or_else(|| AccessError::ResourceUnavailable.into())
}

async fn restricted_catalog(
    state: &AppState,
    refresh: bool,
) -> CommandResult<Option<RestrictedCatalog>> {
    let Some(service) = &state.restricted else {
        return Ok(None);
    };
    Ok(service
        .catalog(
            &state.catalog,
            modpacks(state)?,
            &modpack_lease(state)?,
            refresh,
        )
        .await?)
}

#[tauri::command]
pub async fn restricted_catalog_get(
    state: State<'_, AppState>,
) -> CommandResult<Option<RestrictedCatalog>> {
    restricted_catalog(&state, false).await
}

#[tauri::command]
pub async fn restricted_catalog_refresh(
    state: State<'_, AppState>,
) -> CommandResult<Option<RestrictedCatalog>> {
    restricted_catalog(&state, true).await
}

#[tauri::command]
pub async fn restricted_catalog_cover(
    state: State<'_, AppState>,
    selection_revision: u64,
    pack_id: String,
    revision: u64,
) -> CommandResult<tauri::ipc::Response> {
    let service = restricted(&state)?;
    let scope = service.scope(&state.catalog, selection_revision).await?;
    let bytes = service
        .cover(&state.catalog, &scope, &pack_id, revision)
        .await?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn restricted_install(
    state: State<'_, AppState>,
    selection_revision: u64,
    pack_id: String,
    revision: u64,
    compatibility: Option<CompatibilityMode>,
) -> CommandResult<()> {
    let service = restricted(&state)?;
    let scope = service.scope(&state.catalog, selection_revision).await?;
    Ok(service
        .install(
            &state.catalog,
            modpacks(&state)?,
            &scope,
            modpack_lease(&state)?,
            (&pack_id, revision),
            compatibility.unwrap_or_default(),
        )
        .await?)
}

#[tauri::command]
pub async fn restricted_play(
    state: State<'_, AppState>,
    selection_revision: u64,
    instance: InstanceSelector,
) -> CommandResult<SessionSnapshot> {
    let service = restricted(&state)?;
    let scope = service.scope(&state.catalog, selection_revision).await?;
    Ok(service
        .play(launch_service(&state)?, &scope, &instance)
        .await?)
}

#[tauri::command]
pub async fn restricted_game_get(
    state: State<'_, AppState>,
    selection_revision: u64,
    instance: InstanceSelector,
) -> CommandResult<Option<SessionSnapshot>> {
    let service = restricted(&state)?;
    let scope = service.scope(&state.catalog, selection_revision).await?;
    Ok(launch_service(&state)?
        .restricted_session(&service.access, &scope, &instance)
        .await?)
}

#[tauri::command]
pub async fn restricted_game_console(
    state: State<'_, AppState>,
    selection_revision: u64,
    instance: InstanceSelector,
    session_id: SessionId,
    after: Option<u64>,
) -> CommandResult<ConsolePage> {
    let service = restricted(&state)?;
    let scope = service.scope(&state.catalog, selection_revision).await?;
    Ok(launch_service(&state)?
        .restricted_console(&service.access, &scope, &instance, &session_id, after)
        .await?)
}

#[tauri::command]
pub async fn restricted_game_report(
    state: State<'_, AppState>,
    selection_revision: u64,
    instance: InstanceSelector,
    session_id: SessionId,
    cursor: Option<u32>,
) -> CommandResult<ReportPage> {
    let service = restricted(&state)?;
    let scope = service.scope(&state.catalog, selection_revision).await?;
    Ok(launch_service(&state)?
        .restricted_report(&service.access, &scope, &instance, &session_id, cursor)
        .await?)
}

#[tauri::command]
pub async fn restricted_worlds<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    selection_revision: u64,
    instance: InstanceSelector,
) -> CommandResult<()> {
    let service = restricted(&state)?;
    let scope = service.scope(&state.catalog, selection_revision).await?;
    launch_service(&state)?
        .with_restricted_worlds_path(&service.access, &scope, &instance, |path| {
            app.opener()
                .open_path(path.to_string_lossy(), None::<&str>)
                .map_err(|_| CommandError::from(AccessError::ResourceUnavailable))
        })
        .await?
}

#[tauri::command]
pub async fn catalog_pack_options(
    state: State<'_, AppState>,
    pack_id: String,
    publication_revision: u64,
) -> CommandResult<launcher_core::ipc_types::PackOptionsView> {
    Ok(state
        .catalog
        .options(&pack_id, publication_revision)
        .await?)
}

#[tauri::command]
pub async fn catalog_set_optional(
    state: State<'_, AppState>,
    pack_id: String,
    publication_revision: u64,
    item_id: String,
    enabled: bool,
) -> CommandResult<launcher_core::ipc_types::PackOptionsView> {
    Ok(state
        .catalog
        .set_optional(&pack_id, publication_revision, &item_id, enabled)
        .await?)
}

use launcher_core::install::{
    archive::RelativePath,
    error::InstallFailure,
    platform::CompatibilityMode,
    progress::{InstallProgress, InstallState, InstallView},
    service::{InstallationService, settings_error},
};

impl From<InstallFailure> for CommandError {
    fn from(error: InstallFailure) -> Self {
        tracing::warn!(code = %error.code, "installation command failed");
        Self(error.to_ipc())
    }
}

fn installer(state: &AppState) -> CommandResult<&InstallationService> {
    state
        .installation
        .as_ref()
        .map_err(|error| CommandError(error.clone()))
}

fn install_id(id: &str) -> CommandResult<RelativePath> {
    RelativePath::new(id).map_err(|_| {
        InstallFailure::from(launcher_core::error::ErrorCode::InstallTargetUnavailable).into()
    })
}

pub fn start_installation_events<R: Runtime>(app: AppHandle<R>, installer: &InstallationService) {
    let mut events = installer.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(progress) => {
                    let event = if matches!(
                        progress.state,
                        InstallState::Running | InstallState::Cancelling
                    ) {
                        "game-install-progress"
                    } else {
                        "game-install-changed"
                    };
                    let _ = app.emit_to(window::MAIN, event, progress);
                }
                Err(_) if events.is_closed() => break,
                Err(_) => {}
            }
        }
    });
}

#[tauri::command]
pub fn game_install_get(state: State<'_, AppState>, pack_id: &str) -> CommandResult<InstallView> {
    let root = state
        .settings
        .lease_data_root()
        .map_err(|error| settings_error(&error))?;
    Ok(installer(&state)?.get(root.path(), &install_id(pack_id)?)?)
}

#[tauri::command]
pub async fn game_install_start(
    state: State<'_, AppState>,
    pack_id: String,
    pack_version: String,
    publication_revision: u64,
    compatibility_mode: Option<CompatibilityMode>,
) -> CommandResult<InstallProgress> {
    Ok(installer(&state)?
        .prepare_pack(
            &state.settings,
            &state.catalog,
            &pack_id,
            &pack_version,
            publication_revision,
            compatibility_mode.unwrap_or_default(),
        )
        .await?)
}

// Resume and repair both start a background job on the Tokio runtime.
#[tauri::command(async)]
pub fn game_install_resume(
    state: State<'_, AppState>,
    pack_id: &str,
) -> CommandResult<InstallProgress> {
    let lease = state
        .settings
        .lease_data_root()
        .map_err(|error| settings_error(&error))?;
    Ok(installer(&state)?.resume(lease, &install_id(pack_id)?)?)
}

#[tauri::command(async)]
pub fn game_install_repair(
    state: State<'_, AppState>,
    pack_id: &str,
) -> CommandResult<InstallProgress> {
    let lease = state
        .settings
        .lease_data_root()
        .map_err(|error| settings_error(&error))?;
    Ok(installer(&state)?.repair(lease, &install_id(pack_id)?)?)
}

#[tauri::command]
pub fn game_install_cancel(
    state: State<'_, AppState>,
    operation_id: u32,
) -> CommandResult<InstallProgress> {
    Ok(installer(&state)?.cancel(operation_id)?)
}

use launcher_core::{
    modpacks::{
        error::ModpackError,
        progress::{
            ModpackInstanceOptions, ModpackInstances, ModpackOperationState, ModpackPhase,
            ModpackProgress, ModpackRetainedFolder,
        },
        service::ModpackService,
    },
    settings::service::DataRootLease,
};

impl From<ModpackError> for CommandError {
    fn from(error: ModpackError) -> Self {
        tracing::warn!(code = %error.code, "modpack command failed");
        Self(error.to_ipc())
    }
}

fn modpacks(state: &AppState) -> CommandResult<&ModpackService> {
    state
        .modpacks
        .as_ref()
        .map_err(|error| CommandError(error.clone()))
}

fn modpack_lease(state: &AppState) -> CommandResult<DataRootLease> {
    Ok(state
        .settings
        .lease_data_root()
        .map_err(|error| settings_error(&error))?)
}

async fn active_supplement(
    state: &AppState,
    lease: &DataRootLease,
) -> Option<launcher_core::modpacks::service::SupplementAccess> {
    state
        .restricted
        .as_ref()?
        .active_supplement_context(&state.catalog, lease)
        .await
}

pub fn start_modpack_events<R: Runtime>(app: AppHandle<R>, modpacks: &ModpackService) {
    let mut events = modpacks.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(progress) => emit_modpack_progress(&app, progress),
                Err(_) if events.is_closed() => break,
                Err(_) => {}
            }
        }
    });
}

pub(crate) fn emit_modpack_progress<R: Runtime>(app: &AppHandle<R>, progress: ModpackProgress) {
    let _ = app.emit_to(window::MAIN, "modpack-operation-progress", &progress);
    let instance_changed = !progress.state.active()
        || progress.state == ModpackOperationState::AwaitingConfirmation
        || (progress.state == ModpackOperationState::Running
            && progress.phase == ModpackPhase::PreparingGame);
    if instance_changed {
        let _ = app.emit_to(window::MAIN, "modpack-instance-changed", progress);
    }
}

#[tauri::command]
pub async fn modpack_instances_get(state: State<'_, AppState>) -> CommandResult<ModpackInstances> {
    let root = modpack_lease(&state)?;
    Ok(modpacks(&state)?.instances(root.path()).await?)
}

#[tauri::command]
pub async fn modpack_install(
    state: State<'_, AppState>,
    pack_id: String,
    pack_version: String,
    publication_revision: u64,
    compatibility_mode: Option<CompatibilityMode>,
) -> CommandResult<ModpackProgress> {
    let service = modpacks(&state)?;
    let lease = modpack_lease(&state)?;
    let mode = compatibility_mode.unwrap_or_default();
    Ok(
        if let Some(access) = active_supplement(&state, &lease).await {
            service
                .install_with_supplement(
                    lease,
                    &pack_id,
                    &pack_version,
                    publication_revision,
                    mode,
                    access,
                )
                .await?
        } else {
            service
                .install(lease, &pack_id, &pack_version, publication_revision, mode)
                .await?
        },
    )
}

#[tauri::command]
pub async fn modpack_update(
    state: State<'_, AppState>,
    pack_id: String,
    pack_version: String,
    publication_revision: u64,
    compatibility_mode: Option<CompatibilityMode>,
) -> CommandResult<ModpackProgress> {
    let service = modpacks(&state)?;
    let lease = modpack_lease(&state)?;
    let mode = compatibility_mode.unwrap_or_default();
    Ok(
        if let Some(access) = active_supplement(&state, &lease).await {
            service
                .update_with_supplement(
                    lease,
                    &pack_id,
                    &pack_version,
                    publication_revision,
                    mode,
                    access,
                )
                .await?
        } else {
            service
                .update(lease, &pack_id, &pack_version, publication_revision, mode)
                .await?
        },
    )
}

#[tauri::command]
pub fn modpack_confirm_overwrite(
    state: State<'_, AppState>,
    operation_id: u32,
    confirmation_id: u32,
    accept: bool,
) -> CommandResult<ModpackProgress> {
    Ok(modpacks(&state)?.confirm(operation_id, confirmation_id, accept)?)
}

#[tauri::command]
pub async fn modpack_resume(
    state: State<'_, AppState>,
    pack_id: String,
) -> CommandResult<ModpackProgress> {
    let service = modpacks(&state)?;
    let lease = modpack_lease(&state)?;
    Ok(
        if let Some(access) = active_supplement(&state, &lease).await {
            service
                .resume_with_supplement(lease, &pack_id, access)
                .await?
        } else {
            service.resume(lease, &pack_id).await?
        },
    )
}

#[tauri::command]
pub async fn modpack_repair(
    state: State<'_, AppState>,
    pack_id: String,
) -> CommandResult<ModpackProgress> {
    let service = modpacks(&state)?;
    let lease = modpack_lease(&state)?;
    Ok(
        if let Some(access) = active_supplement(&state, &lease).await {
            service
                .repair_with_supplement(lease, &pack_id, access)
                .await?
        } else {
            service.repair(lease, &pack_id).await?
        },
    )
}

#[tauri::command]
pub fn modpack_cancel(
    state: State<'_, AppState>,
    operation_id: u32,
) -> CommandResult<ModpackProgress> {
    Ok(modpacks(&state)?.cancel(operation_id)?)
}

#[tauri::command]
pub async fn modpack_instance_options(
    state: State<'_, AppState>,
    pack_id: String,
) -> CommandResult<ModpackInstanceOptions> {
    let root = modpack_lease(&state)?;
    Ok(modpacks(&state)?.options(root.path(), &pack_id).await?)
}

#[tauri::command]
pub async fn restricted_instance_options(
    state: State<'_, AppState>,
    selection_revision: u64,
    pack_id: String,
) -> CommandResult<ModpackInstanceOptions> {
    let restricted = restricted(&state)?;
    let lease = modpack_lease(&state)?;
    let scope = restricted.scope(&state.catalog, selection_revision).await?;
    let access = restricted.supplement_context(scope, &lease);
    Ok(modpacks(&state)?
        .supplement_options(&lease, &pack_id, &access)
        .await?)
}

#[tauri::command]
pub async fn restricted_set_optional(
    state: State<'_, AppState>,
    selection_revision: u64,
    pack_id: String,
    generation: u64,
    option_id: String,
    enabled: bool,
) -> CommandResult<()> {
    let restricted = restricted(&state)?;
    let lease = modpack_lease(&state)?;
    let scope = restricted.scope(&state.catalog, selection_revision).await?;
    let access = restricted.supplement_context(scope, &lease);
    Ok(modpacks(&state)?
        .set_supplement_optional(lease, &pack_id, generation, &option_id, enabled, access)
        .await?)
}

#[tauri::command]
pub async fn modpack_set_optional(
    state: State<'_, AppState>,
    pack_id: String,
    generation: u64,
    option_id: String,
    enabled: bool,
) -> CommandResult<ModpackProgress> {
    Ok(modpacks(&state)?
        .set_optional(
            modpack_lease(&state)?,
            &pack_id,
            generation,
            &option_id,
            enabled,
        )
        .await?)
}

#[tauri::command]
pub fn modpack_open_folder<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    pack_id: Option<String>,
    retained_id: Option<String>,
) -> CommandResult<()> {
    let root = modpack_lease(&state)?;
    let folder =
        modpacks(&state)?.open_folder(root.path(), pack_id.as_deref(), retained_id.as_deref())?;
    let unavailable = || ModpackError::from(ErrorCode::InstallDataUnavailable);
    let folder = folder.to_str().ok_or_else(unavailable)?;
    app.opener()
        .open_path(folder, None::<&str>)
        .map_err(|_| unavailable())?;
    Ok(())
}

#[tauri::command]
pub async fn modpack_delete(
    state: State<'_, AppState>,
    pack_id: String,
    expected_generation: u64,
) -> CommandResult<ModpackRetainedFolder> {
    Ok(modpacks(&state)?
        .remove(modpack_lease(&state)?, &pack_id, expected_generation)
        .await?)
}

use launcher_core::{
    launch::{
        console::ConsolePage,
        crash::ReportPage,
        error::LaunchError,
        service::LaunchService,
        state::{
            DataRootRevision, InstanceMemoryView, InstanceSelector, LaunchView, PlaySelector,
            SessionId, SessionSnapshot,
        },
    },
    settings::GameWindowBehavior,
};

impl From<LaunchError> for CommandError {
    fn from(error: LaunchError) -> Self {
        Self(error.to_ipc())
    }
}

fn launch_service(state: &AppState) -> CommandResult<&LaunchService> {
    state
        .launch
        .as_ref()
        .map_err(|error| CommandError(error.clone()))
}

#[tauri::command]
pub async fn game_launch_get(
    state: State<'_, AppState>,
    pack_id: String,
) -> CommandResult<LaunchView> {
    Ok(launch_service(&state)?.view(&pack_id).await?)
}

#[tauri::command]
pub async fn game_launch_start(
    state: State<'_, AppState>,
    selection: PlaySelector,
) -> CommandResult<SessionSnapshot> {
    let service = launch_service(&state)?;
    let context = if let Ok(lease) = modpack_lease(&state) {
        active_supplement(&state, &lease).await
    } else {
        None
    };
    Ok(if let Some(access) = context {
        service.start_with_supplement(selection, access).await?
    } else {
        service.start(selection).await?
    })
}

#[tauri::command]
pub fn game_launch_set_instance_memory(
    state: State<'_, AppState>,
    selection: InstanceSelector,
    max_memory_mib: Option<u32>,
) -> CommandResult<InstanceMemoryView> {
    Ok(launch_service(&state)?.set_instance_memory(&selection, max_memory_mib)?)
}

#[tauri::command]
pub fn settings_set_game_window_behavior(
    state: State<'_, AppState>,
    behavior: GameWindowBehavior,
) -> CommandResult<SettingsView> {
    Ok(state.settings.set_game_window_behavior(behavior)?)
}

#[tauri::command]
pub fn game_launch_console(
    state: State<'_, AppState>,
    pack_id: String,
    data_root_revision: DataRootRevision,
    session_id: SessionId,
    after: Option<u64>,
    through: Option<u64>,
) -> CommandResult<ConsolePage> {
    Ok(launch_service(&state)?.console(
        &pack_id,
        &data_root_revision,
        &session_id,
        after,
        through,
    )?)
}

#[tauri::command]
pub fn game_launch_report(
    state: State<'_, AppState>,
    pack_id: String,
    data_root_revision: DataRootRevision,
    session_id: SessionId,
    cursor: Option<u32>,
) -> CommandResult<ReportPage> {
    Ok(launch_service(&state)?.report(&pack_id, &data_root_revision, &session_id, cursor)?)
}

pub fn start_launch_events<R: Runtime>(app: AppHandle<R>, service: &LaunchService) {
    let mut sessions = service.subscribe();
    let mut console = service.subscribe_console();
    let mut protected = service.subscribe_restricted();
    let session_app = app.clone();
    let protected_app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match protected.recv().await {
                Ok(revision) => {
                    let _ =
                        protected_app.emit_to(window::MAIN, "restricted-game-changed", revision);
                }
                Err(_) if protected.is_closed() => break,
                Err(_) => {}
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        loop {
            match sessions.recv().await {
                Ok(snapshot) => {
                    let _ = session_app.emit_to(window::MAIN, "game-launch-changed", snapshot);
                }
                Err(_) if sessions.is_closed() => break,
                Err(_) => {}
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        loop {
            match console.recv().await {
                Ok(changed) => {
                    let _ = app.emit_to(window::MAIN, "game-launch-console-changed", changed);
                }
                Err(_) if console.is_closed() => break,
                Err(_) => {}
            }
        }
    });
}
