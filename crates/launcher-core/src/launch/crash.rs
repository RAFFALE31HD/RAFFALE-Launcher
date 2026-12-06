//! Crash report attribution and bounded in-app projections.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::fsutil::windows_device;

use super::console::{MAX_PAGE_BYTES, Sanitizer, sanitize_report};

// Feature 006, research R5.
pub const MAX_REPORT_BYTES: usize = 256 * 1024;
// Bound directory traversal and inventory size, including ineligible entries.
const MAX_INVENTORY_ENTRIES: usize = 1024;
const REPORT_DIRECTORY: &str = "crash-reports";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitOutcome {
    Normal,
    Abnormal,
}

pub fn classify_exit(status: ExitStatus) -> ExitOutcome {
    if status.success() {
        ExitOutcome::Normal
    } else {
        ExitOutcome::Abnormal
    }
}

/// Capture immediately before spawn. An unsafe or unreadable baseline disables attribution.
pub struct CrashBaseline(Option<Baseline>);

struct Baseline {
    instance: PathBuf,
    instance_identity: Identity,
    reports: Option<Inventory>,
}

struct Inventory {
    identity: Identity,
    entries: HashMap<String, Fingerprint>,
}

impl fmt::Debug for CrashBaseline {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CrashBaseline")
            .finish_non_exhaustive()
    }
}

impl CrashBaseline {
    pub fn capture(instance: &Path) -> Self {
        Self(Baseline::capture(instance).ok())
    }

    /// Resolve a unique changed report after an abnormal exit.
    pub fn select(&self) -> Option<CrashCandidate> {
        let baseline = self.0.as_ref()?;
        let directory = baseline.instance.join(REPORT_DIRECTORY);
        let current = inventory(&directory).ok()??;
        if open_confined(&baseline.instance, true).ok()?.identity != baseline.instance_identity
            || baseline
                .reports
                .as_ref()
                .is_some_and(|before| before.identity != current.identity)
        {
            return None;
        }
        let mut changed = current.entries.into_iter().filter(|(name, fingerprint)| {
            fingerprint.links == 1
                && baseline.reports.as_ref().is_none_or(|before| {
                    !before.entries.values().any(|old| {
                        old.identity == fingerprint.identity
                            && old.len == fingerprint.len
                            && old.modified == fingerprint.modified
                    }) && before.entries.get(name) != Some(fingerprint)
                })
        });
        let (name, fingerprint) = changed.next()?;
        if changed.next().is_some() {
            return None;
        }
        let path = directory.join(name);
        let opened = open_confined(&path, false).ok()?;
        if opened.fingerprint().ok()? != fingerprint {
            return None;
        }
        let candidate = CrashCandidate {
            instance: baseline.instance.clone(),
            instance_identity: baseline.instance_identity,
            directory_identity: current.identity,
            path,
            fingerprint,
            file: opened,
        };
        candidate.verify_location().ok()?;
        Some(candidate)
    }
}

impl Baseline {
    fn capture(instance: &Path) -> io::Result<Self> {
        verify_kind(&fs::symlink_metadata(instance)?, true)?;
        let instance = fs::canonicalize(instance)?;
        let opened = open_confined(&instance, true)?;
        let reports = inventory(&instance.join(REPORT_DIRECTORY))?;
        if open_confined(&instance, true)?.identity != opened.identity {
            return Err(changed());
        }
        Ok(Self {
            instance,
            instance_identity: opened.identity,
            reports,
        })
    }
}

fn inventory(directory: &Path) -> io::Result<Option<Inventory>> {
    match fs::symlink_metadata(directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => verify_kind(&result?, true)?,
    }
    let opened = open_confined(directory, true)?;
    let before = opened.fingerprint()?;
    let mut entries = HashMap::new();
    for (index, entry) in fs::read_dir(directory)?.enumerate() {
        if index == MAX_INVENTORY_ENTRIES {
            return Err(changed());
        }
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_report_name(&name) || !entry.file_type()?.is_file() {
            continue;
        }
        let fingerprint = open_confined(&entry.path(), false)?.fingerprint()?;
        entries.insert(name, fingerprint);
    }
    if open_confined(directory, true)?.fingerprint()? != before {
        return Err(changed());
    }
    Ok(Some(Inventory {
        identity: opened.identity,
        entries,
    }))
}

fn valid_report_name(name: &str) -> bool {
    name.starts_with("crash-")
        && Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("txt"))
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        && !windows_device(&name.to_ascii_lowercase())
}

/// Owns the selected file handle and never projects file paths or filesystem errors.
pub struct CrashCandidate {
    instance: PathBuf,
    instance_identity: Identity,
    directory_identity: Identity,
    path: PathBuf,
    fingerprint: Fingerprint,
    file: Opened,
}

impl fmt::Debug for CrashCandidate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CrashCandidate")
            .finish_non_exhaustive()
    }
}

impl CrashCandidate {
    fn verify_location(&self) -> io::Result<()> {
        if open_confined(&self.instance, true)?.identity != self.instance_identity
            || open_confined(&self.instance.join(REPORT_DIRECTORY), true)?.identity
                != self.directory_identity
            || open_confined(&self.path, false)?.fingerprint()? != self.fingerprint
            || self.file.fingerprint()? != self.fingerprint
        {
            return Err(changed());
        }
        Ok(())
    }

    /// Recheck both the path and held handle before and after the bounded read.
    pub fn read(self, sanitizer: &Sanitizer) -> Option<SanitizedReport> {
        self.verify_location().ok()?;
        let limit = MAX_REPORT_BYTES as u64 + 1;
        let expected = usize::try_from(self.fingerprint.len.min(limit)).ok()?;
        let mut raw = Vec::with_capacity(expected);
        (&self.file.handle).take(limit).read_to_end(&mut raw).ok()?;
        self.verify_location().ok()?;
        if raw.len() != expected {
            return None;
        }
        let report = sanitize_report(&raw, MAX_REPORT_BYTES, sanitizer);
        (!report.text.is_empty()).then_some(SanitizedReport {
            text: report.text,
            truncated: report.truncated,
        })
    }
}

/// Immutable sanitized snapshot. Paging never consults the original path again.
pub struct SanitizedReport {
    text: Box<str>,
    truncated: bool,
}

impl fmt::Debug for SanitizedReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SanitizedReport")
            .finish_non_exhaustive()
    }
}

impl SanitizedReport {
    pub(super) fn len(&self) -> usize {
        self.text.len()
    }

    /// The cursor is a UTF-8 byte offset issued by the previous page.
    pub fn page(&self, cursor: Option<u32>) -> Option<ReportPage> {
        let start = cursor.unwrap_or_default() as usize;
        if start >= self.text.len() || !self.text.is_char_boundary(start) {
            return None;
        }
        let mut end = (start + MAX_PAGE_BYTES).min(self.text.len());
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        let next = u32::try_from(end).ok()?;
        Some(ReportPage {
            text: self.text[start..end].to_owned(),
            next_cursor: (end < self.text.len()).then_some(next),
            truncated: self.truncated,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReportPage {
    pub text: String,
    pub next_cursor: Option<u32>,
    pub truncated: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    volume: u64,
    file: u128,
}

#[derive(PartialEq, Eq)]
struct Fingerprint {
    identity: Identity,
    links: u64,
    len: u64,
    modified: SystemTime,
    changed: (i64, i64),
}

struct Opened {
    handle: File,
    directory: bool,
    identity: Identity,
}

impl Opened {
    fn fingerprint(&self) -> io::Result<Fingerprint> {
        let metadata = self.handle.metadata()?;
        verify_kind(&metadata, self.directory)?;
        let (identity, links, changed) = platform::file_info(&self.handle, &metadata)?;
        Ok(Fingerprint {
            identity,
            links,
            len: metadata.len(),
            modified: metadata.modified()?,
            changed,
        })
    }
}

/// Require an exact canonical path on both sides of the open and check the opened handle.
/// The final component is opened without following links, including during replacement races.
fn open_confined(path: &Path, directory: bool) -> io::Result<Opened> {
    let before = fs::symlink_metadata(path)?;
    verify_kind(&before, directory)?;
    if fs::canonicalize(path)? != path {
        return Err(changed());
    }
    let handle = platform::open(path, directory)?;
    let metadata = handle.metadata()?;
    verify_kind(&metadata, directory)?;
    let (identity, _, _) = platform::file_info(&handle, &metadata)?;
    let after = fs::symlink_metadata(path)?;
    verify_kind(&after, directory)?;
    if fs::canonicalize(path)? != path
        || !platform::matches_path_metadata(&metadata, &before)
        || !platform::matches_path_metadata(&metadata, &after)
    {
        return Err(changed());
    }
    Ok(Opened {
        handle,
        directory,
        identity,
    })
}

fn verify_kind(metadata: &Metadata, directory: bool) -> io::Result<()> {
    if platform::is_redirect(metadata)
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(changed());
    }
    Ok(())
}

fn changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "unsafe or changed crash report location",
    )
}

#[cfg(unix)]
mod platform {
    use std::fs::{File, Metadata, OpenOptions};
    use std::io;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;

    use super::Identity;

    // Linux UAPI <asm/fcntl.h> and <asm-generic/fcntl.h>.
    #[cfg(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64")))]
    const O_NOFOLLOW: i32 = 1 << 15;
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86", target_arch = "x86_64", target_arch = "riscv64")
    ))]
    const O_NOFOLLOW: i32 = 1 << 17;
    #[cfg(target_os = "linux")]
    const O_NONBLOCK: i32 = 1 << 11;
    // Apple XNU bsd/sys/fcntl.h.
    #[cfg(target_os = "macos")]
    const O_NOFOLLOW: i32 = 0x0100;
    #[cfg(target_os = "macos")]
    const O_NONBLOCK: i32 = 0x0004;

    pub(super) fn open(path: &Path, _directory: bool) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK)
            .open(path)
    }

    #[allow(clippy::unnecessary_wraps)] // Match the fallible Windows metadata query.
    pub(super) fn file_info(
        _: &File,
        metadata: &Metadata,
    ) -> io::Result<(Identity, u64, (i64, i64))> {
        Ok((
            Identity {
                volume: metadata.dev(),
                file: u128::from(metadata.ino()),
            },
            metadata.nlink(),
            (metadata.ctime(), metadata.ctime_nsec()),
        ))
    }

    pub(super) fn matches_path_metadata(handle: &Metadata, path: &Metadata) -> bool {
        handle.dev() == path.dev() && handle.ino() == path.ino()
    }

    pub(super) fn is_redirect(metadata: &Metadata) -> bool {
        metadata.is_symlink()
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod platform {
    use std::ffi::c_void;
    use std::fs::{File, Metadata, OpenOptions};
    use std::io;
    use std::mem::{MaybeUninit, size_of};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::{AsRawHandle, RawHandle};
    use std::path::Path;

    use super::Identity;

    // https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-createfilew
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    // https://learn.microsoft.com/windows/win32/fileio/file-attribute-constants
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

    // https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-getfileinformationbyhandleex
    const FILE_BASIC_INFO: i32 = 0;
    const FILE_STANDARD_INFO: i32 = 1;
    const FILE_ID_INFO: i32 = 0x12;

    #[repr(C)]
    struct FileBasicInfo {
        creation_time: i64,
        access_time: i64,
        write_time: i64,
        change_time: i64,
        attributes: u32,
    }

    #[repr(C)]
    struct FileStandardInfo {
        allocation_size: i64,
        end_of_file: i64,
        links: u32,
        delete_pending: u8,
        directory: u8,
    }

    #[repr(C)]
    struct FileIdInfo {
        volume: u64,
        file: [u8; 16],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: RawHandle,
            information_class: i32,
            information: *mut c_void,
            size: u32,
        ) -> i32;
    }

    pub(super) fn open(path: &Path, directory: bool) -> io::Result<File> {
        let mut flags = FILE_FLAG_OPEN_REPARSE_POINT;
        if directory {
            flags |= FILE_FLAG_BACKUP_SEMANTICS;
        }
        OpenOptions::new().read(true).custom_flags(flags).open(path)
    }

    pub(super) fn file_info(file: &File, _: &Metadata) -> io::Result<(Identity, u64, (i64, i64))> {
        // SAFETY: These class constants match the corresponding C structures. Each structure
        // contains only integer fields, so every value returned successfully is valid.
        let (id, standard, basic) = unsafe {
            (
                query::<FileIdInfo>(file, FILE_ID_INFO)?,
                query::<FileStandardInfo>(file, FILE_STANDARD_INFO)?,
                query::<FileBasicInfo>(file, FILE_BASIC_INFO)?,
            )
        };
        if standard.delete_pending != 0 || id.file == [0; 16] {
            return Err(super::changed());
        }
        Ok((
            Identity {
                volume: id.volume,
                file: u128::from_ne_bytes(id.file),
            },
            u64::from(standard.links),
            (basic.change_time, 0),
        ))
    }

    unsafe fn query<T>(file: &File, class: i32) -> io::Result<T> {
        let mut output = MaybeUninit::<T>::uninit();
        // SAFETY: The caller provides the ABI-compatible structure for this class. The File
        // keeps the handle live and the output buffer is writable for the supplied length.
        let output_size = u32::try_from(size_of::<T>()).map_err(|_| super::changed())?;
        let success = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                class,
                output.as_mut_ptr().cast(),
                output_size,
            )
        };
        if success == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Success means Win32 initialized the structure for the given class.
        Ok(unsafe { output.assume_init() })
    }

    pub(super) fn matches_path_metadata(handle: &Metadata, path: &Metadata) -> bool {
        handle.creation_time() == path.creation_time()
    }

    pub(super) fn is_redirect(metadata: &Metadata) -> bool {
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
}
