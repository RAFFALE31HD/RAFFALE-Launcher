use std::{collections::BTreeSet, net::IpAddr};

use serde::Deserialize;

use super::{
    endpoints::valid_payload_url,
    portable_path::{canonical_destination, insert_destination},
    publication::{
        Loader, MAX_EXACT_INTEGER, PackEntry, Reference, check_version, optional, public_access,
        valid_hash, valid_pack_id, valid_version,
    },
    source::digest,
};
use crate::error::{CatalogIssue, ErrorCode};

pub(super) const MANIFEST_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u64,
    pub pack_id: String,
    pub version: String,
    pub minecraft_version: String,
    pub loader: ManifestLoader,
    pub files: Vec<ManagedFile>,
    #[serde(default, deserialize_with = "optional")]
    pub overrides: Option<Overrides>,
    #[serde(default, deserialize_with = "optional")]
    pub java_major: Option<u64>,
    #[serde(default, deserialize_with = "optional")]
    #[serde(rename = "recommendedMemoryMiB")]
    pub recommended_memory_mi_b: Option<u64>,
    #[serde(default, deserialize_with = "optional")]
    pub server_address: Option<ServerAddress>,
    #[serde(default, deserialize_with = "optional")]
    access: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestLoader {
    pub id: Loader,
    pub version: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerAddress {
    pub host: String,
    #[serde(default, deserialize_with = "optional")]
    pub port: Option<u16>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overrides {
    #[serde(default)]
    pub files: Vec<ManagedFile>,
    #[serde(default)]
    pub archives: Vec<Archive>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    pub downloads: Vec<String>,
    pub size: u64,
    #[serde(default, deserialize_with = "optional")]
    pub hashes: Option<FileHashes>,
    pub entries: Vec<ManagedFile>,
    #[serde(default, deserialize_with = "optional")]
    access: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Client,
    Server,
    Both,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManagedFile {
    pub path: String,
    #[serde(default, deserialize_with = "optional")]
    pub downloads: Option<Vec<String>>,
    pub size: u64,
    #[serde(default, deserialize_with = "optional")]
    pub hashes: Option<FileHashes>,
    pub side: Side,
    pub optional: bool,
    #[serde(default, deserialize_with = "optional")]
    pub default_enabled: Option<bool>,
    #[serde(default, deserialize_with = "optional")]
    pub force_overwrite: Option<bool>,
    #[serde(default, deserialize_with = "optional")]
    access: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum FileHashes {
    Digests(Digests),
    Invalid(serde::de::IgnoredAny),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Digests {
    #[serde(default, deserialize_with = "optional")]
    pub sha1: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    pub sha256: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    pub sha512: Option<String>,
}

impl Manifest {
    pub(super) fn validate_identity(&self, entry: &PackEntry) -> Result<(), CatalogIssue> {
        (self.pack_id == entry.id
            && self.version == entry.current_version
            && self.minecraft_version == entry.minecraft_version
            && self.loader.id == entry.loader)
            .then_some(())
            .ok_or_else(|| ErrorCode::ManifestIdentityMismatch.into())
    }

    pub(super) fn client_options(&self) -> impl Iterator<Item = &ManagedFile> {
        self.files
            .iter()
            .chain(self.overrides.iter().flat_map(|overrides| {
                overrides.files.iter().chain(
                    overrides
                        .archives
                        .iter()
                        .flat_map(|archive| &archive.entries),
                )
            }))
            .filter(|file| file.optional && file.side != Side::Server)
    }
}

/// Verify the exact manifest bytes and bind the decoded release to a validated catalog entry.
pub fn validate_manifest_binding(raw: &[u8], pack: &PackEntry) -> Result<Manifest, CatalogIssue> {
    let manifest = decode_referenced_manifest(raw, &pack.manifest)?;
    manifest.validate_identity(pack)?;
    Ok(manifest)
}

pub(super) fn decode_referenced_manifest(
    raw: &[u8],
    reference: &Reference,
) -> Result<Manifest, CatalogIssue> {
    if digest(raw) != reference.sha256 {
        return Err(ErrorCode::ManifestHashMismatch.into());
    }
    decode_manifest(raw)
}

pub fn decode_manifest(raw: &[u8]) -> Result<Manifest, CatalogIssue> {
    use ErrorCode::{ManifestInvalid, ManifestSchemaUnsupported};
    if raw.len() > MANIFEST_LIMIT {
        return Err(ManifestInvalid.into());
    }
    check_version(raw, ManifestInvalid, ManifestSchemaUnsupported)?;
    let manifest: Manifest = serde_json::from_slice(raw).map_err(|_| ManifestInvalid)?;
    validate_access(manifest.access.as_deref())?;
    if !valid_pack_id(&manifest.pack_id)
        || !valid_version(&manifest.version)
        || !valid_version(&manifest.minecraft_version)
        || !valid_version(&manifest.loader.version)
        || [manifest.java_major, manifest.recommended_memory_mi_b]
            .into_iter()
            .flatten()
            .any(|value| !(1..=MAX_EXACT_INTEGER).contains(&value))
        || manifest
            .server_address
            .as_ref()
            .is_some_and(|address| address.port == Some(0) || !valid_host(&address.host))
    {
        return Err(ManifestInvalid.into());
    }
    validate_inventory(&manifest)?;
    Ok(manifest)
}

fn valid_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || (host.len() <= 253
            && host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            }))
}

fn validate_inventory(manifest: &Manifest) -> Result<(), ErrorCode> {
    let mut paths = BTreeSet::new();
    for file in &manifest.files {
        validate_file(file, false, &mut paths)?;
    }
    if let Some(overrides) = &manifest.overrides {
        for file in &overrides.files {
            validate_file(file, false, &mut paths)?;
        }
        for archive in &overrides.archives {
            validate_access(archive.access.as_deref())?;
            validate_size(archive.size)?;
            validate_hashes(archive.hashes.as_ref())?;
            validate_downloads(&archive.downloads)?;
            if archive.entries.is_empty() {
                return Err(ErrorCode::ManifestInvalid);
            }
            for member in &archive.entries {
                validate_file(member, true, &mut paths)?;
            }
        }
    }
    Ok(())
}

fn validate_file(
    file: &ManagedFile,
    archive_member: bool,
    paths: &mut BTreeSet<String>,
) -> Result<(), ErrorCode> {
    validate_access(file.access.as_deref())?;
    validate_size(file.size)?;
    validate_hashes(file.hashes.as_ref())?;
    let path = canonical_destination(&file.path).ok_or(ErrorCode::ManifestUnsafePath)?;
    if paths.len() >= 8192
        || file.default_enabled.is_some() != file.optional
        || (file.force_overwrite == Some(true) && !path.starts_with("config/"))
    {
        return Err(ErrorCode::ManifestInvalid);
    }
    if !insert_destination(paths, path) {
        return Err(ErrorCode::ManifestUnsafePath);
    }
    match (&file.downloads, archive_member) {
        (Some(downloads), false) => validate_downloads(downloads),
        (None, true) => Ok(()),
        _ => Err(ErrorCode::ManifestInvalid),
    }
}

fn validate_size(size: u64) -> Result<(), ErrorCode> {
    (size <= MAX_EXACT_INTEGER)
        .then_some(())
        .ok_or(ErrorCode::ManifestInvalid)
}

fn validate_access(access: Option<&str>) -> Result<(), ErrorCode> {
    public_access(access)
        .then_some(())
        .ok_or(ErrorCode::ManifestRestrictedContent)
}

fn validate_downloads(downloads: &[String]) -> Result<(), ErrorCode> {
    if !(1..=4).contains(&downloads.len()) {
        return Err(ErrorCode::ManifestInvalid);
    }
    if downloads.iter().any(|url| !valid_payload_url(url)) {
        return Err(ErrorCode::ManifestDisallowedOrigin);
    }
    Ok(())
}

fn validate_hashes(hashes: Option<&FileHashes>) -> Result<(), ErrorCode> {
    let FileHashes::Digests(hashes) = hashes.ok_or(ErrorCode::ManifestHashMissing)? else {
        return Err(ErrorCode::ManifestHashInvalid);
    };
    let lengths = [
        (&hashes.sha1, 40),
        (&hashes.sha256, 64),
        (&hashes.sha512, 128),
    ];
    if lengths
        .into_iter()
        .any(|(value, length)| value.as_ref().is_some_and(|hash| !valid_hash(hash, length)))
        || (hashes.sha512.is_none() && !(hashes.sha1.is_some() && hashes.sha256.is_some()))
    {
        return Err(ErrorCode::ManifestHashInvalid);
    }
    Ok(())
}
