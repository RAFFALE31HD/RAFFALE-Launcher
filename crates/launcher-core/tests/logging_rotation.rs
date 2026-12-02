//! T010 — rotating writer behaviour (data-model.md `LogFile`).

use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use launcher_core::logging::redact::Redactor;
use launcher_core::logging::writer::{Clock, RotatingWriter, RotationPolicy};

/// 2026-11-25T12:00:00Z
const NOON_2026_11_25: u64 = 1_795_608_000;

#[derive(Clone)]
struct FakeClock(Arc<AtomicU64>);

impl FakeClock {
    fn at(secs: u64) -> Self {
        Self(Arc::new(AtomicU64::new(secs)))
    }
    fn advance(&self, secs: u64) {
        self.0.fetch_add(secs, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(self.0.load(Ordering::SeqCst))
    }
}

fn no_redaction() -> Redactor {
    Redactor::with_rules(None, false, false)
}

fn log_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| {
            n.starts_with("launcher.")
                && Path::new(n)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("log"))
        })
        .collect();
    names.sort();
    names
}

fn writer(dir: &Path, policy: RotationPolicy, clock: &FakeClock) -> RotatingWriter {
    RotatingWriter::new(dir, policy, Box::new(clock.clone()), no_redaction())
}

#[test]
fn file_name_uses_utc_date_and_index() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    let mut w = writer(tmp.path(), RotationPolicy::default(), &clock);
    w.write_all(b"hello\n").unwrap();
    w.flush().unwrap();
    assert_eq!(log_files(tmp.path()), ["launcher.2026-11-25.0.log"]);
    assert_eq!(
        fs::read_to_string(tmp.path().join("launcher.2026-11-25.0.log")).unwrap(),
        "hello\n"
    );
}

#[test]
fn rotates_when_the_date_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    let mut w = writer(tmp.path(), RotationPolicy::default(), &clock);
    w.write_all(b"day one\n").unwrap();
    clock.advance(24 * 3600);
    w.write_all(b"day two\n").unwrap();
    w.flush().unwrap();
    assert_eq!(
        log_files(tmp.path()),
        ["launcher.2026-11-25.0.log", "launcher.2026-11-26.0.log"]
    );
}

#[test]
fn rotates_when_size_limit_is_reached() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    let policy = RotationPolicy {
        max_file_bytes: 10,
        max_files: 7,
    };
    let mut w = writer(tmp.path(), policy, &clock);
    w.write_all(b"12345678\n").unwrap(); // 9 bytes
    w.write_all(b"abc\n").unwrap(); // would exceed 10 -> new file
    w.flush().unwrap();
    assert_eq!(
        log_files(tmp.path()),
        ["launcher.2026-11-25.0.log", "launcher.2026-11-25.1.log"]
    );
}

#[test]
fn default_policy_is_10_mib_and_7_files() {
    assert_eq!(
        RotationPolicy::default(),
        RotationPolicy {
            max_file_bytes: 10 * 1024 * 1024,
            max_files: 7
        }
    );
}

#[test]
fn keeps_at_most_max_files_deleting_the_oldest() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    let policy = RotationPolicy {
        max_file_bytes: 1024,
        max_files: 3,
    };
    let mut w = writer(tmp.path(), policy, &clock);
    for _ in 0..5 {
        w.write_all(b"x\n").unwrap();
        clock.advance(24 * 3600);
    }
    w.flush().unwrap();
    assert_eq!(
        log_files(tmp.path()),
        [
            "launcher.2026-11-27.0.log",
            "launcher.2026-11-28.0.log",
            "launcher.2026-11-29.0.log"
        ]
    );
}

#[test]
fn index_ordering_is_numeric_for_retention() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    let policy = RotationPolicy {
        max_file_bytes: 2,
        max_files: 2,
    };
    let mut w = writer(tmp.path(), policy, &clock);
    for _ in 0..12 {
        w.write_all(b"ab").unwrap();
    }
    w.flush().unwrap();
    assert_eq!(
        log_files(tmp.path()),
        ["launcher.2026-11-25.10.log", "launcher.2026-11-25.11.log"]
    );
}

#[test]
fn appends_to_existing_file_of_the_day_after_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    {
        let mut w = writer(tmp.path(), RotationPolicy::default(), &clock);
        w.write_all(b"first run\n").unwrap();
        w.flush().unwrap();
    }
    let mut w = writer(tmp.path(), RotationPolicy::default(), &clock);
    w.write_all(b"second run\n").unwrap();
    w.flush().unwrap();
    assert_eq!(log_files(tmp.path()), ["launcher.2026-11-25.0.log"]);
    assert_eq!(
        fs::read_to_string(tmp.path().join("launcher.2026-11-25.0.log")).unwrap(),
        "first run\nsecond run\n"
    );
}

#[test]
fn creates_missing_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("nested").join("logs");
    let clock = FakeClock::at(NOON_2026_11_25);
    let mut w = writer(&dir, RotationPolicy::default(), &clock);
    w.write_all(b"x\n").unwrap();
    w.flush().unwrap();
    assert_eq!(log_files(&dir).len(), 1);
}

#[test]
fn suspend_buffers_and_resume_flushes_into_new_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("old");
    let new = tmp.path().join("new");
    let clock = FakeClock::at(NOON_2026_11_25);
    let mut w = writer(&old, RotationPolicy::default(), &clock);
    w.write_all(b"before\n").unwrap();
    w.suspend();
    assert_eq!(w.dir(), None);
    w.write_all(b"during\n").unwrap();
    // Nothing written anywhere while suspended: the old file can be copied and deleted.
    assert_eq!(
        fs::read_to_string(old.join("launcher.2026-11-25.0.log")).unwrap(),
        "before\n"
    );
    w.resume(&new);
    w.write_all(b"after\n").unwrap();
    w.flush().unwrap();
    assert_eq!(w.dir(), Some(new.clone()));
    assert_eq!(
        fs::read_to_string(new.join("launcher.2026-11-25.0.log")).unwrap(),
        "during\nafter\n"
    );
}

#[test]
fn retarget_switches_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    let clock = FakeClock::at(NOON_2026_11_25);
    let mut w = writer(&a, RotationPolicy::default(), &clock);
    w.write_all(b"in a\n").unwrap();
    w.retarget(&b);
    w.write_all(b"in b\n").unwrap();
    w.flush().unwrap();
    assert_eq!(
        fs::read_to_string(b.join("launcher.2026-11-25.0.log")).unwrap(),
        "in b\n"
    );
}

#[test]
fn unwritable_target_disables_writer_without_error() {
    let tmp = tempfile::tempdir().unwrap();
    let not_a_dir = tmp.path().join("file");
    fs::write(&not_a_dir, b"").unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    let mut w = writer(&not_a_dir, RotationPolicy::default(), &clock);
    // Logging must never make the launcher fail.
    w.write_all(b"lost\n").unwrap();
    w.flush().unwrap();
    // A later retarget to a valid directory recovers.
    let ok = tmp.path().join("ok");
    w.retarget(&ok);
    w.write_all(b"recovered\n").unwrap();
    w.flush().unwrap();
    assert_eq!(
        fs::read_to_string(ok.join("launcher.2026-11-25.0.log")).unwrap(),
        "recovered\n"
    );
}

#[test]
fn every_write_is_redacted() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    let mut w = RotatingWriter::new(
        tmp.path(),
        RotationPolicy::default(),
        Box::new(clock),
        Redactor::with_rules(Some("/home/jean"), false, false),
    );
    w.write_all(b"path=/home/jean/games\n").unwrap();
    w.flush().unwrap();
    assert_eq!(
        fs::read_to_string(tmp.path().join("launcher.2026-11-25.0.log")).unwrap(),
        "path=~/games\n"
    );
}

#[test]
fn panic_location_is_written_without_waiting_for_the_tracing_queue() {
    use launcher_core::logging::LogHandle;

    let tmp = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOON_2026_11_25);
    let log = LogHandle::from_writer(writer(tmp.path(), RotationPolicy::default(), &clock));
    log.record_panic(Some(std::panic::Location::caller()));
    let files = log_files(tmp.path());
    assert_eq!(files.len(), 1);
    let text = fs::read_to_string(tmp.path().join(&files[0])).unwrap();
    assert!(text.contains("ERROR Rust panic at logging_rotation.rs:"));
}
