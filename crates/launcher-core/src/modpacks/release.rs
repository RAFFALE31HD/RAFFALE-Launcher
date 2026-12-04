use std::{fs, io::Read, path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    catalog::{Catalog, CatalogSource, Manifest, PackEntry},
    error::{CatalogIssue, ErrorCode},
    fsutil::write_atomic,
    install::{archive::RelativePath, storage::Storage},
};

#[derive(Debug)]
pub(crate) struct Publication {
    pub catalog: Catalog,
    pub body: String,
    pub signature: String,
    pub etag: Option<String>,
}

pub(crate) struct VerifiedManifest {
    pub manifest: Arc<Manifest>,
    bytes: String,
}

impl VerifiedManifest {
    pub(crate) fn verify(bytes: Vec<u8>, sha256: &str) -> Result<Self, CatalogIssue> {
        let manifest = Arc::new(CatalogSource::verify_manifest(&bytes, sha256)?);
        let bytes = String::from_utf8(bytes).map_err(|_| ErrorCode::ManifestInvalid)?;
        Ok(Self { manifest, bytes })
    }

    pub(crate) fn check_binding(&self, entry: &PackEntry) -> Result<(), CatalogIssue> {
        CatalogSource::check_manifest_binding(&self.manifest, entry)
    }
}

#[derive(Clone)]
pub struct VerifiedRelease {
    publication: Arc<Publication>,
    release: Arc<VerifiedManifest>,
    manifest_digest: String,
    source_url: String,
    key_fingerprint: String,
}

impl std::fmt::Debug for VerifiedRelease {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VerifiedRelease")
            .field("pack_id", &self.pack_id())
            .field("version", &self.version())
            .field("catalog_revision", &self.catalog_revision())
            .field("manifest_digest", &self.manifest_digest())
            .finish()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope<Text> {
    schema_version: u32,
    pack_id: Text,
    version: Text,
    catalog_revision: u64,
    manifest_digest: Text,
    catalog: Text,
    signature: Text,
    manifest: Text,
}

impl VerifiedRelease {
    pub(crate) fn new(
        source: &CatalogSource,
        publication: Arc<Publication>,
        release: Arc<VerifiedManifest>,
        manifest_digest: String,
    ) -> Self {
        Self {
            publication,
            release,
            manifest_digest,
            source_url: source.url().as_str().to_owned(),
            key_fingerprint: source.trust_fingerprint().to_owned(),
        }
    }

    pub fn pack_id(&self) -> &str {
        &self.manifest().pack_id
    }

    pub fn version(&self) -> &str {
        &self.manifest().version
    }

    pub fn catalog_revision(&self) -> u64 {
        self.publication.catalog.revision
    }

    pub fn manifest(&self) -> &Manifest {
        &self.release.manifest
    }

    pub fn manifest_digest(&self) -> &str {
        &self.manifest_digest
    }

    pub fn manifest_bytes(&self) -> &[u8] {
        self.release.bytes.as_bytes()
    }

    pub fn catalog_bytes(&self) -> &[u8] {
        self.publication.body.as_bytes()
    }

    pub fn catalog_signature(&self) -> &[u8] {
        self.publication.signature.as_bytes()
    }

    pub(crate) fn matches_trust(&self, source: &CatalogSource) -> bool {
        self.source_url == source.url().as_str()
            && self.key_fingerprint == source.trust_fingerprint()
    }

    /// Atomically save the evidence under the operation's leased data root.
    /// Record the returned ID in the installed or pending release reference.
    pub fn persist(&self, data_root: &Path) -> Result<String, CatalogIssue> {
        let envelope = Envelope {
            schema_version: 1,
            pack_id: self.pack_id(),
            version: self.version(),
            catalog_revision: self.catalog_revision(),
            manifest_digest: self.manifest_digest(),
            catalog: &self.publication.body,
            signature: &self.publication.signature,
            manifest: &self.release.bytes,
        };
        let invalid = ErrorCode::InstallMetadataInvalid;
        let bytes = serde_json::to_vec(&envelope).map_err(|_| invalid)?;
        let id = digest(&bytes);
        let unavailable = ErrorCode::InstallDataUnavailable;
        let storage = Storage::new(data_root).map_err(|_| unavailable)?;
        let path = storage
            .prepare(&evidence_path(&id)?)
            .map_err(|_| unavailable)?;
        let parent = path.parent().ok_or(unavailable)?;
        write_atomic(&path, &bytes).map_err(|_| unavailable)?;
        // Persist the directory entries created by prepare and the final rename.
        #[cfg(unix)]
        for directory in parent.ancestors() {
            fs::File::open(directory)
                .and_then(|file| file.sync_all())
                .map_err(|_| unavailable)?;
            if directory == storage.root() {
                break;
            }
        }
        Ok(id)
    }

    pub(crate) fn load(
        source: &CatalogSource,
        data_root: &Path,
        id: &str,
    ) -> Result<Self, CatalogIssue> {
        let unavailable = ErrorCode::InstallDataUnavailable;
        let invalid = ErrorCode::InstallMetadataInvalid;
        let relative = evidence_path(id)?;
        let storage = Storage::new(data_root).map_err(|_| unavailable)?;
        let path = storage.path(&relative).map_err(|_| unavailable)?;
        let file = fs::File::open(path).map_err(|_| unavailable)?;
        let limit = CatalogSource::RELEASE_EVIDENCE_LIMIT;
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| unavailable)?;
        if bytes.len() > limit {
            return Err(invalid.into());
        }
        if digest(&bytes) != id {
            return Err(ErrorCode::InstallIntegrityFailed.into());
        }
        let record: Envelope<String> = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
        if record.schema_version != 1 {
            return Err(invalid.into());
        }
        let catalog =
            source.verify_catalog(record.catalog.as_bytes(), record.signature.as_bytes())?;
        let entry = catalog
            .packs
            .iter()
            .find(|entry| entry.id == record.pack_id)
            .filter(|entry| {
                catalog.revision == record.catalog_revision
                    && entry.current_version == record.version
                    && entry.manifest.sha256 == record.manifest_digest
            })
            .ok_or(invalid)?;
        let release =
            VerifiedManifest::verify(record.manifest.into_bytes(), &entry.manifest.sha256)?;
        release.check_binding(entry)?;
        let publication = Publication {
            catalog,
            body: record.catalog,
            signature: record.signature,
            etag: None,
        };
        Ok(Self::new(
            source,
            Arc::new(publication),
            Arc::new(release),
            record.manifest_digest,
        ))
    }
}

fn evidence_path(id: &str) -> Result<RelativePath, CatalogIssue> {
    let invalid = ErrorCode::InstallMetadataInvalid;
    if id.len() != 64
        || !id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(invalid.into());
    }
    RelativePath::new(&format!("modpack-work/releases/{id}.json")).map_err(|_| invalid.into())
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
            hex
        })
}
