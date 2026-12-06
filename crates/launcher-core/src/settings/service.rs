//! Settings facade used by the shell: one place for the rules of User Story 3
//! (data-model.md `Settings`, `MemoryBounds`, `DataDirectory`; contracts/ipc.md).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use tokio::sync::{OwnedRwLockReadGuard, RwLock};
use ts_rs::TS;

use super::{GameWindowBehavior, Settings, SettingsStore};
use crate::data_dir::journal::JournalStore;
use crate::data_dir::mover::{
    self, FileOps, MoveProgress, MoveRequest, PROGRESS_INTERVAL, RecoveryOutcome, StdFileOps,
};
use crate::data_dir::preflight::{self, DataDirCandidate, SpaceProbe, SystemSpaceProbe};
use crate::error::CoreError;
use crate::logging::LogHandle;
use crate::logging::redact::Redactor;
use crate::memory::MemoryBounds;
use crate::paths::{self, AppPaths};

/// data-model.md `DataDirectory` states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum DataDirState {
    Ready,
    Unavailable,
    Moving,
}

/// `settings_get` result (contracts/ipc.md `SettingsView`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingsView {
    /// Display form: the home directory is shown as `~`.
    pub data_dir: String,
    pub data_dir_is_default: bool,
    pub data_dir_state: DataDirState,
    pub max_memory_mib: u32,
    pub memory: MemoryBounds,
    pub game_window_behavior: GameWindowBehavior,
}

struct Inner {
    settings: Settings,
    state: DataDirState,
    root_revision: String,
}

pub struct SettingsService {
    paths: AppPaths,
    store: SettingsStore,
    journal: JournalStore,
    bounds: MemoryBounds,
    inner: Mutex<Inner>,
    root_lease: Arc<RwLock<()>>,
    data_root_changes: tokio::sync::watch::Sender<()>,
    log: Option<LogHandle>,
    space: Box<dyn SpaceProbe>,
    ops: Box<dyn FileOps>,
    display: Redactor,
}

/// Holds the configured data location stable for a long-running operation.
#[derive(Debug)]
pub struct DataRootLease {
    path: PathBuf,
    revision: String,
    _guard: OwnedRwLockReadGuard<()>,
}

impl DataRootLease {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn revision(&self) -> &str {
        &self.revision
    }
}

impl fmt::Debug for SettingsService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsService")
            .field("paths", &self.paths)
            .field("bounds", &self.bounds)
            .finish_non_exhaustive()
    }
}

impl SettingsService {
    /// Startup sequence (T044): load settings → recover an interrupted move → evaluate the data
    /// directory → point logging at it (or at the default `logs/` while it is unavailable).
    pub fn start(
        paths: AppPaths,
        bounds: MemoryBounds,
        log: Option<LogHandle>,
    ) -> (Self, Option<RecoveryOutcome>) {
        Self::start_with(
            paths,
            bounds,
            log,
            Box::new(SystemSpaceProbe),
            Box::new(StdFileOps),
        )
    }

    pub fn start_with(
        paths: AppPaths,
        bounds: MemoryBounds,
        log: Option<LogHandle>,
        space: Box<dyn SpaceProbe>,
        ops: Box<dyn FileOps>,
    ) -> (Self, Option<RecoveryOutcome>) {
        let store = SettingsStore::new(paths.settings_file());
        let journal = JournalStore::new(paths.move_journal_file());
        let recovered = mover::recover(&journal, &store);
        let mut settings = store.load();
        if settings.normalize(&bounds)
            && let Err(err) = store.save(&settings)
        {
            tracing::warn!(error = %err, "could not save normalized settings");
        }
        let service = Self {
            display: Redactor::for_platform(paths.home_dir()),
            store,
            journal,
            bounds,
            inner: Mutex::new(Inner {
                settings,
                state: DataDirState::Ready,
                root_revision: new_root_revision(),
            }),
            root_lease: Arc::default(),
            data_root_changes: tokio::sync::watch::channel(()).0,
            log,
            space,
            ops,
            paths,
        };
        let state = service.evaluate_data_dir();
        service.lock().state = state;
        service.point_logs();
        (service, recovered)
    }

    pub fn view(&self) -> SettingsView {
        let inner = self.lock();
        let dir = self.effective_dir(&inner.settings);
        SettingsView {
            data_dir: self.display.redact(&dir.to_string_lossy()).into_owned(),
            data_dir_is_default: inner.settings.data_dir.is_none(),
            data_dir_state: inner.state,
            max_memory_mib: inner.settings.effective_max_memory(&self.bounds),
            memory: self.bounds,
            game_window_behavior: inner.settings.game_window_behavior,
        }
    }

    pub fn bounds(&self) -> MemoryBounds {
        self.bounds
    }

    pub fn home_dir(&self) -> Option<&Path> {
        self.paths.home_dir()
    }

    /// Effective data directory (saved or default).
    pub fn data_dir(&self) -> PathBuf {
        self.effective_dir(&self.lock().settings)
    }

    /// Observe changes to the ready root, including when a move temporarily takes it offline.
    pub fn subscribe_data_root(&self) -> tokio::sync::watch::Receiver<()> {
        self.data_root_changes.subscribe()
    }

    /// Give read-only clients a consistent view of the ready instance root.
    pub fn available_data_dir(&self) -> Option<PathBuf> {
        let inner = self.lock();
        (inner.state == DataDirState::Ready).then(|| self.effective_dir(&inner.settings))
    }

    /// Prevent relocation while a caller is reading or writing installation data.
    pub fn lease_data_root(&self) -> Result<DataRootLease, CoreError> {
        let guard = self
            .root_lease
            .clone()
            .try_read_owned()
            .map_err(|_| CoreError::DataDirMoveInProgress)?;
        let inner = self.lock();
        if inner.state != DataDirState::Ready {
            return Err(CoreError::DataDirStateInvalid);
        }
        let path = self.effective_dir(&inner.settings).canonicalize()?;
        Ok(DataRootLease {
            path,
            revision: inner.root_revision.clone(),
            _guard: guard,
        })
    }

    /// Where logs are written: the data directory, or the default one while it is unavailable.
    pub fn logs_dir(&self) -> PathBuf {
        let inner = self.lock();
        match inner.state {
            DataDirState::Unavailable => paths::logs_dir(self.paths.default_data_dir()),
            _ => paths::logs_dir(&self.effective_dir(&inner.settings)),
        }
    }

    pub fn set_max_memory(&self, mib: u32) -> Result<SettingsView, CoreError> {
        {
            let mut inner = self.lock();
            let mut next = inner.settings.clone();
            next.set_max_memory(mib, &self.bounds)?;
            self.store.save(&next)?;
            inner.settings = next;
        }
        tracing::info!(mib, "maximum memory changed");
        Ok(self.view())
    }

    pub(crate) fn launch_defaults(&self) -> (u32, GameWindowBehavior) {
        let inner = self.lock();
        (
            inner.settings.effective_max_memory(&self.bounds),
            inner.settings.game_window_behavior,
        )
    }

    pub fn set_game_window_behavior(
        &self,
        behavior: GameWindowBehavior,
    ) -> Result<SettingsView, CoreError> {
        let _root = self
            .root_lease
            .try_read()
            .map_err(|_| CoreError::DataDirMoveInProgress)?;
        {
            let mut inner = self.lock();
            let mut next = inner.settings.clone();
            next.game_window_behavior = behavior;
            self.store.save(&next)?;
            inner.settings = next;
        }
        Ok(self.view())
    }

    /// Validate a destination chosen by the player (no change on disk).
    pub fn preflight(&self, target: &Path) -> Result<DataDirCandidate, CoreError> {
        let current = {
            let inner = self.lock();
            if inner.state != DataDirState::Ready {
                return Err(match inner.state {
                    DataDirState::Moving => CoreError::DataDirMoveInProgress,
                    _ => CoreError::DataDirStateInvalid,
                });
            }
            self.effective_dir(&inner.settings)
        };
        preflight::preflight(&current, target, self.space.as_ref())
    }

    /// Candidate for a folder picked by the player: a full preflight when the data directory is
    /// ready (a move will follow), only a usability check while it is unavailable (adoption).
    pub fn candidate_for(&self, target: &Path) -> Result<DataDirCandidate, CoreError> {
        if self.lock().state != DataDirState::Unavailable {
            return self.preflight(target);
        }
        if !is_usable_dir(target) {
            return Err(CoreError::DataDirNotWritable {
                reason: "directory missing or not writable".into(),
            });
        }
        Ok(DataDirCandidate {
            path: target.to_path_buf(),
            content_bytes: 0,
            available_bytes: self.space.available_bytes(target)?,
        })
    }

    /// Move the data directory (FR-012). Blocking: run it off the UI thread.
    pub fn move_data_dir(
        &self,
        target: &Path,
        progress: &mut dyn FnMut(MoveProgress),
    ) -> Result<SettingsView, CoreError> {
        let _guard = self
            .root_lease
            .try_write()
            .map_err(|_| CoreError::DataDirMoveInProgress)?;
        self.preflight(target)?;
        if crate::launch::recovery::any_blocked(&self.data_dir())? {
            return Err(CoreError::DataDirMoveInProgress);
        }
        let (from, mut settings) = {
            let mut inner = self.lock();
            inner.state = DataDirState::Moving;
            self.data_root_changes.send_replace(());
            (self.effective_dir(&inner.settings), inner.settings.clone())
        };
        let request = MoveRequest {
            from: &from,
            to: target,
            settings_store: &self.store,
            journal: &self.journal,
            log: self.log.as_ref(),
            progress_interval: PROGRESS_INTERVAL,
        };
        let result = mover::move_data_dir(&request, self.ops.as_ref(), &mut settings, progress);
        {
            let mut inner = self.lock();
            if result.is_ok() {
                inner.settings = settings;
                inner.root_revision = new_root_revision();
            }
            inner.state = DataDirState::Ready;
            self.data_root_changes.send_replace(());
        }
        result.map(|()| self.view())
    }

    /// Choose a new location without moving anything; only while the current one is
    /// unavailable. `None` returns to the default location.
    pub fn adopt_data_dir(&self, target: Option<&Path>) -> Result<SettingsView, CoreError> {
        let _guard = self
            .root_lease
            .try_write()
            .map_err(|_| CoreError::DataDirMoveInProgress)?;
        {
            let mut inner = self.lock();
            if inner.state != DataDirState::Unavailable {
                return Err(CoreError::DataDirStateInvalid);
            }
            let dir = target.map_or_else(
                || self.paths.default_data_dir().to_path_buf(),
                Path::to_path_buf,
            );
            if target.is_none() {
                fs::create_dir_all(&dir).map_err(|e| CoreError::DataDirNotWritable {
                    reason: e.to_string(),
                })?;
            }
            if !is_usable_dir(&dir) {
                return Err(CoreError::DataDirNotWritable {
                    reason: "directory missing or not writable".into(),
                });
            }
            let mut next = inner.settings.clone();
            next.data_dir = target.map(Path::to_path_buf);
            self.store.save(&next)?;
            inner.settings = next;
            inner.state = DataDirState::Ready;
            inner.root_revision = new_root_revision();
            self.data_root_changes.send_replace(());
        }
        tracing::info!("data directory adopted without moving content");
        self.point_logs();
        Ok(self.view())
    }

    fn effective_dir(&self, settings: &Settings) -> PathBuf {
        settings
            .data_dir
            .clone()
            .unwrap_or_else(|| self.paths.default_data_dir().to_path_buf())
    }

    /// The default directory is created on demand; a custom one must already exist (a missing
    /// removable drive must not be silently replaced by an empty folder).
    fn evaluate_data_dir(&self) -> DataDirState {
        let inner = self.lock();
        let dir = self.effective_dir(&inner.settings);
        if inner.settings.data_dir.is_none()
            && let Err(err) = fs::create_dir_all(&dir)
        {
            tracing::warn!(error = %err, "default data directory cannot be created");
        }
        if is_usable_dir(&dir) {
            tracing::info!(data_dir = %dir.display(), "data directory ready");
            DataDirState::Ready
        } else {
            tracing::warn!(data_dir = %dir.display(), "data directory unavailable");
            DataDirState::Unavailable
        }
    }

    fn point_logs(&self) {
        if let Some(log) = &self.log {
            log.retarget(&self.logs_dir());
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn is_usable_dir(dir: &Path) -> bool {
    dir.is_dir() && tempfile::tempfile_in(dir).is_ok()
}

fn new_root_revision() -> String {
    oauth2::CsrfToken::new_random().secret().clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::logging::writer::{RotatingWriter, RotationPolicy, SystemClock};
    use std::io;

    struct Plenty;
    impl SpaceProbe for Plenty {
        fn available_bytes(&self, _: &Path) -> io::Result<u64> {
            Ok(u64::MAX / 2)
        }
    }

    struct Fixture {
        tmp: tempfile::TempDir,
        paths: AppPaths,
        log: LogHandle,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_parts(
            tmp.path().join("config"),
            tmp.path().join("default-data"),
            Some(tmp.path().to_path_buf()),
        );
        let log = LogHandle::from_writer(RotatingWriter::new(
            &tmp.path().join("boot-logs"),
            RotationPolicy::default(),
            Box::new(SystemClock),
            Redactor::with_rules(None, false, false),
        ));
        Fixture { tmp, paths, log }
    }

    fn start(f: &Fixture) -> (SettingsService, Option<RecoveryOutcome>) {
        SettingsService::start_with(
            f.paths.clone(),
            MemoryBounds::from_total_mib(8192),
            Some(f.log.clone()),
            Box::new(Plenty),
            Box::new(StdFileOps),
        )
    }

    #[test]
    fn fresh_start_uses_defaults_and_logs_in_the_default_directory() {
        let f = fixture();
        let (svc, recovered) = start(&f);
        assert_eq!(recovered, None);
        let view = svc.view();
        assert!(view.data_dir_is_default);
        assert_eq!(view.data_dir_state, DataDirState::Ready);
        assert_eq!(view.max_memory_mib, 2048);
        assert!(view.data_dir.starts_with('~'), "{}", view.data_dir);
        assert_eq!(
            f.log.dir(),
            Some(f.tmp.path().join("default-data").join("logs"))
        );
    }

    #[test]
    fn memory_change_is_persisted() {
        let f = fixture();
        let (svc, _) = start(&f);
        assert_eq!(svc.set_max_memory(4096).unwrap().max_memory_mib, 4096);
        assert_eq!(
            svc.set_max_memory(100).unwrap_err().code(),
            ErrorCode::MemoryOutOfRange
        );
        let (again, _) = start(&f);
        assert_eq!(again.view().max_memory_mib, 4096);
    }

    #[test]
    fn missing_custom_directory_is_unavailable_and_logs_fall_back() {
        let f = fixture();
        SettingsStore::new(f.paths.settings_file())
            .save(&Settings {
                data_dir: Some(f.tmp.path().join("usb-drive")),
                max_memory_mib: None,
                ..Settings::default()
            })
            .unwrap();
        let (svc, _) = start(&f);
        assert_eq!(svc.view().data_dir_state, DataDirState::Unavailable);
        assert!(
            !f.tmp.path().join("usb-drive").exists(),
            "must not recreate a missing custom dir"
        );
        assert_eq!(
            f.log.dir(),
            Some(f.tmp.path().join("default-data").join("logs"))
        );
        assert_eq!(
            svc.preflight(&f.tmp.path().join("x")).unwrap_err().code(),
            ErrorCode::DataDirStateInvalid
        );

        // While unavailable, picking a folder only checks that it is usable (no move).
        let elsewhere = f.tmp.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("old-save.dat"), b"x").unwrap();
        assert_eq!(svc.candidate_for(&elsewhere).unwrap().path, elsewhere);
        assert_eq!(
            svc.candidate_for(&f.tmp.path().join("nope"))
                .unwrap_err()
                .code(),
            ErrorCode::DataDirNotWritable
        );

        let view = svc.adopt_data_dir(None).unwrap();
        assert_eq!(view.data_dir_state, DataDirState::Ready);
        assert!(view.data_dir_is_default);
        assert_eq!(
            svc.adopt_data_dir(None).unwrap_err().code(),
            ErrorCode::DataDirStateInvalid
        );
    }

    #[test]
    fn move_through_the_service_updates_view_and_logs() {
        let f = fixture();
        let (svc, _) = start(&f);
        fs::write(svc.data_dir().join("save.dat"), b"world").unwrap();
        let target = f.tmp.path().join("games");
        let view = svc.move_data_dir(&target, &mut |_| {}).unwrap();
        assert!(!view.data_dir_is_default);
        assert_eq!(view.data_dir_state, DataDirState::Ready);
        assert_eq!(fs::read(target.join("save.dat")).unwrap(), b"world");
        assert_eq!(f.log.dir(), Some(target.join("logs")));
        let (again, _) = start(&f);
        assert_eq!(again.data_dir(), target);
    }
}
