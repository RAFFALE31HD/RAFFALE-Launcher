//! Credential-free evidence for processes whose supervisor did not finish.

use std::{
    fs,
    io::{self, Read as _},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    fsutil,
    install::{archive::RelativePath, storage::Storage},
    modpacks::store::ensure_pack_id,
};

const DIRECTORY: &str = "launch-recovery";
const RESTRICTED_DIRECTORY: &str = "restricted-launch-recovery";
const RECORD_LIMIT: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub started: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessObservation {
    Unknown,
    Gone,
    Present(ProcessIdentity),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryRecord {
    schema_version: u32,
    pack_id: String,
    session_id: String,
    boot: Option<String>,
    phase: Phase,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "phase", content = "identity")]
enum Phase {
    Intent,
    Spawned(ProcessIdentity),
}

impl RecoveryRecord {
    pub fn intent(pack_id: &str, session_id: &str, boot: Option<String>) -> Self {
        Self {
            schema_version: 1,
            pack_id: pack_id.to_owned(),
            session_id: session_id.to_owned(),
            boot,
            phase: Phase::Intent,
        }
    }

    #[must_use]
    pub fn with_child(mut self, child: ProcessIdentity) -> Self {
        self.phase = Phase::Spawned(child);
        self
    }

    pub fn can_clear(&self, boot: Option<&str>, observed: ProcessObservation) -> bool {
        if let (Some(previous), Some(now)) = (self.boot.as_deref(), boot) {
            if previous != now {
                return true;
            }
            return matches!(
                (&self.phase, observed),
                (Phase::Spawned(_), ProcessObservation::Gone)
            ) || matches!((&self.phase, observed),
                    (Phase::Spawned(expected), ProcessObservation::Present(actual))
                        if actual.pid == expected.pid && actual.started != expected.started);
        }
        matches!(
            (&self.phase, observed),
            (Phase::Spawned(_), ProcessObservation::Gone)
        )
    }

    pub fn save(&self, root: &Path) -> io::Result<()> {
        self.save_in(root, DIRECTORY)
    }

    pub(crate) fn save_restricted(&self, root: &Path) -> io::Result<()> {
        self.save_in(root, RESTRICTED_DIRECTORY)
    }

    fn save_in(&self, root: &Path, directory: &str) -> io::Result<()> {
        self.validate(&self.pack_id)?;
        let path = Storage::new(root)?.prepare(&record_path_in(directory, &self.pack_id)?)?;
        fsutil::write_atomic(&path, &serde_json::to_vec(self)?)?;
        #[cfg(unix)]
        {
            sync_directory(path.parent().ok_or_else(invalid)?)?;
            sync_directory(root)?;
        }
        Ok(())
    }

    fn validate(&self, pack_id: &str) -> io::Result<()> {
        ensure_pack_id(pack_id)?;
        if self.schema_version != 1
            || self.pack_id != pack_id
            || !valid_marker(&self.session_id)
            || self.boot.as_deref().is_some_and(|boot| !valid_marker(boot))
            || matches!(self.phase, Phase::Spawned(identity) if identity.pid == 0 || identity.started == 0)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn valid_marker(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}

fn record_path_in(directory: &str, pack_id: &str) -> io::Result<RelativePath> {
    ensure_pack_id(pack_id)?;
    RelativePath::new(&format!("{directory}/{pack_id}.json"))
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid game launch recovery evidence",
    )
}

pub(crate) fn clear(root: &Path, pack_id: &str) -> io::Result<()> {
    clear_in(root, pack_id, DIRECTORY)
}

pub(crate) fn clear_restricted(root: &Path, pack_id: &str) -> io::Result<()> {
    clear_in(root, pack_id, RESTRICTED_DIRECTORY)
}

fn clear_in(root: &Path, pack_id: &str, directory: &str) -> io::Result<()> {
    let path = Storage::new(root)?.path(&record_path_in(directory, pack_id)?)?;
    match fs::remove_file(&path) {
        Ok(()) => {
            #[cfg(unix)]
            sync_directory(path.parent().ok_or_else(invalid)?)?;
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}

fn load(root: &Path, pack_id: &str) -> io::Result<Option<RecoveryRecord>> {
    load_in(root, pack_id, DIRECTORY)
}

fn load_in(root: &Path, pack_id: &str, directory: &str) -> io::Result<Option<RecoveryRecord>> {
    let path = Storage::new(root)?.path(&record_path_in(directory, pack_id)?)?;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(RECORD_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > RECORD_LIMIT {
        return Err(invalid());
    }
    let record: RecoveryRecord = serde_json::from_slice(&bytes)?;
    record.validate(pack_id)?;
    Ok(Some(record))
}

pub(crate) fn session_id(root: &Path, pack_id: &str) -> Option<String> {
    load(root, pack_id)
        .ok()
        .flatten()
        .map(|record| record.session_id)
}

pub(crate) fn blocked(root: &Path, pack_id: &str) -> io::Result<bool> {
    blocked_in(root, pack_id, DIRECTORY)
}

pub(crate) fn blocked_restricted(root: &Path, instance: &RelativePath) -> io::Result<bool> {
    blocked_in(root, &restricted_key(instance), RESTRICTED_DIRECTORY)
}

pub(crate) fn restricted_key(instance: &RelativePath) -> String {
    crate::modpacks::release::digest(instance.as_str().as_bytes())
}

fn blocked_in(root: &Path, pack_id: &str, directory: &str) -> io::Result<bool> {
    let Some(record) = load_in(root, pack_id, directory)? else {
        return Ok(false);
    };
    let boot = boot_id();
    let observed = match record.phase {
        Phase::Intent => ProcessObservation::Unknown,
        Phase::Spawned(identity) => observe(identity.pid),
    };
    if record.can_clear(boot.as_deref(), observed) {
        clear_in(root, pack_id, directory)?;
        return Ok(false);
    }
    Ok(true)
}

pub(crate) fn any_blocked(root: &Path) -> io::Result<bool> {
    Ok(any_blocked_in(root, DIRECTORY)? || any_blocked_in(root, RESTRICTED_DIRECTORY)?)
}

fn any_blocked_in(root: &Path, namespace: &str) -> io::Result<bool> {
    let probe = Storage::new(root)?.path(&record_path_in(namespace, "directory-probe")?)?;
    let directory = probe.parent().ok_or_else(invalid)?;
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(pack_id) = name.to_str().and_then(|name| name.strip_suffix(".json"))
            && blocked_in(root, pack_id, namespace)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn boot_id() -> Option<String> {
    #[cfg(target_os = "linux")]
    let raw = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    #[cfg(target_os = "macos")]
    let raw = {
        let output = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "kern.bootsessionuuid"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8(output.stdout).ok()?
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let raw = String::new();
    let id = raw.trim();
    valid_marker(id).then(|| id.to_owned())
}

#[cfg(target_os = "linux")]
pub(crate) fn observe(pid: u32) -> ProcessObservation {
    let Ok(stat) = fs::read(format!("/proc/{pid}/stat")) else {
        return unix_presence::if_missing(pid);
    };
    // proc_pid_stat(5): the command field is parenthesized and can contain spaces or ')'.
    // Field 22 measures process birth in clock ticks since boot, independent of wall time.
    let started = stat
        .iter()
        .rposition(|&byte| byte == b')')
        .and_then(|end| std::str::from_utf8(&stat[end + 1..]).ok())
        .and_then(|fields| fields.split_ascii_whitespace().nth(19))
        .and_then(|ticks| ticks.parse::<u64>().ok())
        .filter(|&ticks| ticks != 0);
    started.map_or(ProcessObservation::Unknown, |started| {
        ProcessObservation::Present(ProcessIdentity { pid, started })
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn observe(pid: u32) -> ProcessObservation {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

    let probe = Pid::from_u32(pid);
    let Ok(mut system) = System::new() else {
        return ProcessObservation::Unknown;
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[probe]),
        true,
        ProcessRefreshKind::nothing(),
    );
    if let Some(process) = system.process(probe) {
        let started = process.start_time();
        if started != 0 {
            return ProcessObservation::Present(ProcessIdentity { pid, started });
        }
    }
    unix_presence::if_missing(pid)
}

#[cfg(unix)]
#[allow(unsafe_code)]
mod unix_presence {
    use super::ProcessObservation;
    use std::io;

    // https://pubs.opengroup.org/onlinepubs/9799919799/functions/kill.html
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }

    pub(super) fn if_missing(pid: u32) -> ProcessObservation {
        const ESRCH: i32 = 3; // Linux and Darwin errno headers.
        let Ok(pid) = i32::try_from(pid) else {
            return ProcessObservation::Unknown;
        };
        // SAFETY: A positive PID and signal zero query process existence without a signal.
        if pid > 0
            && unsafe { kill(pid, 0) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(ESRCH)
        {
            return ProcessObservation::Gone;
        }
        ProcessObservation::Unknown
    }
}

#[cfg(windows)]
pub(crate) use windows_process::observe;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows_process {
    use super::{ProcessIdentity, ProcessObservation};
    use std::{
        ffi::c_void,
        io,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    };

    // https://learn.microsoft.com/windows/win32/procthread/process-security-and-access-rights
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 258;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, timeout: u32) -> u32;
        fn GetProcessTimes(
            handle: *mut c_void,
            creation: *mut [u32; 2],
            exit: *mut [u32; 2],
            kernel: *mut [u32; 2],
            user: *mut [u32; 2],
        ) -> i32;
    }

    pub(crate) fn observe(pid: u32) -> ProcessObservation {
        use ProcessObservation::{Gone, Present, Unknown};

        if pid == 0 {
            return Unknown;
        }
        // SAFETY: The arguments describe a PID query with no inherited handle.
        let handle = unsafe { OpenProcess(SYNCHRONIZE | QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return if io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER) {
                Gone
            } else {
                Unknown
            };
        }
        // SAFETY: OpenProcess returned an owned, non-null kernel handle.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        // SAFETY: The handle remains live and has synchronization access. Zero is a poll.
        match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => return Gone,
            WAIT_TIMEOUT => {}
            _ => return Unknown,
        }
        let (mut created, mut exited, mut kernel, mut user) = ([0; 2], [0; 2], [0; 2], [0; 2]);
        // SAFETY: The live process handle has query access and each output is a writable FILETIME.
        let ok = unsafe {
            GetProcessTimes(
                handle.as_raw_handle(),
                &raw mut created,
                &raw mut exited,
                &raw mut kernel,
                &raw mut user,
            )
        };
        let started = (u64::from(created[1]) << 32) | u64::from(created[0]);
        if ok != 0 && started != 0 {
            Present(ProcessIdentity { pid, started })
        } else {
            Unknown
        }
    }
}
