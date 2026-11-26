//! Tauri shell: IPC adapters, window and plugins only (constitution, Principle I).

mod commands;
mod state;
mod window;

use std::sync::Mutex;
use std::time::Instant;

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
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "launcher starting");
    let log_guard = Mutex::new(Some(log_guard));

    let app = tauri::Builder::default()
        // Must be the first plugin (FR-020): a second launch only focuses the running instance.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // Arguments are not logged: they may contain paths or future deep-link tokens.
            tracing::info!("second launch detected; focusing the existing window");
            if let Some(main) = app.get_webview_window(window::MAIN) {
                window::bring_to_front(&main);
            }
        }))
        // No opener permission is granted to the UI: only the core-resolved URL is opened.
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            // Startup order (T044): settings → move recovery → data directory state → logs.
            let bounds = MemoryBounds::from_probe(&SystemMemoryProbe);
            tracing::info!(total_mib = bounds.total_mib, "memory bounds computed");
            let (settings, recovered) =
                SettingsService::start(app_paths, bounds, Some(log_handle.clone()));
            app.manage(AppState::new(settings, log_handle, started_at, recovered));
            window::create_main(app.handle())?;
            window::spawn_ready_fallback(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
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
        ])
        .build(tauri::generate_context!());

    let app = match app {
        Ok(app) => app,
        Err(err) => {
            tracing::error!(error = %err, "failed to build the application");
            return;
        }
    };

    app.run(move |_handle, event| {
        if let RunEvent::Exit = event {
            tracing::info!("launcher exiting");
            // Dropping the guard flushes pending log lines.
            drop(log_guard.lock().ok().and_then(|mut g| g.take()));
        }
    });
}
