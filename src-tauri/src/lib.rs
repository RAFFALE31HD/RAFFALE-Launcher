//! Tauri shell: IPC adapters, window and plugins only (constitution, Principle I).

mod commands;
mod state;
mod window;

#[cfg(test)]
mod access_revocation_ipc_tests;
#[cfg(test)]
mod game_launch_ipc_tests;
#[cfg(test)]
mod install_ipc_tests;
#[cfg(test)]
mod modpack_ipc_tests;
#[cfg(test)]
mod modpack_manage_ipc_tests;
#[cfg(test)]
mod modpack_update_ipc_tests;
#[cfg(test)]
mod restricted_access_ipc_tests;

use std::sync::Mutex;
use std::time::Instant;

use launcher_core::accounts::AccountService;
use launcher_core::catalog::{CatalogService, CatalogSource};
use launcher_core::logging;
use launcher_core::memory::{MemoryBounds, SystemMemoryProbe};
use launcher_core::paths::{self, AppPaths, SystemBaseDirs};
use launcher_core::settings::service::SettingsService;
use tauri::{Manager, RunEvent};

use crate::state::AppState;

pub fn run() {
    let started_at = Instant::now();
    let app_paths = AppPaths::resolve_or_temp(&SystemBaseDirs);

    // Logging first, in the default data directory; retargeted once settings are loaded.
    let (log_guard, log_handle) = logging::init(
        &paths::logs_dir(app_paths.default_data_dir()),
        app_paths.home_dir(),
    );
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        revision = option_env!("GITHUB_SHA").unwrap_or("local"),
        "launcher starting"
    );
    let log_guard = Mutex::new(Some(log_guard));

    let app = tauri::Builder::default()
        // Must be the first plugin (FR-020): a second launch only focuses the running instance.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // Arguments are not logged: they may contain paths or future deep-link tokens.
            tracing::info!("second launch detected; focusing the existing window");
            window::note_reopen(app);
            if let Some(main) = app.get_webview_window(window::MAIN) {
                window::bring_to_front(&main);
            }
        }))
        // The opener receives only core-authorized URLs and folders.
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| initialize(app, app_paths, log_handle, started_at))
        .invoke_handler(invoke_handler())
        .build(tauri::generate_context!());

    let app = match app {
        Ok(app) => app,
        Err(err) => {
            tracing::error!(error = %err, "failed to build the application");
            return;
        }
    };

    app.run(move |handle, event| {
        #[cfg(target_os = "macos")]
        if let RunEvent::Reopen { .. } = &event {
            window::note_reopen(handle);
            if let Some(main) = handle.get_webview_window(window::MAIN) {
                window::bring_to_front(&main);
            }
        }
        if matches!(&event, RunEvent::WindowEvent { label, event: tauri::WindowEvent::Focused(true), .. } if label == window::MAIN) {
            window::note_reopen(handle);
        }
        let supervising = handle.try_state::<AppState>().is_some_and(|state| {
            state.launch.as_ref().is_ok_and(launcher_core::launch::service::LaunchService::requires_supervision)
        });
        if supervising {
            match &event {
                RunEvent::ExitRequested { api, .. } => api.prevent_exit(),
                RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { api, .. }, .. }
                    if label == window::MAIN => {
                        api.prevent_close();
                        if let Some(main) = handle.get_webview_window(window::MAIN) {
                            let _ = main.hide();
                        }
                    }
                _ => {}
            }
        }
        if matches!(
            &event,
            RunEvent::Resumed
                | RunEvent::WindowEvent {
                    event: tauri::WindowEvent::Focused(true),
                    ..
                }
        ) && let Some(state) = handle.try_state::<AppState>()
            && let Ok(service) = &state.accounts
        {
            let service = service.clone();
            tauri::async_runtime::spawn(async move {
                service.resume().await;
            });
        }
        if let RunEvent::Exit = event {
            tracing::info!("launcher exiting");
            // Dropping the guard flushes pending log lines.
            drop(log_guard.lock().ok().and_then(|mut g| g.take()));
        }
    });
}

fn invoke_handler<R: tauri::Runtime>()
-> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        commands::app_ready,
        commands::app_info,
        commands::social_links_list,
        commands::social_link_open,
        commands::settings_get,
        commands::settings_set_max_memory,
        commands::data_dir_pick,
        commands::data_dir_move,
        commands::data_dir_adopt,
        commands::logs_open_folder,
        commands::accounts_list,
        commands::accounts_add,
        commands::accounts_attempt,
        commands::accounts_use_device_code,
        commands::accounts_cancel,
        commands::accounts_avatar,
        commands::accounts_select,
        commands::accounts_remove,
        commands::accounts_retry,
        commands::catalog_get,
        commands::catalog_refresh,
        commands::catalog_cover,
        commands::restricted_catalog_get,
        commands::restricted_catalog_refresh,
        commands::restricted_catalog_cover,
        commands::restricted_install,
        commands::restricted_play,
        commands::restricted_worlds,
        commands::restricted_game_get,
        commands::restricted_game_console,
        commands::restricted_game_report,
        commands::restricted_instance_options,
        commands::restricted_set_optional,
        commands::catalog_pack_options,
        commands::catalog_set_optional,
        commands::game_install_get,
        commands::game_install_start,
        commands::game_install_resume,
        commands::game_install_repair,
        commands::game_install_cancel,
        commands::modpack_instances_get,
        commands::modpack_install,
        commands::modpack_update,
        commands::modpack_confirm_overwrite,
        commands::modpack_resume,
        commands::modpack_repair,
        commands::modpack_cancel,
        commands::modpack_instance_options,
        commands::modpack_set_optional,
        commands::modpack_open_folder,
        commands::modpack_delete,
        commands::game_launch_get,
        commands::game_launch_start,
        commands::game_launch_set_instance_memory,
        commands::settings_set_game_window_behavior,
        commands::game_launch_console,
        commands::game_launch_report,
    ]
}

fn initialize<R: tauri::Runtime>(
    app: &mut tauri::App<R>,
    app_paths: AppPaths,
    log_handle: launcher_core::logging::LogHandle,
    started_at: Instant,
) -> Result<(), Box<dyn std::error::Error>> {
    // Startup order (T044): settings → move recovery → data directory state → logs.
    let bounds = MemoryBounds::from_probe(&SystemMemoryProbe);
    tracing::info!(total_mib = bounds.total_mib, "memory bounds computed");
    let accounts = AccountService::production(app_paths.accounts_file());
    let config = app_paths.config_dir().to_path_buf();
    let (settings, recovered) = SettingsService::start(app_paths, bounds, Some(log_handle.clone()));
    if let Ok(service) = &accounts {
        commands::start_account_service(app.handle().clone(), service.clone());
    }
    let catalog = CatalogService::new(
        CatalogSource::production(),
        config,
        settings.available_data_dir(),
    );
    commands::start_catalog_events(app.handle().clone(), &catalog, &settings);
    let installation = launcher_core::install::service::InstallationService::new(
        launcher_core::install::endpoints::Endpoints::production(),
    )
    .map_err(|_| {
        launcher_core::install::error::InstallFailure::from(
            launcher_core::error::ErrorCode::Internal,
        )
        .to_ipc()
    });
    if let Ok(service) = &installation {
        commands::start_installation_events(app.handle().clone(), service);
    }
    let state = AppState::new(
        accounts,
        settings,
        catalog,
        installation,
        log_handle,
        started_at,
        recovered,
    );
    if let Ok(service) = &state.modpacks {
        commands::start_modpack_events(app.handle().clone(), service);
    }
    if let Ok(service) = &state.launch {
        commands::start_launch_events(app.handle().clone(), service);
        window::start_game_window(app.handle().clone(), service);
    }
    if let Some(restricted) = &state.restricted {
        tauri::async_runtime::spawn(restricted.access.monitor_sessions(state.catalog.clone()));
    }
    app.manage(state);
    window::create_main(app.handle())?;
    window::spawn_ready_fallback(app.handle().clone());
    Ok(())
}
