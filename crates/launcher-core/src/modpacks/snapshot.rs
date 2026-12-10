//! Manifest inputs and confined, read-only observations for the modpack planner.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata},
    io::{self, Read as _},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest as _, Sha256, Sha512};
use thiserror::Error;

use crate::{
    catalog::{FileHashes, ManagedFile, Manifest, Side},
    install::{
        archive::RelativePath,
        model::{Digest, HashAlgorithm, hex},
        storage::Storage,
    },
};

pub use super::model::Placement;
use super::{
    diff::{Baseline, FileIdentity, Observation, Observations, PlanError, PriorState},
    store::{ensure_pack_id, managed_destination, placement_path, valid_version},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "DestinationFields", into = "DestinationFields")]
pub struct Destination {
    logical: String,
    placement: Placement,
}

impl Ord for Destination {
    fn cmp(&self, other: &Self) -> Ordering {
        (&self.logical, self.placement as u8).cmp(&(&other.logical, other.placement as u8))
    }
}

impl PartialOrd for Destination {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DestinationFields {
    logical: String,
    placement: Placement,
}

impl TryFrom<DestinationFields> for Destination {
    type Error = PlanError;

    fn try_from(fields: DestinationFields) -> Result<Self, Self::Error> {
        Self::new(&fields.logical, fields.placement)
    }
}

impl From<Destination> for DestinationFields {
    fn from(destination: Destination) -> Self {
        Self {
            logical: destination.logical,
            placement: destination.placement,
        }
    }
}

impl Destination {
    pub fn new(path: &str, placement: Placement) -> Result<Self, PlanError> {
        let logical = managed_destination(path).map_err(|_| invalid(path))?;
        if placement == Placement::AdjacentDisabled && !adjacent_jar(&logical) {
            return Err(invalid(path));
        }
        Ok(Self { logical, placement })
    }

    pub fn logical_path(&self) -> &str {
        &self.logical
    }

    pub fn canonical_path(&self) -> String {
        self.logical.clone()
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    pub fn relative_path(&self, pack_id: &str) -> io::Result<RelativePath> {
        placement_path(pack_id, &self.logical, self.placement)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum JarDisablePolicy {
    #[default]
    Inactive,
    /// Use only when the exact loader profile ignores adjacent .jar.disabled files.
    Adjacent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadSource {
    Direct { downloads: Vec<String> },
    Archive { index: usize, member: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveInput {
    pub downloads: Vec<String>,
    pub expected: FileIdentity,
    /// Includes declared server-only and disabled members for validating the whole container.
    pub members: BTreeMap<String, FileIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesiredFile {
    pub destination: Destination,
    pub expected: FileIdentity,
    pub source: PayloadSource,
    pub force_overwrite: bool,
}

impl DesiredFile {
    pub fn enabled(&self) -> bool {
        self.destination.placement == Placement::Active
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Desired {
    pack_id: String,
    version: String,
    options: BTreeMap<String, bool>,
    files: BTreeMap<String, DesiredFile>,
    archives: Vec<ArchiveInput>,
}

impl Desired {
    pub fn pack_id(&self) -> &str {
        &self.pack_id
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn options(&self) -> &BTreeMap<String, bool> {
        &self.options
    }

    pub fn files(&self) -> &BTreeMap<String, DesiredFile> {
        &self.files
    }

    pub fn archives(&self) -> &[ArchiveInput] {
        &self.archives
    }
}

/// Normalize the signed manifest, using off-tree storage for disabled files by default.
pub fn normalize(
    manifest: &Manifest,
    choices: &BTreeMap<String, bool>,
) -> Result<Desired, PlanError> {
    normalize_with_jar_policy(manifest, choices, JarDisablePolicy::Inactive)
}

pub fn normalize_with_jar_policy(
    manifest: &Manifest,
    choices: &BTreeMap<String, bool>,
    jar_policy: JarDisablePolicy,
) -> Result<Desired, PlanError> {
    ensure_pack_id(&manifest.pack_id).map_err(|_| invalid(&manifest.pack_id))?;
    if !valid_version(&manifest.version) {
        return Err(invalid(&manifest.version));
    }
    let mut desired = Desired {
        pack_id: manifest.pack_id.clone(),
        version: manifest.version.clone(),
        options: BTreeMap::new(),
        files: BTreeMap::new(),
        archives: Vec::new(),
    };
    let overrides = manifest.overrides.as_ref();
    for file in manifest
        .files
        .iter()
        .chain(overrides.into_iter().flat_map(|o| &o.files))
    {
        if file.side != Side::Server {
            let downloads = file
                .downloads
                .as_ref()
                .filter(|urls| !urls.is_empty())
                .ok_or_else(|| invalid(&file.path))?;
            desired.add_file(
                file,
                identity(file.size, file.hashes.as_ref(), &file.path)?,
                PayloadSource::Direct {
                    downloads: downloads.clone(),
                },
                choices,
                jar_policy,
            )?;
        }
    }
    for archive in overrides.into_iter().flat_map(|o| &o.archives) {
        let index = desired.archives.len();
        let mut members = BTreeMap::new();
        for file in &archive.entries {
            let expected = identity(file.size, file.hashes.as_ref(), &file.path)?;
            if file.side != Side::Server {
                desired.add_file(
                    file,
                    expected.clone(),
                    PayloadSource::Archive {
                        index,
                        member: file.path.clone(),
                    },
                    choices,
                    jar_policy,
                )?;
            }
            if members.insert(file.path.clone(), expected).is_some() {
                return Err(conflict(&file.path));
            }
        }
        desired.archives.push(ArchiveInput {
            downloads: archive.downloads.clone(),
            expected: identity(archive.size, archive.hashes.as_ref(), &manifest.pack_id)?,
            members,
        });
    }
    layout(&Baseline::default(), &desired)?;
    Ok(desired)
}

impl Desired {
    fn add_file(
        &mut self,
        file: &ManagedFile,
        expected: FileIdentity,
        source: PayloadSource,
        choices: &BTreeMap<String, bool>,
        jar_policy: JarDisablePolicy,
    ) -> Result<(), PlanError> {
        let mut destination = Destination::new(&file.path, Placement::Active)?;
        let canonical = destination.canonical_path();
        if file.optional {
            let default = file.default_enabled.ok_or_else(|| invalid(&file.path))?;
            let enabled = choices.get(&canonical).copied().unwrap_or(default);
            self.options.insert(canonical.clone(), enabled);
            if !enabled {
                destination.placement =
                    if jar_policy == JarDisablePolicy::Adjacent && adjacent_jar(&canonical) {
                        Placement::AdjacentDisabled
                    } else {
                        Placement::Inactive
                    };
            }
        }
        let force_overwrite = file.force_overwrite.unwrap_or(false);
        if force_overwrite && !canonical.starts_with("config/") {
            return Err(invalid(&file.path));
        }
        if self
            .files
            .insert(
                canonical,
                DesiredFile {
                    destination,
                    expected,
                    source,
                    force_overwrite,
                },
            )
            .is_some()
        {
            return Err(conflict(&file.path));
        }
        Ok(())
    }
}

fn adjacent_jar(path: &str) -> bool {
    path.strip_prefix("mods/").is_some_and(|name| {
        !name.contains('/')
            && Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
    })
}

fn identity(size: u64, hashes: Option<&FileHashes>, path: &str) -> Result<FileIdentity, PlanError> {
    let Some(FileHashes::Digests(hashes)) = hashes else {
        return Err(invalid(path));
    };
    if hashes.sha512.is_none() && (hashes.sha1.is_none() || hashes.sha256.is_none()) {
        return Err(invalid(path));
    }
    let digests = [
        (HashAlgorithm::Sha1, &hashes.sha1),
        (HashAlgorithm::Sha256, &hashes.sha256),
        (HashAlgorithm::Sha512, &hashes.sha512),
    ]
    .into_iter()
    .filter_map(|(algorithm, hash)| hash.as_deref().map(|hash| Digest::new(algorithm, hash)))
    .collect::<io::Result<_>>()
    .map_err(|_| invalid(path))?;
    Ok(FileIdentity { size, digests })
}

fn invalid(path: &str) -> PlanError {
    PlanError::InvalidInput { path: path.into() }
}

fn conflict(path: &str) -> PlanError {
    PlanError::Conflict { path: path.into() }
}

/// Build the ownership map for physical destinations that must be observed.
pub(super) fn layout(
    baseline: &Baseline,
    desired: &Desired,
) -> Result<BTreeMap<Destination, Option<String>>, PlanError> {
    if baseline.generation.is_none() && !baseline.entries.is_empty() {
        return Err(PlanError::InvalidBaseline);
    }

    let mut old_logical = BTreeSet::new();
    let mut claims = PathClaims::default();
    let mut observed = BTreeMap::new();
    for entry in &baseline.entries {
        let destination = &entry.destination;
        let logical = destination.logical_path();
        if !entry.last_installed.has_strong_digest() || !old_logical.insert(logical) {
            return Err(PlanError::InvalidBaseline);
        }
        claims.add(destination, desired.pack_id())?;
        observed.insert(destination.clone(), Some(logical.into()));
    }
    for file in desired.files.values() {
        let destination = &file.destination;
        claims.add(destination, desired.pack_id())?;
        if file.enabled() || old_logical.contains(destination.logical_path()) {
            observed.entry(destination.clone()).or_insert(None);
        }
    }
    Ok(observed)
}

/// Reserve public logical and physical destinations before touching protected placements.
pub(super) fn check_protected_paths<'a>(
    pack_id: &str,
    baseline: &Baseline,
    desired: Option<&Desired>,
    protected: impl IntoIterator<Item = &'a Destination>,
) -> Result<(), PlanError> {
    let mut claims = PathClaims::default();
    for entry in &baseline.entries {
        claims.add(&entry.destination, pack_id)?;
    }
    if let Some(desired) = desired {
        for file in desired.files.values() {
            claims.add(&file.destination, pack_id)?;
        }
    }
    for destination in protected {
        let logical = destination.logical_path();
        let owner = format!("protected:{logical}");
        let active =
            placement_path(pack_id, logical, Placement::Active).map_err(|_| invalid(logical))?;
        let placed = destination
            .relative_path(pack_id)
            .map_err(|_| invalid(logical))?;
        claims.claim(&active, &owner)?;
        claims.claim(&placed, &owner)?;
    }
    Ok(())
}

#[derive(Default)]
struct PathClaims {
    physical: BTreeMap<String, String>,
}

impl PathClaims {
    fn add(&mut self, destination: &Destination, pack_id: &str) -> Result<(), PlanError> {
        let logical = destination.logical_path();
        // Reserve the active destination even when the declared option is off.
        let active =
            placement_path(pack_id, logical, Placement::Active).map_err(|_| invalid(logical))?;
        let placed = destination
            .relative_path(pack_id)
            .map_err(|_| invalid(logical))?;
        self.claim(&active, logical)?;
        self.claim(&placed, logical)
    }

    fn claim(&mut self, path: &RelativePath, owner: &str) -> Result<(), PlanError> {
        let path = path.as_str();
        if let Some(previous) = self.physical.get(path) {
            return if previous == owner {
                Ok(())
            } else {
                Err(conflict(owner))
            };
        }
        let prefix = format!("{path}/");
        if path
            .match_indices('/')
            .any(|(end, _)| self.physical.contains_key(&path[..end]))
            || self
                .physical
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(key, _)| key.starts_with(&prefix))
        {
            return Err(conflict(owner));
        }
        self.physical.insert(path.into(), owner.into());
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum SnapshotError {
    #[error(transparent)]
    Layout(#[from] PlanError),
    #[error("cannot inspect a confined modpack destination")]
    Storage(#[from] io::Error),
}

/// Read the expected paths under the instance lock without creating any destination.
pub fn observe(
    storage: &Storage,
    pack_id: &str,
    baseline: &Baseline,
    desired: &Desired,
) -> Result<Observations, SnapshotError> {
    if pack_id != desired.pack_id() {
        return Err(PlanError::TargetMismatch.into());
    }

    let mut directories = DirectoryIndex::default();
    layout(baseline, desired)?
        .into_iter()
        .map(|(destination, owner)| {
            let state = inspect(storage, pack_id, &destination, &mut directories)?;
            Ok((destination, Observation { owner, state }))
        })
        .collect()
}

/// Read a fresh precondition before applying or replaying a journaled action.
pub fn observe_state(
    storage: &Storage,
    pack_id: &str,
    destination: &Destination,
) -> Result<PriorState, SnapshotError> {
    inspect(
        storage,
        pack_id,
        destination,
        &mut DirectoryIndex::default(),
    )
}

fn inspect(
    storage: &Storage,
    pack_id: &str,
    destination: &Destination,
    directories: &mut DirectoryIndex,
) -> Result<PriorState, SnapshotError> {
    let relative = destination.relative_path(pack_id)?;
    inspect_relative(storage, &relative, destination.logical_path(), directories)
}

pub(super) fn observe_relative(
    storage: &Storage,
    relative: &RelativePath,
) -> Result<PriorState, SnapshotError> {
    inspect_relative(
        storage,
        relative,
        relative.as_str(),
        &mut DirectoryIndex::default(),
    )
}

fn inspect_relative(
    storage: &Storage,
    relative: &RelativePath,
    logical: &str,
    directories: &mut DirectoryIndex,
) -> Result<PriorState, SnapshotError> {
    require_directory(&fs::symlink_metadata(storage.root())?)?;
    let path = storage.path(relative)?;
    let spelling_exists = directories.check(storage.root(), relative, logical)?;
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) if spelling_exists => metadata,
        Ok(_) => return Err(conflict(logical).into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound && !spelling_exists => {
            return Ok(PriorState::Absent);
        }
        Err(error) => return Err(error.into()),
    };
    require_regular_file(&metadata)?;
    let file = File::open(&path)?;
    verify_open_file(storage, relative, &file, &metadata)?;
    let identity = hash_file(&file, metadata.len())?;
    verify_open_file(storage, relative, &file, &metadata)?;
    Ok(PriorState::File(identity))
}

#[derive(Default)]
struct DirectoryIndex(BTreeMap<PathBuf, BTreeMap<String, Option<String>>>);

impl DirectoryIndex {
    fn check(
        &mut self,
        root: &Path,
        relative: &RelativePath,
        logical: &str,
    ) -> Result<bool, SnapshotError> {
        let mut parent = root.to_path_buf();
        for component in relative.as_str().split('/') {
            if !self.0.contains_key(&parent) {
                require_directory(&fs::symlink_metadata(&parent)?)?;
                let mut names = BTreeMap::new();
                for entry in fs::read_dir(&parent)? {
                    let Ok(name) = entry?.file_name().into_string() else {
                        continue;
                    };
                    let key = name.trim_end_matches([' ', '.']).to_ascii_lowercase();
                    names
                        .entry(key)
                        .and_modify(|value| *value = None)
                        .or_insert(Some(name));
                }
                self.0.insert(parent.clone(), names);
            }
            match self.0[&parent].get(&component.to_ascii_lowercase()) {
                Some(Some(name)) if name == component => parent.push(component),
                Some(_) => return Err(conflict(logical).into()),
                None => return Ok(false),
            }
        }
        Ok(true)
    }
}

fn is_link_like(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        // FILE_ATTRIBUTE_REPARSE_POINT from Win32 File Attribute Constants.
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.is_symlink()
}

fn require_directory(metadata: &Metadata) -> io::Result<()> {
    if metadata.is_dir() && !is_link_like(metadata) {
        Ok(())
    } else {
        Err(changed())
    }
}

fn require_regular_file(metadata: &Metadata) -> io::Result<()> {
    if !metadata.is_file() || is_link_like(metadata) {
        return Err(changed());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.nlink() != 1 {
            return Err(changed());
        }
    }
    Ok(())
}

fn changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "unsafe or changed modpack destination",
    )
}

fn verify_open_file(
    storage: &Storage,
    relative: &RelativePath,
    file: &File,
    expected: &Metadata,
) -> io::Result<()> {
    let path = storage.path(relative)?;
    for actual in [fs::symlink_metadata(path)?, file.metadata()?] {
        require_regular_file(&actual)?;
        if actual.len() != expected.len() || actual.modified()? != expected.modified()? {
            return Err(changed());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            if actual.dev() != expected.dev()
                || actual.ino() != expected.ino()
                || actual.ctime() != expected.ctime()
                || actual.ctime_nsec() != expected.ctime_nsec()
            {
                return Err(changed());
            }
        }
        #[cfg(windows)]
        if actual.created()? != expected.created()? {
            return Err(changed());
        }
    }
    Ok(())
}

fn hash_file(file: &File, size: u64) -> io::Result<FileIdentity> {
    let (mut sha1, mut sha256, mut sha512) = (Sha1::new(), Sha256::new(), Sha512::new());
    let mut stream = file.take(size);
    let mut buffer = [0; 16 * 1024];
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        sha1.update(&buffer[..count]);
        sha256.update(&buffer[..count]);
        sha512.update(&buffer[..count]);
    }
    if stream.limit() != 0 {
        return Err(changed());
    }
    Ok(FileIdentity {
        size,
        digests: vec![
            digest(HashAlgorithm::Sha1, &sha1.finalize())?,
            digest(HashAlgorithm::Sha256, &sha256.finalize())?,
            digest(HashAlgorithm::Sha512, &sha512.finalize())?,
        ],
    })
}

fn digest(algorithm: HashAlgorithm, bytes: &[u8]) -> io::Result<Digest> {
    Digest::new(algorithm, &hex(bytes))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observations_hash_files_and_do_not_create_missing_paths() {
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::new(root.path()).unwrap();
        let destination = Destination::new("mods/payload.jar", Placement::Active).unwrap();
        assert_eq!(
            observe_state(&storage, "demo", &destination).unwrap(),
            PriorState::Absent
        );
        assert!(!root.path().join("instances").exists());

        let file = storage
            .prepare(&destination.relative_path("demo").unwrap())
            .unwrap();
        fs::write(&file, b"original").unwrap();
        let PriorState::File(identity) = observe_state(&storage, "demo", &destination).unwrap()
        else {
            panic!("expected a regular file");
        };
        assert_eq!(identity.size, b"original".len() as u64);
        assert!(
            identity
                .digests
                .contains(&digest(HashAlgorithm::Sha512, &Sha512::digest(b"original")).unwrap())
        );

        fs::write(file, b"modified").unwrap();
        assert_ne!(
            observe_state(&storage, "demo", &destination).unwrap(),
            PriorState::File(identity)
        );
    }

    #[test]
    fn observations_reject_case_aliases_and_wrong_file_kinds() {
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::new(root.path()).unwrap();
        let destination = Destination::new("mods/payload.jar", Placement::Active).unwrap();
        let mods = root.path().join("instances/demo/mods");
        fs::create_dir_all(&mods).unwrap();
        fs::write(mods.join("Payload.jar"), b"unmanaged").unwrap();
        assert!(observe_state(&storage, "demo", &destination).is_err());

        fs::remove_file(mods.join("Payload.jar")).unwrap();
        fs::create_dir(mods.join("payload.jar")).unwrap();
        assert!(observe_state(&storage, "demo", &destination).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn observations_reject_links_in_parents_or_leaves() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let storage = Storage::new(root.path()).unwrap();
        let destination = Destination::new("mods/payload.jar", Placement::Active).unwrap();
        let pack = root.path().join("instances/demo");
        fs::create_dir_all(&pack).unwrap();
        fs::write(outside.path().join("payload.jar"), b"outside").unwrap();

        symlink(outside.path(), pack.join("mods")).unwrap();
        assert!(observe_state(&storage, "demo", &destination).is_err());
        fs::remove_file(pack.join("mods")).unwrap();
        fs::create_dir(pack.join("mods")).unwrap();

        symlink(
            outside.path().join("payload.jar"),
            pack.join("mods/payload.jar"),
        )
        .unwrap();
        assert!(observe_state(&storage, "demo", &destination).is_err());
    }
}
