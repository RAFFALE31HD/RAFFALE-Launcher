//! Managed state: core services shared by the command adapters.

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use launcher_core::accounts::AccountService;
use launcher_core::catalog::CatalogService;
use launcher_core::error::{ErrorCode, IpcError};
use launcher_core::install::service::InstallationService;
use launcher_core::modpacks::service::ModpackService;

use launcher_core::data_dir::mover::RecoveryOutcome;
use launcher_core::logging::LogHandle;
use launcher_core::settings::service::SettingsService;
use launcher_core::social_links::SocialLinks;

#[derive(Debug)]
pub struct AppState {
    pub accounts: Result<AccountService, ErrorCode>,
    pub settings: SettingsService,
    pub catalog: CatalogService,
    pub installation: Result<InstallationService, IpcError>,
    pub modpacks: Result<ModpackService, IpcError>,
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
        Self {
            accounts,
            settings,
            catalog,
            installation,
            modpacks,
            log,
            started_at,
            social_links: SocialLinks::embedded(),
            shown: AtomicBool::new(false),
            pending_recovery: Mutex::new(recovered),
        }
    }
}
