//! IPC command adapters. Each command only converts arguments, calls the core and maps errors
//! (constitution, Principle I). Every command must be listed in `build.rs` and granted in
//! `capabilities/main.json`.

// Tauri injects command arguments by value.
#![allow(clippy::needless_pass_by_value)]

use std::path::Path;

use launcher_core::data_dir::mover::DataDirRecovered;
use launcher_core::data_dir::preflight::DataDirCandidate;
use launcher_core::error::{CoreError, IpcError};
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
