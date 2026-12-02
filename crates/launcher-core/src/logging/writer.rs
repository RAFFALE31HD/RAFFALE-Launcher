//! Rotating, redacting log file writer (data-model.md `LogFile`).
//!
//! Files are named `launcher.<YYYY-MM-DD>.<n>.log` (UTC date). A new file starts when the UTC date
//! changes or when the current file would exceed `max_file_bytes`; at most `max_files` are kept.
//! Logging never fails the caller: I/O errors disable the writer until the next `resume`.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use super::redact::Redactor;
use crate::timefmt::{Date, rfc3339_utc, utc_date};

/// Upper bound of what is kept in memory while suspended (e.g. during a data directory move).
const MAX_SUSPENDED_BYTES: usize = 1024 * 1024;
const PREFIX: &str = "launcher.";
const SUFFIX: &str = ".log";

/// Time source, injectable for tests.
pub trait Clock: Send + Sync {
    fn now(&self) -> SystemTime;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Rotation limits (spec Assumptions: 10 MiB per file, 7 files).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RotationPolicy {
    pub max_file_bytes: u64,
    pub max_files: usize,
}

impl Default for RotationPolicy {
    fn default() -> Self {
        Self {
            max_file_bytes: 10 * 1024 * 1024,
            max_files: 7,
        }
    }
}

/// Cloneable handle; all clones share the same file state.
#[derive(Clone)]
pub struct RotatingWriter {
    state: Arc<Mutex<State>>,
}

impl fmt::Debug for RotatingWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RotatingWriter")
            .field("dir", &self.dir())
            .finish_non_exhaustive()
    }
}

struct State {
    dir: PathBuf,
    suspended: bool,
    disabled: bool,
    pending: Vec<u8>,
    file: Option<File>,
    day: Option<Date>,
    index: u32,
    size: u64,
    policy: RotationPolicy,
    clock: Box<dyn Clock>,
    redactor: Redactor,
}

impl RotatingWriter {
    pub fn new(
        dir: &Path,
        policy: RotationPolicy,
        clock: Box<dyn Clock>,
        redactor: Redactor,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                dir: dir.to_path_buf(),
                suspended: false,
                disabled: false,
                pending: Vec::new(),
                file: None,
                day: None,
                index: 0,
                size: 0,
                policy,
                clock,
                redactor,
            })),
        }
    }

    /// Current log directory, `None` while suspended.
    pub fn dir(&self) -> Option<PathBuf> {
        let st = self.lock();
        (!st.suspended).then(|| st.dir.clone())
    }

    /// Close the current file and buffer writes in memory (bounded) until `resume`.
    pub fn suspend(&self) {
        let mut st = self.lock();
        st.close();
        st.suspended = true;
    }

    /// Write into `dir` from now on, flushing anything buffered while suspended.
    pub fn resume(&self, dir: &Path) {
        let mut st = self.lock();
        st.close();
        dir.clone_into(&mut st.dir);
        st.suspended = false;
        st.disabled = false;
        let pending = std::mem::take(&mut st.pending);
        if !pending.is_empty() {
            st.write_redacted(&pending);
        }
    }

    /// `suspend` + `resume(dir)`.
    pub fn retarget(&self, dir: &Path) {
        self.suspend();
        self.resume(dir);
    }

    pub(super) fn record_panic(&self, location: Option<&std::panic::Location<'_>>) {
        let Ok(mut state) = self.state.try_lock() else {
            return;
        };
        if state.suspended {
            return;
        }
        let site = location.map_or_else(
            || "unknown location".into(),
            |site| {
                let file = site.file().rsplit(['/', '\\']).next().unwrap_or_default();
                format!("{file}:{}:{}", site.line(), site.column())
            },
        );
        let time = rfc3339_utc(state.clock.now());
        state.write_redacted(format!("{time} ERROR Rust panic at {site}\n").as_bytes());
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while logging must not disable logging for the rest of the process.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl io::Write for RotatingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut st = self.lock();
        let text = String::from_utf8_lossy(buf);
        let redacted = st.redactor.redact(&text).into_owned();
        if st.suspended {
            if st.pending.len() + redacted.len() <= MAX_SUSPENDED_BYTES {
                st.pending.extend_from_slice(redacted.as_bytes());
            }
        } else {
            st.write_redacted(redacted.as_bytes());
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut st = self.lock();
        if let Some(file) = st.file.as_mut()
            && file.flush().is_err()
        {
            st.disable();
        }
        Ok(())
    }
}

impl State {
    fn close(&mut self) {
        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
        }
        self.day = None;
    }

    fn disable(&mut self) {
        self.file = None;
        self.day = None;
        self.disabled = true;
    }

    fn write_redacted(&mut self, bytes: &[u8]) {
        if self.disabled {
            return;
        }
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if self.prepare_file(len).is_err() {
            self.disable();
            return;
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if file.write_all(bytes).is_err() {
            self.disable();
            return;
        }
        self.size = self.size.saturating_add(len);
    }

    /// Ensure an open file that can take `incoming` more bytes under the rotation rules.
    fn prepare_file(&mut self, incoming: u64) -> io::Result<()> {
        let today = utc_date(self.clock.now());
        let overflow =
            self.size > 0 && self.size.saturating_add(incoming) > self.policy.max_file_bytes;
        match (&self.file, self.day) {
            (Some(_), Some(day)) if day == today && !overflow => return Ok(()),
            (Some(_), Some(day)) if day == today => {
                self.index += 1;
                self.size = 0;
            }
            _ => {
                fs::create_dir_all(&self.dir)?;
                let (index, size) = match self.last_file_of(today)? {
                    Some((i, s))
                        if s > 0 && s.saturating_add(incoming) > self.policy.max_file_bytes =>
                    {
                        (i + 1, 0)
                    }
                    Some((i, s)) => (i, s),
                    None => (0, 0),
                };
                self.index = index;
                self.size = size;
            }
        }
        let path = self.dir.join(file_name(today, self.index));
        self.file = Some(OpenOptions::new().create(true).append(true).open(path)?);
        self.day = Some(today);
        self.prune();
        Ok(())
    }

    fn last_file_of(&self, date: Date) -> io::Result<Option<(u32, u64)>> {
        let mut best: Option<(u32, u64)> = None;
        for (d, index, path) in list_log_files(&self.dir)? {
            if d == date && best.is_none_or(|(i, _)| index > i) {
                let size = fs::metadata(&path).map_or(0, |m| m.len());
                best = Some((index, size));
            }
        }
        Ok(best)
    }

    /// Delete the oldest files beyond `max_files`; failures are ignored (best effort).
    fn prune(&self) {
        let Ok(mut files) = list_log_files(&self.dir) else {
            return;
        };
        if files.len() <= self.policy.max_files {
            return;
        }
        files.sort_by_key(|(d, i, _)| (*d, *i));
        let excess = files.len() - self.policy.max_files;
        for (_, _, path) in files.into_iter().take(excess) {
            let _ = fs::remove_file(path);
        }
    }
}

fn file_name(date: Date, index: u32) -> String {
    format!("{PREFIX}{date}.{index}{SUFFIX}")
}

fn parse_file_name(name: &str) -> Option<(Date, u32)> {
    let core = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (date, index) = core.rsplit_once('.')?;
    let mut parts = date.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Some((Date { year, month, day }, index.parse().ok()?))
}

fn list_log_files(dir: &Path) -> io::Result<Vec<(Date, u32, PathBuf)>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Some((date, index)) = entry.file_name().to_str().and_then(parse_file_name) {
            out.push((date, index, entry.path()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_round_trip() {
        let d = Date {
            year: 2026,
            month: 11,
            day: 25,
        };
        assert_eq!(file_name(d, 12), "launcher.2026-11-25.12.log");
        assert_eq!(parse_file_name("launcher.2026-11-25.12.log"), Some((d, 12)));
        assert_eq!(parse_file_name("other.log"), None);
        assert_eq!(parse_file_name("launcher.2026-11-25.x.log"), None);
    }
}
