//! T038 — data directory move and recovery (data-model.md `DataDirMoveJournal.phase`, SC-008).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use launcher_core::data_dir::journal::{Journal, JournalPhase, JournalStore, SCHEMA_VERSION};
use launcher_core::data_dir::mover::{
    FileOps, MoveLock, MoveProgress, MoveRequest, RecoveryOutcome, StdFileOps, move_data_dir,
    recover,
};
use launcher_core::error::ErrorCode;
use launcher_core::logging::LogHandle;
use launcher_core::logging::redact::Redactor;
use launcher_core::logging::writer::{RotatingWriter, RotationPolicy, SystemClock};
use launcher_core::settings::{Settings, SettingsStore};

struct Env {
    _tmp: tempfile::TempDir,
    from: PathBuf,
    to: PathBuf,
    settings: SettingsStore,
    journal: JournalStore,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let from = tmp.path().join("old");
    let to = tmp.path().join("new");
    fs::create_dir_all(from.join("logs")).unwrap();
    fs::create_dir_all(from.join("a").join("b")).unwrap();
    fs::write(
        from.join("logs").join("launcher.2026-11-25.0.log"),
        b"log line\n",
    )
    .unwrap();
    fs::write(
        from.join("a").join("b").join("data.bin"),
        vec![7_u8; 64 * 1024],
    )
    .unwrap();
    fs::write(from.join("top.txt"), b"hello").unwrap();
    let config = tmp.path().join("config");
    Env {
        settings: SettingsStore::new(config.join("settings.json")),
        journal: JournalStore::new(config.join("data-dir-move.json")),
        from,
        to,
        _tmp: tmp,
    }
}

fn request<'a>(e: &'a Env, log: Option<&'a LogHandle>, interval: Duration) -> MoveRequest<'a> {
    MoveRequest {
        from: &e.from,
        to: &e.to,
        settings_store: &e.settings,
        journal: &e.journal,
        log,
        progress_interval: interval,
    }
}

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    if dir.exists() {
        walk(dir, dir, &mut out);
    }
    out.sort();
    out
}

struct FailAfter {
    remaining: AtomicUsize,
}

impl FileOps for FailAfter {
    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64> {
        if self.remaining.fetch_sub(1, Ordering::SeqCst) == 0 {
            return Err(io::Error::other("injected copy failure"));
        }
        StdFileOps.copy(from, to)
    }
}

#[test]
fn successful_move_switches_settings_and_cleans_up() {
    let e = env();
    let original = files(&e.from);
    let writer = RotatingWriter::new(
        &e.from.join("logs"),
        RotationPolicy::default(),
        Box::new(SystemClock),
        Redactor::with_rules(None, false, false),
    );
    let log = LogHandle::from_writer(writer);
    let mut settings = Settings::default();
    let mut events: Vec<MoveProgress> = Vec::new();

    move_data_dir(
        &request(&e, Some(&log), Duration::ZERO),
        &StdFileOps,
        &mut settings,
        &mut |p| events.push(p),
    )
    .unwrap();

    assert_eq!(files(&e.to), original);
    assert!(!e.from.exists(), "source must be removed after the switch");
    assert_eq!(settings.data_dir.as_deref(), Some(e.to.as_path()));
    assert_eq!(e.settings.load().data_dir.as_deref(), Some(e.to.as_path()));
    assert!(e.journal.read().unwrap().is_none());
    assert_eq!(log.dir(), Some(e.to.join("logs")));

    let last = events.last().unwrap();
    assert_eq!(last.done_bytes, last.total_bytes);
    assert_eq!(last.done_files, 3);
    assert!(
        events
            .windows(2)
            .all(|w| (w[0].phase as u8, w[0].done_bytes) <= (w[1].phase as u8, w[1].done_bytes))
    );
}

#[test]
fn copy_failure_rolls_back_and_keeps_the_source() {
    let e = env();
    let original = files(&e.from);
    let mut settings = Settings {
        data_dir: None,
        max_memory_mib: Some(4096),
        ..Settings::default()
    };
    let ops = FailAfter {
        remaining: AtomicUsize::new(1),
    };
    let err = move_data_dir(
        &request(&e, None, Duration::ZERO),
        &ops,
        &mut settings,
        &mut |_| {},
    )
    .unwrap_err();
    assert_eq!(err.code(), ErrorCode::DataDirMoveFailed);
    assert_eq!(files(&e.from), original);
    assert_eq!(files(&e.to), Vec::<(String, Vec<u8>)>::new());
    assert_eq!(settings.data_dir, None);
    assert_eq!(settings.max_memory_mib, Some(4096));
    assert_eq!(e.settings.load().data_dir, None);
    assert!(e.journal.read().unwrap().is_none());
}

fn journal(e: &Env, phase: JournalPhase) -> Journal {
    Journal {
        schema_version: SCHEMA_VERSION,
        from: e.from.clone(),
        to: e.to.clone(),
        started_at: "2026-11-25T12:00:00Z".into(),
        phase,
    }
}

#[test]
fn crash_while_copying_is_rolled_back_at_startup() {
    let e = env();
    let original = files(&e.from);
    fs::create_dir_all(e.to.join("logs")).unwrap();
    fs::write(e.to.join("logs").join("partial.log"), b"half").unwrap();
    e.journal
        .write(&journal(&e, JournalPhase::Copying))
        .unwrap();

    assert_eq!(
        recover(&e.journal, &e.settings),
        Some(RecoveryOutcome::RolledBack)
    );
    assert_eq!(files(&e.from), original);
    assert_eq!(files(&e.to), Vec::<(String, Vec<u8>)>::new());
    assert!(e.journal.read().unwrap().is_none());
}

#[test]
fn crash_after_switch_is_completed_at_startup() {
    let e = env();
    let original = files(&e.from);
    // Destination already complete, settings switched, source not yet deleted.
    for (rel, content) in &original {
        let dest = e.to.join(rel);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, content).unwrap();
    }
    e.settings
        .save(&Settings {
            data_dir: Some(e.to.clone()),
            max_memory_mib: None,
            ..Settings::default()
        })
        .unwrap();
    e.journal
        .write(&journal(&e, JournalPhase::Switched))
        .unwrap();

    assert_eq!(
        recover(&e.journal, &e.settings),
        Some(RecoveryOutcome::Completed)
    );
    assert!(!e.from.exists());
    assert_eq!(files(&e.to), original);
    assert!(e.journal.read().unwrap().is_none());
}

#[test]
fn settings_are_the_source_of_truth_when_the_journal_lags() {
    let e = env();
    // Crash between the settings save and the journal update.
    e.settings
        .save(&Settings {
            data_dir: Some(e.to.clone()),
            max_memory_mib: None,
            ..Settings::default()
        })
        .unwrap();
    fs::create_dir_all(&e.to).unwrap();
    e.journal
        .write(&journal(&e, JournalPhase::Copying))
        .unwrap();
    assert_eq!(
        recover(&e.journal, &e.settings),
        Some(RecoveryOutcome::Completed)
    );
    assert!(!e.from.exists());
}

#[test]
fn no_journal_means_nothing_to_recover() {
    let e = env();
    assert_eq!(recover(&e.journal, &e.settings), None);
}

#[test]
fn progress_is_throttled_and_monotonic() {
    let e = env();
    for i in 0..50 {
        fs::write(e.from.join(format!("f{i}.txt")), b"0123456789").unwrap();
    }
    let mut settings = Settings::default();
    let mut events: Vec<MoveProgress> = Vec::new();
    move_data_dir(
        &request(&e, None, Duration::from_secs(3600)),
        &StdFileOps,
        &mut settings,
        &mut |p| events.push(p),
    )
    .unwrap();
    // With a 1 h interval only the first and the final event go through.
    assert_eq!(events.len(), 2, "{events:?}");
    let last = events.last().unwrap();
    assert_eq!(last.done_files, last.total_files);
    assert_eq!(last.total_files, 53);
}

#[test]
fn only_one_move_at_a_time() {
    let lock = MoveLock::new();
    let guard = lock.try_acquire().unwrap();
    assert_eq!(
        lock.try_acquire().unwrap_err().code(),
        ErrorCode::DataDirMoveInProgress
    );
    drop(guard);
    assert!(lock.try_acquire().is_ok());
}

#[cfg(unix)]
#[test]
fn symlinks_in_the_source_abort_the_move_before_copying() {
    let e = env();
    std::os::unix::fs::symlink("/etc", e.from.join("link")).unwrap();
    let mut settings = Settings::default();
    let err = move_data_dir(
        &request(&e, None, Duration::ZERO),
        &StdFileOps,
        &mut settings,
        &mut |_| {},
    )
    .unwrap_err();
    assert_eq!(err.code(), ErrorCode::DataDirMoveFailed);
    assert!(!e.to.exists() || files(&e.to).is_empty());
    assert!(e.from.join("top.txt").exists());
}
