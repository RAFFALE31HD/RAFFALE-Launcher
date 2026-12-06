//! Main window creation and display (contracts/ipc.md "Window and webview invariants").

use std::sync::atomic::Ordering;
use std::time::Duration;

use launcher_core::navigation::{Mode, is_app_origin};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::state::AppState;

pub const MAIN: &str = "main";
const MIN_SIZE: (f64, f64) = (960.0, 600.0);
const INITIAL_SIZE: (f64, f64) = (1200.0, 760.0);
/// Show the window anyway if the UI never reports ready (research R14).
const READY_FALLBACK: Duration = Duration::from_secs(3);

pub fn create_main<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let config = app.config();
    let title = config
        .product_name
        .clone()
        .unwrap_or_else(|| "RAFFALE Launcher".to_owned());
    let mode = match (&config.build.dev_url, cfg!(debug_assertions)) {
        (Some(dev_url), true) => Mode::Dev(dev_url.clone()),
        _ => Mode::Release,
    };
    WebviewWindowBuilder::new(app, MAIN, WebviewUrl::default())
        .title(title)
        .inner_size(INITIAL_SIZE.0, INITIAL_SIZE.1)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        .resizable(true)
        .visible(false)
        // FR-007: the window never shows external content (research R11).
        .on_navigation(move |url| {
            let allowed = is_app_origin(url, &mode);
            if !allowed {
                tracing::warn!(
                    scheme = url.scheme(),
                    host = url.host_str().unwrap_or_default(),
                    "in-app navigation refused"
                );
            }
            allowed
        })
        .on_new_window(|url, _features| {
            tracing::warn!(
                scheme = url.scheme(),
                host = url.host_str().unwrap_or_default(),
                "new window refused"
            );
            NewWindowResponse::Deny
        })
        .disable_drag_drop_handler()
        .build()
}

/// Show and focus the main window; the first call logs the startup time.
pub fn reveal<R: Runtime>(app: &AppHandle<R>, reason: &'static str) {
    let state = app.state::<AppState>();
    if !state.shown.swap(true, Ordering::SeqCst) {
        let startup_ms = state.started_at.elapsed().as_millis();
        tracing::info!(startup_ms, reason, "main window shown");
    }
    if let Some(window) = app.get_webview_window(MAIN) {
        bring_to_front(&window);
    }
}

pub fn bring_to_front<R: Runtime>(window: &WebviewWindow<R>) {
    let results = [window.unminimize(), window.show(), window.set_focus()];
    for err in results.into_iter().filter_map(Result::err) {
        tracing::warn!(error = %err, "could not bring the main window to the front");
    }
}

pub fn spawn_ready_fallback<R: Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        std::thread::sleep(READY_FALLBACK);
        if !app.state::<AppState>().shown.load(Ordering::SeqCst) {
            tracing::warn!("UI did not report ready in time; showing the window anyway");
            reveal(&app, "fallback");
        }
    });
}

use launcher_core::{launch::service::LaunchService, settings::GameWindowBehavior};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default)]
pub struct GameWindow {
    active: BTreeSet<String>,
    hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VisibilityAction {
    Minimize,
    Hide,
    Restore,
}

impl GameWindow {
    fn reconcile(
        &mut self,
        running: &BTreeMap<String, GameWindowBehavior>,
    ) -> Option<VisibilityAction> {
        let mut has_hiding_game = false;
        let mut action = None;
        for (id, behavior) in running {
            let next = match behavior {
                GameWindowBehavior::KeepVisible => continue,
                GameWindowBehavior::Minimize => VisibilityAction::Minimize,
                GameWindowBehavior::CloseWindow => VisibilityAction::Hide,
            };
            has_hiding_game = true;
            if !self.active.contains(id) && action != Some(VisibilityAction::Hide) {
                action = Some(next);
            }
        }
        self.active = running.keys().cloned().collect();
        if self.hidden {
            if has_hiding_game {
                return None;
            }
            self.hidden = false;
            return Some(VisibilityAction::Restore);
        }
        self.hidden = action.is_some();
        action
    }

    pub fn reopened(&mut self) {
        self.hidden = false;
    }
}

pub fn start_game_window<R: Runtime>(app: AppHandle<R>, service: &LaunchService) {
    let mut running = service.subscribe_running();
    tauri::async_runtime::spawn(async move {
        while running.changed().await.is_ok() {
            let snapshot = running.borrow_and_update().clone();
            let window_app = app.clone();
            let _ = app.run_on_main_thread(move || {
                let state = window_app.state::<AppState>();
                let action = state
                    .game_window
                    .lock()
                    .ok()
                    .and_then(|mut window| window.reconcile(&snapshot));
                if let (Some(action), Some(main)) = (action, window_app.get_webview_window(MAIN)) {
                    let result = match action {
                        VisibilityAction::Minimize => main.minimize(),
                        VisibilityAction::Hide => main.hide(),
                        VisibilityAction::Restore => {
                            bring_to_front(&main);
                            Ok(())
                        }
                    };
                    if result.is_err()
                        && let Ok(mut window) = state.game_window.lock()
                    {
                        window.reopened();
                        tracing::warn!("game window visibility change failed");
                    }
                }
            });
        }
    });
}

pub fn note_reopen<R: Runtime>(app: &AppHandle<R>) {
    if let Some(state) = app.try_state::<AppState>()
        && let Ok(mut window) = state.game_window.lock()
    {
        window.reopened();
    }
}

#[cfg(test)]
mod game_window_tests {
    use super::{GameWindow, GameWindowBehavior as Behavior, VisibilityAction as Action};
    use std::collections::BTreeMap;

    #[test]
    fn an_overlapping_group_restores_once_and_reopen_cancels_restore() {
        let mut state = GameWindow::default();
        assert_eq!(state.reconcile(&BTreeMap::new()), None);
        let first = BTreeMap::from([("first".into(), Behavior::Minimize)]);
        assert_eq!(state.reconcile(&first), Some(Action::Minimize));
        let both = BTreeMap::from([
            ("first".into(), Behavior::Minimize),
            ("next".into(), Behavior::CloseWindow),
        ]);
        assert_eq!(state.reconcile(&both), None);
        let next = BTreeMap::from([("next".into(), Behavior::CloseWindow)]);
        assert_eq!(state.reconcile(&next), None);
        assert_eq!(state.reconcile(&BTreeMap::new()), Some(Action::Restore));
        assert_eq!(state.reconcile(&BTreeMap::new()), None);

        assert_eq!(state.reconcile(&next), Some(Action::Hide));
        state.reopened();
        assert_eq!(state.reconcile(&next), None);
        assert_eq!(state.reconcile(&BTreeMap::new()), None);
    }
}
