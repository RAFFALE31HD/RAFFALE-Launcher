//! Managed state: core services shared by the command adapters.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use launcher_core::access::desktop::RestrictedDesktop;
use launcher_core::accounts::AccountService;
use launcher_core::catalog::CatalogService;
use launcher_core::error::{ErrorCode, IpcError};
use launcher_core::install::service::InstallationService;
use launcher_core::launch::service::LaunchService;
use launcher_core::modpacks::service::ModpackService;

use launcher_core::data_dir::mover::RecoveryOutcome;
use launcher_core::logging::LogHandle;
use launcher_core::settings::service::SettingsService;
use launcher_core::social_links::SocialLinks;

#[derive(Debug)]
pub struct AppState {
    pub accounts: Result<AccountService, ErrorCode>,
    pub settings: Arc<SettingsService>,
    pub catalog: CatalogService,
    pub restricted: Option<RestrictedDesktop>,
    pub installation: Result<InstallationService, IpcError>,
    pub modpacks: Result<ModpackService, IpcError>,
    pub launch: Result<LaunchService, IpcError>,
    pub game_window: Mutex<crate::window::GameWindow>,
    pub log: LogHandle,
    pub started_at: Instant,
    pub social_links: SocialLinks,
    /// Set by the first `app_ready` (or the fallback timer) so startup is measured once.
    pub shown: AtomicBool,
    /// Result of the startup recovery, delivered to the UI once it listens (`app_ready`).
    pub pending_recovery: Mutex<Option<RecoveryOutcome>>,
}

impl AppState {
    pub fn new(
        accounts: Result<AccountService, ErrorCode>,
        settings: SettingsService,
        catalog: CatalogService,
        installation: Result<InstallationService, IpcError>,
        log: LogHandle,
        started_at: Instant,
        recovered: Option<RecoveryOutcome>,
    ) -> Self {
        let modpacks = installation
            .clone()
            .map(|game| ModpackService::new(game, catalog.clone()));
        let settings = Arc::new(settings);
        let launch = modpacks.clone().map(|modpacks| {
            LaunchService::new(
                settings.clone(),
                modpacks,
                catalog.clone(),
                accounts.clone(),
                settings.home_dir().map(std::path::Path::to_path_buf),
            )
        });
        Self {
            accounts,
            settings,
            catalog,
            // T040/T041 qualify the live proof adapter before enabling this service.
            restricted: None,
            installation,
            modpacks,
            launch,
            game_window: Mutex::default(),
            log,
            started_at,
            social_links: SocialLinks::embedded(),
            shown: AtomicBool::new(false),
            pending_recovery: Mutex::new(recovered),
        }
    }
}
