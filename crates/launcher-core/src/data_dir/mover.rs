//! Crash-safe data directory move and startup recovery (FR-012, SC-008; research R10).
//!
//! Order: suspend logging → journal `copying` → copy → verify (SHA-256) → settings switch →
//! journal `switched` → delete source → resume logging in the destination → remove journal.
//! Recovery trusts the settings file: if it already points to the destination the move is
//! completed, otherwise it is rolled back. The source is never modified before the switch.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use ts_rs::TS;

use sha2::{Digest, Sha256};

use super::journal::{self, Journal, JournalPhase, JournalStore};
use crate::error::CoreError;
use crate::logging::LogHandle;
use crate::paths;
use crate::settings::{Settings, SettingsStore};
use crate::timefmt::rfc3339_utc;

/// Minimum delay between two progress events (contracts/ipc.md: ≤ 1 event / 100 ms).
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum MovePhase {
    Copying,
    Verifying,
    Cleaning,
}

/// Payload of the `data-dir-move-progress` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MoveProgress {
    pub phase: MovePhase,
    #[ts(type = "number")]
    pub done_bytes: u64,
    #[ts(type = "number")]
    pub total_bytes: u64,
    #[ts(type = "number")]
    pub done_files: u64,
    #[ts(type = "number")]
    pub total_files: u64,
}

/// Payload of the `data-dir-recovered` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RecoveryOutcome {
    RolledBack,
    Completed,
}

/// `data-dir-recovered` event payload (contracts/ipc.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct DataDirRecovered {
    pub outcome: RecoveryOutcome,
}

/// File operations, injectable to simulate failures in tests.
pub trait FileOps: Send + Sync {
    /// Copy one regular file, returning the number of bytes copied.
    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StdFileOps;

impl FileOps for StdFileOps {
    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64> {
        std::fs::copy(from, to)
    }
}

/// Only one move at a time (`data_dir_move_in_progress`).
#[derive(Debug, Default)]
pub struct MoveLock(AtomicBool);

#[derive(Debug)]
pub struct MoveGuard<'a>(&'a MoveLock);

impl MoveLock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_acquire(&self) -> Result<MoveGuard<'_>, CoreError> {
        if self.0.swap(true, Ordering::SeqCst) {
            Err(CoreError::DataDirMoveInProgress)
        } else {
            Ok(MoveGuard(self))
        }
    }

    pub fn is_held(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

impl Drop for MoveGuard<'_> {
    fn drop(&mut self) {
        (self.0).0.store(false, Ordering::SeqCst);
    }
}

/// Everything a move needs besides the settings being changed.
#[derive(Debug, Clone, Copy)]
pub struct MoveRequest<'a> {
    pub from: &'a Path,
    pub to: &'a Path,
    pub settings_store: &'a SettingsStore,
    pub journal: &'a JournalStore,
    pub log: Option<&'a LogHandle>,
    pub progress_interval: Duration,
}

impl std::fmt::Debug for dyn FileOps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileOps")
    }
}

/// Move the content of `req.from` to `req.to` (already preflighted) and switch `settings`.
/// On error the source is intact and `settings` unchanged.
pub fn move_data_dir(
    req: &MoveRequest<'_>,
    ops: &dyn FileOps,
    settings: &mut Settings,
    progress: &mut dyn FnMut(MoveProgress),
) -> Result<(), CoreError> {
    let failed = |reason: String| CoreError::DataDirMoveFailed { reason };
    // Logging must not touch the source from before the inventory until the switch: a log line
    // written in between would change a file whose size and hash are being copied and verified.
    if let Some(log) = req.log {
        log.suspend();
    }
    let inventory = match Inventory::scan(req.from) {
        Ok(inventory) => inventory,
        Err(err) => {
            resume_logs(req.log, req.from);
            return Err(failed(err.to_string()));
        }
    };
    let mut reporter = Reporter::new(req.progress_interval, &inventory, progress);
    tracing::info!(
        files = inventory.files.len(),
        bytes = inventory.total_bytes,
        "data directory move started"
    );
    let mut journal = Journal {
        schema_version: journal::SCHEMA_VERSION,
        from: req.from.to_path_buf(),
        to: req.to.to_path_buf(),
        started_at: rfc3339_utc(SystemTime::now()),
        phase: JournalPhase::Copying,
    };

    let mut switched = settings.clone();
    switched.data_dir = Some(req.to.to_path_buf());
    let copied = req
        .journal
        .write(&journal)
        .and_then(|()| copy_all(req, ops, &inventory, &mut reporter).map_err(CoreError::from))
        .and_then(|()| verify_all(req, &inventory, &mut reporter).map_err(CoreError::from))
        .and_then(|()| req.settings_store.save(&switched));
    if let Err(err) = copied {
        clear_dir(req.to);
        if let Err(journal_err) = req.journal.remove() {
            tracing::warn!(error = %journal_err, "could not remove the move journal after a rollback");
        }
        resume_logs(req.log, req.from);
        tracing::warn!(error = %err, "data directory move rolled back");
        return Err(failed(err.to_string()));
    }
    *settings = switched;

    // Recovery trusts the settings file; the journal phase only documents progress.
    journal.phase = JournalPhase::Switched;
    let _ = req.journal.write(&journal);
    reporter.finish();
    resume_logs(req.log, req.to);
    match fs::remove_dir_all(req.from) {
        Ok(()) => {
            if let Err(err) = req.journal.remove() {
                tracing::warn!(error = %err, "could not remove the move journal");
            }
            tracing::info!("data directory move completed");
        }
        // The journal stays: the next startup finishes the cleanup.
        Err(err) => {
            tracing::warn!(error = %err, "old data directory not fully removed; will retry");
        }
    }
    Ok(())
}

/// Finish or roll back a move interrupted by a crash. `None` when no journal exists.
pub fn recover(journal: &JournalStore, settings_store: &SettingsStore) -> Option<RecoveryOutcome> {
    let entry = match journal.read() {
        Ok(Some(entry)) => entry,
        Ok(None) => return None,
        Err(err) => {
            tracing::error!(error = %err, "unreadable move journal discarded");
            let _ = journal.remove();
            return None;
        }
    };
    let (from, to) = (&entry.from, &entry.to);
    if from == to || from.starts_with(to) || to.starts_with(from) {
        tracing::error!("inconsistent move journal discarded");
        let _ = journal.remove();
        return None;
    }
    let outcome = if settings_store.load().data_dir.as_deref() == Some(to.as_path()) {
        if from.exists()
            && let Err(err) = fs::remove_dir_all(from)
        {
            tracing::warn!(error = %err, "old data directory still not removed; will retry");
            return Some(RecoveryOutcome::Completed);
        }
        RecoveryOutcome::Completed
    } else {
        clear_dir(to);
        RecoveryOutcome::RolledBack
    };
    let _ = journal.remove();
    tracing::info!(?outcome, "interrupted data directory move recovered");
    Some(outcome)
}

fn resume_logs(log: Option<&LogHandle>, data_dir: &Path) {
    if let Some(log) = log {
        log.resume(&paths::logs_dir(data_dir));
    }
}

/// Remove everything inside `dir` but keep `dir` itself (the player may have created it).
fn clear_dir(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let result = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
            _ => fs::remove_file(&path),
        };
        if let Err(err) = result {
            tracing::warn!(error = %err, "could not remove a partial copy entry");
        }
    }
}

/// Regular files and directories of the source, relative to it.
struct Inventory {
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, u64)>,
    total_bytes: u64,
}

impl Inventory {
    fn scan(root: &Path) -> io::Result<Self> {
        let mut inv = Self {
            dirs: Vec::new(),
            files: Vec::new(),
            total_bytes: 0,
        };
        if root.exists() {
            inv.walk(root, Path::new(""))?;
        }
        Ok(inv)
    }

    fn walk(&mut self, root: &Path, rel: &Path) -> io::Result<()> {
        for entry in fs::read_dir(root.join(rel))? {
            let entry = entry?;
            let rel_path = rel.join(entry.file_name());
            let meta = fs::symlink_metadata(entry.path())?;
            if meta.is_symlink() {
                // Following links could copy or later delete data outside the data directory.
                return Err(io::Error::other(
                    "the data directory contains a symbolic link",
                ));
            } else if meta.is_dir() {
                self.dirs.push(rel_path.clone());
                self.walk(root, &rel_path)?;
            } else {
                self.total_bytes = self.total_bytes.saturating_add(meta.len());
                self.files.push((rel_path, meta.len()));
            }
        }
        Ok(())
    }
}

fn copy_all(
    req: &MoveRequest<'_>,
    ops: &dyn FileOps,
    inv: &Inventory,
    reporter: &mut Reporter<'_>,
) -> io::Result<()> {
    fs::create_dir_all(req.to)?;
    for dir in &inv.dirs {
        fs::create_dir_all(req.to.join(dir))?;
    }
    for (rel, len) in &inv.files {
        ops.copy(&req.from.join(rel), &req.to.join(rel))?;
        reporter.advance(MovePhase::Copying, *len);
    }
    Ok(())
}

fn verify_all(
    req: &MoveRequest<'_>,
    inv: &Inventory,
    reporter: &mut Reporter<'_>,
) -> io::Result<()> {
    for (rel, len) in &inv.files {
        let (src, dst) = (req.from.join(rel), req.to.join(rel));
        if fs::metadata(&dst)?.len() != *len || sha256(&src)? != sha256(&dst)? {
            return Err(io::Error::other(format!(
                "copy of {} differs from the original",
                rel.display()
            )));
        }
        reporter.advance(MovePhase::Verifying, *len);
    }
    Ok(())
}

fn sha256(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_vec())
}

/// Throttled, monotonic progress (first and final events always go through).
struct Reporter<'a> {
    interval: Duration,
    last: Option<Instant>,
    phase: MovePhase,
    done_bytes: u64,
    done_files: u64,
    total_bytes: u64,
    total_files: u64,
    sink: &'a mut dyn FnMut(MoveProgress),
}

impl<'a> Reporter<'a> {
    fn new(interval: Duration, inv: &Inventory, sink: &'a mut dyn FnMut(MoveProgress)) -> Self {
        let mut reporter = Self {
            interval,
            last: None,
            phase: MovePhase::Copying,
            done_bytes: 0,
            done_files: 0,
            total_bytes: inv.total_bytes,
            total_files: u64::try_from(inv.files.len()).unwrap_or(u64::MAX),
            sink,
        };
        reporter.emit(true);
        reporter
    }

    fn advance(&mut self, phase: MovePhase, bytes: u64) {
        if phase != self.phase {
            self.phase = phase;
            self.done_bytes = 0;
            self.done_files = 0;
        }
        self.done_bytes = self.done_bytes.saturating_add(bytes);
        self.done_files += 1;
        self.emit(false);
    }

    fn finish(&mut self) {
        self.phase = MovePhase::Cleaning;
        self.done_bytes = self.total_bytes;
        self.done_files = self.total_files;
        self.emit(true);
    }

    fn emit(&mut self, force: bool) {
        let now = Instant::now();
        if force
            || self
                .last
                .is_none_or(|last| now.duration_since(last) >= self.interval)
        {
            self.last = Some(now);
            (self.sink)(MoveProgress {
                phase: self.phase,
                done_bytes: self.done_bytes,
                total_bytes: self.total_bytes,
                done_files: self.done_files,
                total_files: self.total_files,
            });
        }
    }
}
