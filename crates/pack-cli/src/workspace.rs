//! Confined publisher-owned staging and explicit local inputs.

use std::{
    collections::BTreeSet,
    fs::{self, File, Metadata},
    io::{self, Read as _, Write as _},
    path::{Component, Path, PathBuf},
};

use launcher_core::install::archive::RelativePath;

use crate::error::{Error, Result};

const WORKSPACE: &str = "workspace";
const INPUT: &str = "input";

/// A publisher-owned directory. Keep its directory topology stable while working
/// with paths returned to callers for streaming or other filesystem operations.
#[derive(Debug)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// Open an existing workspace and check its existing entries for aliases.
    pub fn open(root: &Path) -> Result<Self> {
        Self::initialize(root, false)
    }

    /// Open or create a workspace whose parent directory already exists.
    pub fn create(root: &Path) -> Result<Self> {
        Self::initialize(root, true)
    }

    fn initialize(root: &Path, create: bool) -> Result<Self> {
        let root = absolute(root, WORKSPACE)?;
        match inspect_explicit(&root, WORKSPACE)? {
            Some(metadata) => require_dir(&metadata, WORKSPACE)?,
            None if create => {
                // A single directory creation requires the checked parent to exist.
                create_directory(&root)?;
            }
            None => return Err(Error::new(WORKSPACE, "workspace directory is missing")),
        }
        check_tree(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a portable path, allowing missing components and leaving disk untouched.
    pub fn path(&self, relative: &str) -> Result<PathBuf> {
        self.resolve(relative, false).map(|(path, _)| path)
    }

    /// Resolve only the declared files, preserving the caller's inventory order.
    pub fn declared_paths<'a>(
        &'a self,
        paths: impl IntoIterator<Item = &'a str> + 'a,
    ) -> impl Iterator<Item = Result<PathBuf>> + 'a {
        paths.into_iter().map(|relative| {
            let (path, metadata) = self.resolve(relative, false)?;
            let metadata =
                metadata.ok_or_else(|| Error::new(WORKSPACE, "declared file is missing"))?;
            require_file(&metadata, WORKSPACE)?;
            Ok(path)
        })
    }

    /// Resolve a portable file destination and create its parent directories.
    pub fn prepare_path(&self, relative: &str) -> Result<PathBuf> {
        let (path, metadata) = self.resolve(relative, true)?;
        if let Some(metadata) = metadata {
            require_file(&metadata, WORKSPACE)?;
        }
        Ok(path)
    }

    pub fn read(&self, relative: &str, limit: usize) -> Result<Vec<u8>> {
        self.optional_read(relative, limit)?
            .ok_or_else(|| Error::new(WORKSPACE, "file is missing"))
    }

    pub fn optional_read(&self, relative: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let (path, metadata) = self.resolve(relative, false)?;
        metadata
            .map(|metadata| read_bounded(open_file(&path, &metadata, WORKSPACE)?, limit, WORKSPACE))
            .transpose()
    }

    pub fn write(&self, relative: &str, bytes: &[u8]) -> Result<()> {
        let path = self.prepare_path(relative)?;
        let parent = path
            .parent()
            .ok_or_else(|| Error::new(WORKSPACE, "file has no parent directory"))?;
        let failure = |_| Error::new(WORKSPACE, "could not stage file");
        let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(failure)?;
        staged.write_all(bytes).map_err(failure)?;
        staged.as_file().sync_all().map_err(failure)?;
        staged
            .persist(path)
            .map_err(|_| Error::new(WORKSPACE, "could not replace staged file"))?;
        Ok(())
    }

    fn resolve(&self, relative: &str, create: bool) -> Result<(PathBuf, Option<Metadata>)> {
        let relative = RelativePath::new(relative)
            .map_err(|_| Error::new(WORKSPACE, "invalid portable path"))?;
        let root = inspect_explicit(&self.root, WORKSPACE)?
            .ok_or_else(|| Error::new(WORKSPACE, "workspace directory is missing"))?;
        require_dir(&root, WORKSPACE)?;

        let mut path = self.root.clone();
        let mut parts = relative.as_str().split('/').peekable();
        while let Some(part) = parts.next() {
            let mut metadata = portable_child(&path, part)?;
            let next = path.join(part);
            if parts.peek().is_none() {
                return Ok((next, metadata));
            }
            if metadata.is_none() && create {
                create_directory(&next)?;
                metadata = portable_child(&path, part)?;
            }
            path = next;
            if let Some(metadata) = metadata {
                require_dir(&metadata, WORKSPACE)?;
            } else if create {
                return Err(Error::new(
                    WORKSPACE,
                    "directory disappeared during creation",
                ));
            } else {
                path.extend(parts);
                return Ok((path, None));
            }
        }
        unreachable!("a portable path has at least one component")
    }
}

/// Resolve an existing, explicit output parent without scanning its unrelated contents.
pub fn staging_parent(path: &Path) -> Result<PathBuf> {
    let path = absolute(path, WORKSPACE)?;
    let metadata = inspect_explicit(&path, WORKSPACE)?
        .ok_or_else(|| Error::new(WORKSPACE, "output parent is missing"))?;
    require_dir(&metadata, WORKSPACE)?;
    Ok(path)
}

/// Open an explicitly selected regular file for streaming outside the workspace.
pub fn open_input(path: &Path) -> Result<File> {
    let path = absolute(path, INPUT)?;
    let metadata =
        inspect_explicit(&path, INPUT)?.ok_or_else(|| Error::new(INPUT, "file is missing"))?;
    open_file(&path, &metadata, INPUT)
}

pub fn read_input(path: &Path, limit: usize) -> Result<Vec<u8>> {
    read_bounded(open_input(path)?, limit, INPUT)
}

fn absolute(path: &Path, stage: &'static str) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(Error::new(stage, "path is empty"));
    }
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else if matches!(
        path.components().next(),
        Some(Component::Prefix(_) | Component::RootDir)
    ) {
        return Err(Error::new(stage, "path is not fully qualified"));
    } else {
        std::env::current_dir()
            .map_err(|_| Error::new(stage, "could not locate current directory"))?
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                return Err(Error::new(stage, "parent traversal is not allowed"));
            }
            Component::CurDir => (),
            other => normalized.push(other),
        }
    }
    #[cfg(target_os = "macos")]
    for alias in ["/var", "/tmp"] {
        if let Ok(suffix) = normalized.strip_prefix(alias) {
            let system_path = Path::new("/private").join(alias.trim_start_matches('/'));
            if fs::canonicalize(alias).is_ok_and(|actual| actual == system_path) {
                return Ok(system_path.join(suffix));
            }
        }
    }
    Ok(normalized)
}

fn inspect_explicit(path: &Path, stage: &'static str) -> Result<Option<Metadata>> {
    let mut prefix = PathBuf::new();
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        #[cfg(windows)]
        match part {
            Component::Prefix(prefix)
                if matches!(
                    prefix.kind(),
                    std::path::Prefix::DeviceNS(_) | std::path::Prefix::Verbatim(_)
                ) =>
            {
                return Err(Error::new(stage, "device paths are not allowed"));
            }
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                if name.contains(':') || name.ends_with(['.', ' ']) {
                    return Err(Error::new(stage, "aliased path component"));
                }
            }
            _ => (),
        }
        prefix.push(part);
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        let metadata = inspect(&prefix, stage)?;
        if parts.peek().is_none() {
            return Ok(metadata);
        }
        let metadata = metadata.ok_or_else(|| Error::new(stage, "parent directory is missing"))?;
        require_dir(&metadata, stage)?;
    }
    Err(Error::new(stage, "path is unavailable"))
}

fn inspect(path: &Path, stage: &'static str) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            require_safe(&metadata, stage)?;
            Ok(Some(metadata))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Error::new(stage, "could not inspect path")),
    }
}

fn require_safe(metadata: &Metadata, stage: &'static str) -> Result<()> {
    let unsafe_entry = || Error::new(stage, "links, aliases and special files are not allowed");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(unsafe_entry());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.is_file() && metadata.nlink() != 1 {
            return Err(unsafe_entry());
        }
    }
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(unsafe_entry());
    }
    Ok(())
}

fn require_dir(metadata: &Metadata, stage: &'static str) -> Result<()> {
    if metadata.is_dir() {
        Ok(())
    } else {
        Err(Error::new(stage, "expected a directory"))
    }
}

fn require_file(metadata: &Metadata, stage: &'static str) -> Result<()> {
    if metadata.is_file() {
        Ok(())
    } else {
        Err(Error::new(stage, "expected a regular file"))
    }
}

fn open_file(path: &Path, metadata: &Metadata, stage: &'static str) -> Result<File> {
    require_file(metadata, stage)?;
    let failure = |_| Error::new(stage, "could not open file");
    let file = File::open(path).map_err(failure)?;
    let opened = file.metadata().map_err(failure)?;
    require_safe(&opened, stage)?;
    require_file(&opened, stage)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if (opened.dev(), opened.ino()) != (metadata.dev(), metadata.ino()) {
            return Err(Error::new(stage, "file changed while opening"));
        }
    }
    Ok(file)
}

fn read_bounded(mut file: File, limit: usize, stage: &'static str) -> Result<Vec<u8>> {
    let too_large = || Error::new(stage, "file exceeds read limit");
    let failure = |_| Error::new(stage, "could not read file");
    let cap = u64::try_from(limit).unwrap_or(u64::MAX);
    if file.metadata().map_err(failure)?.len() > cap {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(cap)
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    if bytes.len() == limit && file.read(&mut [0]).map_err(failure)? != 0 {
        return Err(too_large());
    }
    Ok(bytes)
}

fn create_directory(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = inspect(path, WORKSPACE)?
                .ok_or_else(|| Error::new(WORKSPACE, "directory disappeared during creation"))?;
            require_dir(&metadata, WORKSPACE)
        }
        Err(_) => Err(Error::new(WORKSPACE, "could not create directory")),
    }
}

fn portable_child(parent: &Path, name: &str) -> Result<Option<Metadata>> {
    let mut exact_match = false;
    for entry in directory_entries(parent)? {
        let entry = entry.map_err(|_| directory_error())?;
        let spelling = entry.file_name();
        if spelling.eq_ignore_ascii_case(name) {
            if spelling != name {
                return Err(Error::new(WORKSPACE, "path has a case alias"));
            }
            exact_match = true;
        }
    }
    let metadata = inspect(&parent.join(name), WORKSPACE)?;
    if metadata.is_some() && !exact_match {
        return Err(Error::new(WORKSPACE, "path has a filesystem alias"));
    }
    Ok(metadata)
}

fn check_tree(root: &Path) -> Result<()> {
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let mut names = BTreeSet::new();
        for entry in directory_entries(&directory)? {
            let entry = entry.map_err(|_| directory_error())?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| Error::new(WORKSPACE, "invalid portable name"))?;
            RelativePath::new(name).map_err(|_| Error::new(WORKSPACE, "invalid portable name"))?;
            if !names.insert(name.to_ascii_lowercase()) {
                return Err(Error::new(WORKSPACE, "directory contains case aliases"));
            }
            let path = entry.path();
            let metadata = inspect(&path, WORKSPACE)?
                .ok_or_else(|| Error::new(WORKSPACE, "entry disappeared during inspection"))?;
            if metadata.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

fn directory_entries(path: &Path) -> Result<fs::ReadDir> {
    fs::read_dir(path).map_err(|_| directory_error())
}

fn directory_error() -> Error {
    Error::new(WORKSPACE, "could not inspect directory")
}
