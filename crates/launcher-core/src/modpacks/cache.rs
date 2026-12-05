//! Verified content objects and disposable lookup hints under the data root.

use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

use fs4::TryLockError;
use tokio_util::sync::CancellationToken;

use crate::{
    catalog::FileHashes,
    fsutil::write_atomic,
    install::{
        archive::RelativePath,
        download::{Downloader, PayloadHashes},
        model::{Digest, HashAlgorithm},
        storage::Storage,
    },
};

/// Canonical object names and transfer IDs referenced by valid pending journals.
#[derive(Debug, Default, Clone)]
pub struct CachePins {
    pub objects: BTreeSet<String>,
    pub transfers: BTreeSet<String>,
}

/// Keep the lease alive while an operation depends on paths returned by the cache.
#[derive(Debug)]
#[must_use]
pub struct CacheLease {
    _file: File,
}

#[derive(Debug, Clone)]
pub struct Cache {
    storage: Storage,
    downloader: Downloader,
}

impl Cache {
    pub fn new(data_root: &Path, downloader: Downloader) -> io::Result<Self> {
        Ok(Self {
            storage: Storage::new(data_root)?,
            downloader,
        })
    }

    pub async fn hold(&self, token: &CancellationToken) -> io::Result<CacheLease> {
        Ok(CacheLease {
            _file: wait_for_lock(self.open_lock("collection")?, true, token).await?,
        })
    }

    pub async fn acquire(
        &self,
        urls: &[String],
        size: u64,
        hashes: Vec<Digest>,
        token: &CancellationToken,
    ) -> io::Result<PathBuf> {
        let _lease = self.hold(token).await?;
        self.acquire_under_lease(urls, size, hashes, token).await
    }

    pub fn pin_transfers(
        &self,
        urls: &[String],
        size: u64,
        hashes: &[Digest],
        pins: &mut CachePins,
    ) -> io::Result<()> {
        for source in Downloader::payload_sources(urls)? {
            pins.transfers
                .insert(Downloader::payload_transfer_id(&source, size, hashes)?);
        }
        Ok(())
    }

    pub(super) async fn acquire_under_lease(
        &self,
        urls: &[String],
        size: u64,
        hashes: Vec<Digest>,
        token: &CancellationToken,
    ) -> io::Result<PathBuf> {
        self.acquire_observed(urls, size, hashes, token, |_| {})
            .await
    }

    pub(super) async fn acquire_observed(
        &self,
        urls: &[String],
        size: u64,
        hashes: Vec<Digest>,
        token: &CancellationToken,
        mut observe: impl FnMut(u64),
    ) -> io::Result<PathBuf> {
        // Validate the entire signed mirror list before considering the cache or making requests.
        let sources = Downloader::payload_sources(urls)?;
        validate_hashes(&hashes)?;
        let identity = digest(&hashes, HashAlgorithm::Sha512)
            .or_else(|| digest(&hashes, HashAlgorithm::Sha256))
            .expect("validated payload identity");
        // Bound the number of persistent lock files while allowing independent transfers.
        let shard = format!("transfer-{}", &identity.expected()[..1]);
        let _transfer = wait_for_lock(self.open_lock(&shard)?, false, token).await?;
        if let Some(path) = self.find(size, &hashes, token).await? {
            return Ok(path);
        }
        let mut failure = invalid("payload sources exhausted");
        for source in sources {
            cancelled(token)?;
            let id = Downloader::payload_transfer_id(&source, size, &hashes)?;
            let partial = self.path(&format!("cache/transfers/{id}.part"))?;
            let retained = fs::metadata(partial).map_or(0, |entry| entry.len().min(size));
            self.require_space(size - retained)?;
            match self
                .downloader
                .download_payload(&self.storage, &source, size, &hashes, token, &mut observe)
                .await
            {
                Ok((file, digests)) => {
                    let _writer = self.writer(token).await?;
                    if let Some(path) = self.find(size, &hashes, token).await? {
                        fs::remove_file(file)?;
                        return Ok(path);
                    }
                    return self.publish(&file, size, &digests);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
                Err(error) => failure = error,
            }
        }
        Err(failure)
    }

    pub(super) async fn find(
        &self,
        size: u64,
        hashes: &[Digest],
        token: &CancellationToken,
    ) -> io::Result<Option<PathBuf>> {
        validate_hashes(hashes)?;
        cancelled(token)?;
        let mut hashes = hashes.to_vec();
        let canonical = if let Some(signed) = digest(&hashes, HashAlgorithm::Sha512) {
            signed.expected().to_owned()
        } else {
            let sha256 = digest(&hashes, HashAlgorithm::Sha256).expect("validated SHA-256");
            let receipt = self.path(&lookup_name(size, sha256.expected()))?;
            let Some(canonical) = read_hint(&receipt)? else {
                return Ok(None);
            };
            canonical
        };
        let path = self.path(&object_name(&canonical))?;
        if digest(&hashes, HashAlgorithm::Sha512).is_none() {
            hashes.push(Digest::new(HashAlgorithm::Sha512, &canonical)?);
        }
        if Downloader::verify_payload(&path, size, &hashes, token).await? {
            Ok(Some(path))
        } else {
            Ok(None)
        }
    }

    pub(super) async fn writer(&self, token: &CancellationToken) -> io::Result<File> {
        wait_for_lock(self.open_lock("publication")?, false, token).await
    }

    pub(super) fn stage(&self) -> io::Result<tempfile::TempDir> {
        tempfile::tempdir_in(self.directory("staging")?)
    }

    pub(super) fn require_space(&self, required: u64) -> io::Result<()> {
        if required > fs4::available_space(self.storage.root())? {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "insufficient space for verified payload",
            ));
        }
        Ok(())
    }

    pub(super) fn publish(
        &self,
        stage: &Path,
        size: u64,
        hashes: &PayloadHashes,
    ) -> io::Result<PathBuf> {
        let target = self.prepare(&object_name(&hashes.sha512))?;
        fs::rename(stage, &target)?;
        let receipt = self.prepare(&lookup_name(size, &hashes.sha256))?;
        write_atomic(&receipt, hashes.sha512.as_bytes())?;
        Ok(target)
    }

    /// Reclaim up to the requested amount under space pressure. The caller supplies the
    /// complete set of journal references, or passes `None` when ownership is uncertain.
    pub fn collect(&self, bytes_to_free: u64, pins: Option<&CachePins>) -> io::Result<u64> {
        self.collect_with(bytes_to_free, || Ok(pins.cloned()))
    }

    pub(super) fn collect_with(
        &self,
        bytes_to_free: u64,
        pin_snapshot: impl FnOnce() -> io::Result<Option<CachePins>>,
    ) -> io::Result<u64> {
        if bytes_to_free == 0 {
            return Ok(0);
        }
        let lock = self.open_lock("collection")?;
        match fs4::FileExt::try_lock(&lock) {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(0),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        let Some(pins) = pin_snapshot()? else {
            return Ok(0);
        };
        let mut garbage = Vec::new();
        for entry in fs::read_dir(self.directory("files")?)? {
            let entry = entry?;
            if let Some(name) = owned_name(&entry)
                && canonical_name(&name, 128)
                && !pins.objects.contains(&name)
            {
                let path = self.path(&object_name(&name))?;
                let metadata = fs::metadata(&path)?;
                garbage.push((metadata.modified()?, path, metadata.len(), None));
            }
        }
        for entry in fs::read_dir(self.directory("transfers")?)? {
            let entry = entry?;
            if let Some(name) = owned_name(&entry)
                && let Some(id) = name.strip_suffix(".part")
                && canonical_name(id, 64)
                && !pins.transfers.contains(id)
            {
                let path = self.path(&format!("cache/transfers/{name}"))?;
                let validator = self.path(&format!("cache/transfers/{id}.json"))?;
                let metadata = fs::metadata(&path)?;
                garbage.push((metadata.modified()?, path, metadata.len(), Some(validator)));
            }
        }
        garbage.sort_unstable();
        let mut freed = 0u64;
        for (_, path, bytes, validator) in garbage {
            if let Some(validator) = validator {
                remove_if_present(&validator)?;
            }
            fs::remove_file(path)?;
            freed = freed.saturating_add(bytes);
            if freed >= bytes_to_free {
                break;
            }
        }
        for entry in fs::read_dir(self.directory("lookup")?)? {
            let entry = entry?;
            if let Some(name) = owned_name(&entry)
                && let Some((size, sha256)) = name.split_once('-')
                && size.parse::<u64>().is_ok()
                && canonical_name(sha256, 64)
            {
                let receipt = self.path(&format!("cache/lookup/{name}"))?;
                if let Some(canonical) = read_hint(&receipt)?
                    && self.path(&object_name(&canonical))?.is_file()
                {
                    continue;
                }
                fs::remove_file(receipt)?;
            }
        }
        Ok(freed)
    }

    fn open_lock(&self, kind: &str) -> io::Result<File> {
        let path = self.prepare(&format!("cache/{kind}.lock"))?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
    }

    fn directory(&self, name: &str) -> io::Result<PathBuf> {
        let marker = self.prepare(&format!("cache/{name}/.directory"))?;
        Ok(marker.parent().expect("cache subdirectory").to_owned())
    }

    fn path(&self, name: &str) -> io::Result<PathBuf> {
        self.storage.path(&RelativePath::new(name)?)
    }

    fn prepare(&self, name: &str) -> io::Result<PathBuf> {
        self.storage.prepare(&RelativePath::new(name)?)
    }
}

pub fn manifest_digests(hashes: Option<&FileHashes>) -> io::Result<Vec<Digest>> {
    let Some(FileHashes::Digests(hashes)) = hashes else {
        return Err(invalid("missing or invalid payload digests"));
    };
    let digests = [
        (HashAlgorithm::Sha1, hashes.sha1.as_deref()),
        (HashAlgorithm::Sha256, hashes.sha256.as_deref()),
        (HashAlgorithm::Sha512, hashes.sha512.as_deref()),
    ]
    .into_iter()
    .filter_map(|(algorithm, digest)| digest.map(|digest| Digest::new(algorithm, digest)))
    .collect::<io::Result<Vec<_>>>()?;
    validate_hashes(&digests)?;
    Ok(digests)
}

pub(super) fn validate_hashes(hashes: &[Digest]) -> io::Result<()> {
    let sha512 = digest(hashes, HashAlgorithm::Sha512).is_some();
    let sha256 = digest(hashes, HashAlgorithm::Sha256).is_some();
    let sha1 = digest(hashes, HashAlgorithm::Sha1).is_some();
    if sha512 || (sha1 && sha256) {
        Ok(())
    } else {
        Err(invalid("missing strong payload digests"))
    }
}

fn digest(hashes: &[Digest], algorithm: HashAlgorithm) -> Option<&Digest> {
    hashes.iter().find(|digest| digest.algorithm() == algorithm)
}

fn object_name(canonical: &str) -> String {
    format!("cache/files/{canonical}")
}

fn lookup_name(size: u64, sha256: &str) -> String {
    format!("cache/lookup/{size}-{sha256}")
}

fn canonical_name(name: &str, digits: usize) -> bool {
    name.len() == digits
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn read_hint(path: &Path) -> io::Result<Option<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(129).read_to_end(&mut bytes)?;
    Ok(String::from_utf8(bytes)
        .ok()
        .filter(|name| canonical_name(name, 128)))
}

fn owned_name(entry: &fs::DirEntry) -> Option<String> {
    if entry.file_type().ok()?.is_file() {
        entry.file_name().into_string().ok()
    } else {
        None
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

async fn wait_for_lock(file: File, shared: bool, token: &CancellationToken) -> io::Result<File> {
    loop {
        cancelled(token)?;
        let result = if shared {
            fs4::FileExt::try_lock_shared(&file)
        } else {
            fs4::FileExt::try_lock(&file)
        };
        match result {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) => tokio::select! {
                () = token.cancelled() => return Err(interrupted()),
                () = tokio::time::sleep(Duration::from_millis(25)) => {},
            },
        }
    }
}

pub(super) fn cancelled(token: &CancellationToken) -> io::Result<()> {
    if token.is_cancelled() {
        Err(interrupted())
    } else {
        Ok(())
    }
}

pub(super) fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn interrupted() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "installation cancelled")
}
