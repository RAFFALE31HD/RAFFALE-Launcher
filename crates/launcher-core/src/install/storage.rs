//! Confined shared artifact destinations and atomic instance inventory records.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

use super::model::{Artifact, Digest, HashVerifier, hex};
use super::{archive::RelativePath, endpoints::Endpoints, model::InstallationRecord};
use sha2::{Digest as _, Sha256};

type DestinationLock = tokio::sync::Mutex<()>;

#[derive(Debug, Clone)]
pub struct Storage {
    root: PathBuf,
    locks: Arc<Mutex<BTreeMap<String, Weak<DestinationLock>>>>,
}

impl Storage {
    pub fn new(root: &Path) -> io::Result<Self> {
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "data root is unavailable",
            ));
        }
        Ok(Self {
            root,
            locks: Arc::default(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn prepare(&self, path: &RelativePath) -> io::Result<PathBuf> {
        self.confined(path, true, false)
    }

    pub fn path(&self, path: &RelativePath) -> io::Result<PathBuf> {
        self.confined(path, false, false)
    }

    pub(crate) fn directory(&self, path: &RelativePath) -> io::Result<PathBuf> {
        self.confined(path, false, true)
    }

    fn confined(&self, path: &RelativePath, create: bool, directory: bool) -> io::Result<PathBuf> {
        let mut result = self.root.clone();
        let mut parts = path.as_str().split('/').peekable();
        while let Some(component) = parts.next() {
            result.push(component);
            let parent = parts.peek().is_some();
            match fs::symlink_metadata(&result) {
                Ok(metadata) => verify_destination(&metadata, parent || directory)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if parent && create {
                        match fs::create_dir(&result) {
                            Ok(()) => {}
                            Err(race) if race.kind() == io::ErrorKind::AlreadyExists => {
                                verify_destination(&fs::symlink_metadata(&result)?, true)?;
                            }
                            Err(other) => return Err(other),
                        }
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(result)
    }

    pub(super) fn destination_lock(&self, path: &RelativePath) -> Arc<DestinationLock> {
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        locks.retain(|_, value| value.strong_count() > 0);
        let slot = locks.entry(path.as_str().to_ascii_lowercase()).or_default();
        if let Some(existing) = slot.upgrade() {
            return existing;
        }
        let lock = Arc::new(DestinationLock::new(()));
        *slot = Arc::downgrade(&lock);
        lock
    }

    /// Load compatible digest evidence for a destination while its lock is held.
    pub(super) fn shared_claim(&self, artifact: &Artifact) -> io::Result<(PathBuf, Vec<Digest>)> {
        use io::Read as _;

        const RECEIPT_LIMIT: u64 = 4096;
        let id = hex(&Sha256::digest(
            artifact.destination.as_str().to_ascii_lowercase(),
        ));
        let receipt = RelativePath::new(&format!("install-work/integrity/{id}.json"))?;
        let path = self.prepare(&receipt)?;
        let mut hashes = artifact.hashes.clone();
        let conflict = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "conflicting shared artifact digests",
            )
        };
        match fs::File::open(&path) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take(RECEIPT_LIMIT + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > RECEIPT_LIMIT {
                    return Err(conflict());
                }
                let previous: Vec<Digest> = serde_json::from_slice(&bytes)?;
                HashVerifier::new(&previous)?;
                for digest in previous {
                    match hashes
                        .iter()
                        .find(|current| current.algorithm() == digest.algorithm())
                    {
                        Some(current) if current != &digest => return Err(conflict()),
                        Some(_) => {}
                        None => hashes.push(digest),
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        hashes.sort_unstable_by_key(|digest| String::from(digest.clone()));
        Ok((path, hashes))
    }

    pub(super) fn save_claim(path: &Path, hashes: &[Digest]) -> io::Result<()> {
        use io::Read as _;

        let bytes = serde_json::to_vec(hashes)?;
        let mut existing = Vec::new();
        if fs::File::open(path).is_ok_and(|file| {
            file.take(bytes.len() as u64 + 1)
                .read_to_end(&mut existing)
                .is_ok()
                && existing == bytes
        }) {
            return Ok(());
        }
        crate::fsutil::write_atomic(path, &bytes)
    }

    pub fn save_record(
        &self,
        record: &InstallationRecord,
        endpoints: &Endpoints,
    ) -> io::Result<()> {
        validate_record(record, &record.instance, endpoints)?;
        let path = self.prepare(&record_path(&record.instance)?)?;
        crate::fsutil::write_atomic(&path, &serde_json::to_vec(record)?)
    }

    pub fn load_record(
        &self,
        instance: &RelativePath,
        endpoints: &Endpoints,
    ) -> io::Result<InstallationRecord> {
        use io::Read as _;
        const RECORD_LIMIT: u64 = 32 * 1024 * 1024;
        let mut bytes = Vec::new();
        let path = self.path(&record_path(instance)?)?;
        fs::File::open(path)?
            .take(RECORD_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > RECORD_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "installation record too large",
            ));
        }
        let record = serde_json::from_slice(&bytes)?;
        validate_record(&record, instance, endpoints)?;
        Ok(record)
    }
}

fn record_path(instance: &RelativePath) -> io::Result<RelativePath> {
    if instance.as_str().contains('/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid instance ID",
        ));
    }
    RelativePath::new(&format!("instances/{instance}/game-install.json"))
}

fn verify_destination(metadata: &fs::Metadata, directory: bool) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "reparse-point installation path",
            ));
        }
    }
    if metadata.file_type().is_symlink()
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe installation destination",
        ));
    }
    Ok(())
}

fn validate_record(
    record: &InstallationRecord,
    instance: &RelativePath,
    endpoints: &Endpoints,
) -> io::Result<()> {
    let mut destinations = BTreeSet::new();
    if record.schema_version != 1
        || &record.instance != instance
        || record.inventory.iter().any(|artifact| {
            artifact.hashes.is_empty()
                || !endpoints.allows(artifact.role, &artifact.source)
                || !destinations.insert(artifact.destination.as_str().to_ascii_lowercase())
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid installation record",
        ));
    }
    Ok(())
}
