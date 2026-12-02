//! Diagnostic logging: English messages, rotating files, home redaction (research R7).

pub mod redact;
pub mod writer;

use std::path::{Path, PathBuf};

use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;

use self::redact::Redactor;
use self::writer::{RotatingWriter, RotationPolicy, SystemClock};

/// Keeps the background log writer alive; drop it last (end of `main`) to flush pending lines.
#[derive(Debug)]
pub struct LoggingGuard {
    _worker: WorkerGuard,
}

/// Control over the log destination, shared with the data directory mover.
#[derive(Debug, Clone)]
pub struct LogHandle {
    writer: RotatingWriter,
}

impl LogHandle {
    /// Handle over an existing writer (tests and custom setups).
    pub fn from_writer(writer: RotatingWriter) -> Self {
        Self { writer }
    }

    /// Current log directory, `None` while suspended.
    pub fn dir(&self) -> Option<PathBuf> {
        self.writer.dir()
    }

    /// Stop touching files on disk; lines are buffered in memory until `resume`.
    pub fn suspend(&self) {
        self.writer.suspend();
    }

    /// Resume file logging into `dir`, flushing buffered lines.
    pub fn resume(&self, dir: &Path) {
        self.writer.resume(dir);
    }

    pub fn retarget(&self, dir: &Path) {
        self.writer.retarget(dir);
    }

    /// Record only the Rust source location, without the panic payload.
    pub fn record_panic(&self, location: Option<&std::panic::Location<'_>>) {
        self.writer.record_panic(location);
    }
}

/// Install the global `tracing` subscriber writing to `log_dir` (INFO and above, RFC 3339 UTC
/// timestamps, no ANSI colors). If a global subscriber already exists (tests), the handle still
/// controls its own writer but the existing subscriber is kept.
pub fn init(log_dir: &Path, home: Option<&Path>) -> (LoggingGuard, LogHandle) {
    let writer = RotatingWriter::new(
        log_dir,
        RotationPolicy::default(),
        Box::new(SystemClock),
        Redactor::for_platform(home),
    );
    let (non_blocking, worker) = tracing_appender::non_blocking(writer.clone());
    let _already_installed = tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_target(true)
        .with_max_level(LevelFilter::INFO)
        .try_init()
        .is_err();
    (LoggingGuard { _worker: worker }, LogHandle { writer })
}
