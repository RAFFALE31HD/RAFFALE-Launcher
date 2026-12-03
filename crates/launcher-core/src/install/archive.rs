//! Portable installation paths and bounded extraction into owned staging.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    io::{self, Cursor, Read, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::fsutil::windows_device;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelativePath(String);

impl RelativePath {
    pub fn new(value: &str) -> io::Result<Self> {
        if value.len() > 4096 || !value.split('/').all(valid_component) {
            return Err(invalid("invalid portable installation path"));
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RelativePath {
    type Error = io::Error;

    fn try_from(value: String) -> io::Result<Self> {
        Self::new(&value)
    }
}

impl From<RelativePath> for String {
    fn from(value: RelativePath) -> Self {
        value.0
    }
}

impl fmt::Display for RelativePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

fn valid_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.starts_with(' ')
        && !value.ends_with([' ', '.'])
        && !windows_device(&value.to_ascii_lowercase())
        && value.bytes().all(|byte| {
            (b' '..=b'~').contains(&byte)
                && !matches!(byte, b'\\' | b':' | b'<' | b'>' | b'"' | b'|' | b'?' | b'*')
        })
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[derive(Debug, Clone, Copy)]
pub struct ArchiveLimits {
    pub entries: usize,
    pub file_bytes: u64,
    pub total_bytes: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            entries: 16_384,
            file_bytes: 128 * 1024 * 1024,
            total_bytes: 512 * 1024 * 1024,
        }
    }
}

#[derive(Default)]
struct PathIndex {
    entries: BTreeMap<String, (String, bool)>,
}

impl PathIndex {
    fn add(&mut self, path: &str, directory: bool) -> io::Result<()> {
        RelativePath::new(path)?;
        for (index, _) in path.match_indices('/') {
            self.insert(&path[..index], true)?;
        }
        self.insert(path, directory)
    }

    fn insert(&mut self, path: &str, directory: bool) -> io::Result<()> {
        let name = path.to_ascii_lowercase();
        if let Some((previous, is_dir)) = self.entries.get(&name) {
            if directory && *is_dir && previous == path {
                return Ok(());
            }
            return Err(invalid("colliding installation paths"));
        }
        self.entries.insert(name, (path.to_owned(), directory));
        Ok(())
    }

    fn contains(&self, path: &str) -> bool {
        self.entries
            .get(&path.to_ascii_lowercase())
            .is_some_and(|(stored, _)| stored == path)
    }
}

/// Verify all archive destinations and sizes, then promote a new native directory.
pub fn extract_native_archive(
    bytes: &[u8],
    destination: &Path,
    excluded_prefixes: &[&str],
    limits: ArchiveLimits,
    cancellation: &CancellationToken,
) -> io::Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    if archive.len() > limits.entries {
        return Err(invalid("archive entry limit exceeded"));
    }
    let mut index = PathIndex::default();
    let mut planned = Vec::new();
    let mut total = 0u64;
    for position in 0..archive.len() {
        check_cancel(cancellation)?;
        let entry = archive.by_index(position)?;
        let directory = entry.is_dir();
        let entry_name = entry.name()?;
        let name = if directory {
            entry_name.strip_suffix('/').unwrap_or(&entry_name)
        } else {
            &entry_name
        };
        if entry.unix_mode().is_some_and(|mode| {
            let kind = mode & 0o170_000;
            !matches!(kind, 0 | 0o040_000 | 0o100_000)
        }) {
            return Err(invalid("unsupported archive entry"));
        }
        index.add(name, directory)?;
        total = total
            .checked_add(entry.size())
            .filter(|size| *size <= limits.total_bytes)
            .ok_or_else(|| invalid("archive expansion limit exceeded"))?;
        if entry.size() > limits.file_bytes {
            return Err(invalid("archive entry size limit exceeded"));
        }
        if !excluded_prefixes.iter().any(|prefix| {
            name == prefix.trim_end_matches('/')
                || name
                    .strip_prefix(prefix.trim_end_matches('/'))
                    .is_some_and(|rest| rest.starts_with('/'))
        }) {
            planned.push((position, name.to_owned(), directory));
        }
    }
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("missing staging parent"))?;
    if destination.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "native output exists",
        ));
    }
    let stage = tempfile::tempdir_in(parent)?;
    for (position, name, directory) in planned {
        check_cancel(cancellation)?;
        let target = stage.path().join(name);
        if directory {
            fs::create_dir_all(target)?;
            continue;
        }
        fs::create_dir_all(target.parent().expect("target beneath stage"))?;
        let mut entry = archive.by_index(position)?;
        let mut output = fs::File::create_new(target)?;
        copy_entry(&mut entry, &mut output, cancellation)?;
        output.sync_all()?;
    }
    check_cancel(cancellation)?;
    fs::rename(stage.path(), destination)?;
    Ok(())
}

fn copy_entry(
    entry: &mut zip::read::ZipFile<'_, Cursor<&[u8]>>,
    output: &mut fs::File,
    cancellation: &CancellationToken,
) -> io::Result<()> {
    let expected = entry.size();
    let mut copied = 0u64;
    let mut buffer = [0u8; 8192];
    loop {
        check_cancel(cancellation)?;
        let count = entry.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        copied = copied
            .checked_add(count as u64)
            .filter(|total| *total <= expected)
            .ok_or_else(|| invalid("archive entry expanded beyond its declared size"))?;
        output.write_all(&buffer[..count])?;
    }
    if copied != expected {
        return Err(invalid("archive entry size mismatch"));
    }
    Ok(())
}

pub(super) fn check_cancel(token: &CancellationToken) -> io::Result<()> {
    if token.is_cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "installation cancelled",
        ));
    }
    Ok(())
}

/// Validate manifest links and return their resolved paths inside the runtime root.
pub fn resolve_runtime_links(
    files: &[&str],
    directories: &[&str],
    links: &[(&str, &str)],
) -> io::Result<BTreeMap<String, String>> {
    let mut index = PathIndex::default();
    for path in directories {
        index.add(path, true)?;
    }
    for path in files {
        index.add(path, false)?;
    }
    let mut raw = BTreeMap::new();
    for &(path, target) in links {
        index.add(path, false)?;
        raw.insert(path.to_owned(), runtime_target(path, target)?);
    }
    let mut resolved = BTreeMap::new();
    for (name, target) in &raw {
        let target = follow_runtime_links(target.clone(), &raw)?;
        if !index.contains(&target)
            || name
                .strip_prefix(&target)
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return Err(invalid("missing or recursive runtime link target"));
        }
        resolved.insert(name.clone(), target);
    }
    Ok(resolved)
}

fn runtime_target(path: &str, target: &str) -> io::Result<String> {
    let mut parent: Vec<_> = path.split('/').collect();
    parent.pop();
    for part in target.split('/') {
        match part {
            ".." => {
                parent
                    .pop()
                    .ok_or_else(|| invalid("runtime link escapes the stage"))?;
            }
            "." => {}
            component if valid_component(component) => parent.push(component),
            _ => return Err(invalid("invalid runtime link target")),
        }
    }
    let resolved = parent.join("/");
    RelativePath::new(&resolved)?;
    Ok(resolved)
}

fn follow_runtime_links(
    mut target: String,
    links: &BTreeMap<String, String>,
) -> io::Result<String> {
    let mut seen = BTreeSet::new();
    loop {
        let candidate = target
            .match_indices('/')
            .map(|(end, _)| end)
            .chain(std::iter::once(target.len()))
            .find_map(|end| links.get(&target[..end]).map(|next| (end, next)));
        let Some((end, next)) = candidate else {
            return Ok(target);
        };
        if !seen.insert(target[..end].to_owned()) {
            return Err(invalid("runtime link cycle"));
        }
        target = format!("{next}{}", &target[end..]);
    }
}
