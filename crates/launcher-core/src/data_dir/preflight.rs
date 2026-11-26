//! Checks run before any byte is copied (FR-012; research R10).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use ts_rs::TS;

use crate::error::CoreError;
use crate::fsutil;

/// Minimum extra free space on top of the content size: 100 MiB, or 10 % if larger.
pub const MIN_MARGIN_BYTES: u64 = 100 * 1024 * 1024;

/// Free space at a path, injectable for tests.
pub trait SpaceProbe: Send + Sync {
    fn available_bytes(&self, path: &Path) -> io::Result<u64>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemSpaceProbe;

impl SpaceProbe for SystemSpaceProbe {
    fn available_bytes(&self, path: &Path) -> io::Result<u64> {
        fs4::available_space(path)
    }
}

/// A destination that passed every check (contracts/ipc.md `DataDirCandidate`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DataDirCandidate {
    #[ts(type = "string")]
    pub path: PathBuf,
    #[ts(type = "number")]
    pub content_bytes: u64,
    #[ts(type = "number")]
    pub available_bytes: u64,
}

/// Free space required to move `content_bytes`: content + max(10 %, 100 MiB).
pub fn required_bytes(content_bytes: u64) -> u64 {
    content_bytes.saturating_add((content_bytes / 10).max(MIN_MARGIN_BYTES))
}

/// Validate `target` as the new data directory for content currently in `current`.
/// Leaves the file system unchanged.
pub fn preflight(
    current: &Path,
    target: &Path,
    space: &dyn SpaceProbe,
) -> Result<DataDirCandidate, CoreError> {
    let not_writable = |err: io::Error| CoreError::DataDirNotWritable {
        reason: err.to_string(),
    };
    let current_n = fsutil::normalize(current)?;
    let target_n = fsutil::normalize(target).map_err(not_writable)?;

    if current_n == target_n {
        return Err(CoreError::DataDirSame);
    }
    if target_n.starts_with(&current_n) || current_n.starts_with(&target_n) {
        return Err(CoreError::DataDirNested);
    }
    match fs::metadata(&target_n) {
        Ok(meta) if !meta.is_dir() => {
            return Err(CoreError::DataDirNotWritable {
                reason: "target is not a directory".into(),
            });
        }
        Ok(_) => {
            if fs::read_dir(&target_n)
                .map_err(not_writable)?
                .next()
                .is_some()
            {
                return Err(CoreError::DataDirNotEmpty);
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(not_writable(err)),
    }
    probe_writable(&target_n).map_err(not_writable)?;

    let content = content_bytes(&current_n)?;
    let required = required_bytes(content);
    let probe_at = fsutil::existing_ancestor(&target_n).unwrap_or(&target_n);
    let available = space.available_bytes(probe_at)?;
    if available < required {
        return Err(CoreError::DataDirInsufficientSpace {
            required_bytes: required,
            available_bytes: available,
        });
    }
    Ok(DataDirCandidate {
        path: target.to_path_buf(),
        content_bytes: content,
        available_bytes: available,
    })
}

/// Create (if needed) and write a temporary file in `dir`, then undo every change.
fn probe_writable(dir: &Path) -> io::Result<()> {
    let first_created = dir
        .ancestors()
        .take_while(|p| !p.exists())
        .last()
        .map(Path::to_path_buf);
    fs::create_dir_all(dir)?;
    let result = tempfile::tempfile_in(dir).map(drop);
    if let Some(created) = first_created {
        // Only directories this function just created (and that are empty again) are removed.
        let _ = fs::remove_dir_all(created);
    }
    result
}

/// Total size of regular files under `dir` (0 if it does not exist). Symlinks are not followed.
pub fn content_bytes(dir: &Path) -> io::Result<u64> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err),
    };
    let mut total = 0_u64;
    for entry in entries {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_dir() {
            total = total.saturating_add(content_bytes(&entry.path())?);
        } else if meta.is_file() {
            total = total.saturating_add(meta.len());
        }
    }
    Ok(total)
}
