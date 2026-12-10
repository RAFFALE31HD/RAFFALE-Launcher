use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};

use crate::{
    ContractError,
    portable_path::{canonical_destination, insert_destination, windows_device},
};

// Match the integer and pack selector boundaries of the public publication contract.
const MAX_EXACT_INTEGER: u64 = (1 << 53) - 1;
const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const MAX_SIGNATURE_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Restricted,
    Supplement,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseBinding {
    pub kind: TargetKind,
    pub pack_id: String,
    pub version: String,
    pub signed_manifest_digest: String,
    pub origin_publication_revision: u64,
    pub public_manifest_digest: Option<String>,
}

impl ReleaseBinding {
    pub fn validate(&self) -> Result<(), ContractError> {
        let valid_base = match (self.kind, self.public_manifest_digest.as_deref()) {
            (TargetKind::Restricted, None) => true,
            (TargetKind::Supplement, Some(hash)) => valid_hash(hash, 64),
            _ => false,
        };
        if valid_pack_id(&self.pack_id)
            && valid_version(&self.version)
            && valid_base
            && valid_sha512(&self.signed_manifest_digest)
            && (1..=MAX_EXACT_INTEGER).contains(&self.origin_publication_revision)
        {
            Ok(())
        } else {
            Err(ContractError::InvalidBinding)
        }
    }

    /// Hash the fixed wire representation of the validated binding.
    pub fn binding_digest(&self) -> Result<String, ContractError> {
        self.validate()?;
        serde_json::to_vec(self)
            .map(|bytes| encode_hex(&Sha256::digest(bytes)))
            .map_err(|_| ContractError::InvalidBinding)
    }
}

pub fn valid_pack_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !windows_device(id)
        && id.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

pub fn valid_version(version: &str) -> bool {
    version.len() <= 64
        && version
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileSide {
    Client,
    Server,
    Both,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProtectedFile {
    pub id: String,
    pub destination: String,
    pub size: u64,
    pub sha512: String,
    pub side: FileSide,
    pub optional: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LoaderKind {
    Fabric,
    Forge,
    Neoforge,
    Quilt,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GameRelease {
    pub minecraft_version: String,
    pub loader: LoaderKind,
    pub loader_version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProtectedManifest {
    pub schema_version: u64,
    pub pack_id: String,
    pub version: String,
    pub kind: TargetKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_manifest_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<GameRelease>,
    pub files: Vec<ProtectedFile>,
}

/// Detached signature and exact manifest bytes bound by the signed publication.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedVariant {
    pub binding: ReleaseBinding,
    pub manifest: String,
    pub signature: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedCard {
    pub descriptor: String,
    pub signature: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardDescriptor {
    pub schema_version: u64,
    pub binding: ReleaseBinding,
    pub name: String,
    pub description: String,
    pub game: GameRelease,
    pub cover_digest: Option<String>,
}

impl std::fmt::Debug for SignedCard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SignedCard").finish_non_exhaustive()
    }
}

impl SignedCard {
    pub fn verify(&self, trusted_key: &str) -> Result<CardDescriptor, ContractError> {
        let bytes = self.descriptor.as_bytes();
        verify_signed_bytes(bytes, &self.signature, trusted_key, &digest(bytes))?;
        let card: CardDescriptor =
            serde_json::from_slice(bytes).map_err(|_| ContractError::InvalidDocument)?;
        card.binding.validate()?;
        if card.schema_version != 1
            || card.binding.kind != TargetKind::Restricted
            || card.name.trim().is_empty()
            || card.name.len() > 128
            || card.description.len() > 4096
            || !valid_version(&card.game.minecraft_version)
            || !valid_version(&card.game.loader_version)
            || card
                .cover_digest
                .as_deref()
                .is_some_and(|hash| !valid_sha512(hash))
        {
            return Err(ContractError::InvalidDocument);
        }
        Ok(card)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrivateIndex {
    pub schema_version: u64,
    pub revision: u64,
    pub predecessor_digest: Option<String>,
    pub releases: Vec<PrivateRelease>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrivateRelease {
    pub kind: TargetKind,
    pub pack_id: String,
    pub version: String,
    pub public_manifest_digest: Option<String>,
    pub advertised: bool,
    pub groups: BTreeSet<String>,
    pub files: BTreeMap<String, BTreeSet<String>>,
    pub variants: Vec<IndexedVariant>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexedVariant {
    pub binding: ReleaseBinding,
    pub file_ids: BTreeSet<String>,
}

impl std::fmt::Debug for PrivateIndex {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PrivateIndex")
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for PrivateRelease {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PrivateRelease")
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for IndexedVariant {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IndexedVariant")
            .finish_non_exhaustive()
    }
}

impl PrivateIndex {
    pub fn verify(
        bytes: &[u8],
        signature: &str,
        trusted_key: &str,
        expected_revision: u64,
        expected_digest: &str,
    ) -> Result<Self, ContractError> {
        verify_signed_bytes(bytes, signature, trusted_key, expected_digest)?;
        let index: Self =
            serde_json::from_slice(bytes).map_err(|_| ContractError::InvalidDocument)?;
        if index.revision != expected_revision {
            return Err(ContractError::InvalidBinding);
        }
        index.validate()?;
        Ok(index)
    }

    pub fn validate(&self) -> Result<(), ContractError> {
        if self.schema_version != 1
            || !(1..=MAX_EXACT_INTEGER).contains(&self.revision)
            || match self.predecessor_digest.as_deref() {
                Some(hash) => self.revision == 1 || !valid_sha512(hash),
                None => self.revision != 1,
            }
        {
            return Err(ContractError::InvalidDocument);
        }
        let mut selectors = BTreeSet::new();
        let mut advertised = BTreeSet::new();
        for release in &self.releases {
            if !selectors.insert((
                release.kind,
                &release.pack_id,
                &release.version,
                &release.public_manifest_digest,
            )) || release.advertised && !advertised.insert((release.kind, &release.pack_id))
            {
                return Err(ContractError::InvalidBinding);
            }
            release.validate(self.revision)?;
        }
        Ok(())
    }
}

impl PrivateRelease {
    fn validate(&self, active_revision: u64) -> Result<(), ContractError> {
        if self.variants.is_empty() || self.kind == TargetKind::Restricted && self.groups.is_empty()
        {
            return Err(ContractError::InvalidDocument);
        }
        let mut file_sets = BTreeSet::new();
        let mut digests = BTreeSet::new();
        for variant in &self.variants {
            let binding = &variant.binding;
            binding.validate()?;
            if binding.kind != self.kind
                || binding.pack_id != self.pack_id
                || binding.version != self.version
                || binding.public_manifest_digest != self.public_manifest_digest
                || binding.origin_publication_revision > active_revision
                || !variant
                    .file_ids
                    .iter()
                    .all(|id| self.files.contains_key(id))
                || !file_sets.insert(&variant.file_ids)
                || !digests.insert(&binding.signed_manifest_digest)
            {
                return Err(ContractError::InvalidBinding);
            }
        }
        Ok(())
    }
}

impl std::fmt::Debug for SignedVariant {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignedVariant")
            .finish_non_exhaustive()
    }
}

impl SignedVariant {
    pub fn verify(&self, trusted_key: &str) -> Result<ProtectedManifest, ContractError> {
        self.binding.validate()?;
        verify_signed_bytes(
            self.manifest.as_bytes(),
            &self.signature,
            trusted_key,
            &self.binding.signed_manifest_digest,
        )?;
        parse_manifest(self.manifest.as_bytes(), &self.binding)
    }
}

/// Decode content already authenticated through a trusted signed binding.
pub fn decode_manifest(
    raw: &[u8],
    binding: &ReleaseBinding,
) -> Result<ProtectedManifest, ContractError> {
    binding.validate()?;
    if raw.len() > MAX_DOCUMENT_BYTES {
        return Err(ContractError::InvalidDocument);
    }
    if digest(raw) != binding.signed_manifest_digest {
        return Err(ContractError::InvalidDigest);
    }
    parse_manifest(raw, binding)
}

fn parse_manifest(
    raw: &[u8],
    binding: &ReleaseBinding,
) -> Result<ProtectedManifest, ContractError> {
    let manifest: ProtectedManifest =
        serde_json::from_slice(raw).map_err(|_| ContractError::InvalidDocument)?;
    if manifest.schema_version != 1
        || manifest.kind != binding.kind
        || manifest.pack_id != binding.pack_id
        || manifest.version != binding.version
        || manifest.public_manifest_digest != binding.public_manifest_digest
    {
        return Err(ContractError::InvalidBinding);
    }
    match (&manifest.kind, &manifest.game) {
        (TargetKind::Restricted, Some(game))
            if valid_version(&game.minecraft_version) && valid_version(&game.loader_version) => {}
        (TargetKind::Supplement, None) => {}
        _ => return Err(ContractError::InvalidDocument),
    }
    validate_files(&manifest.files)?;
    Ok(manifest)
}

pub fn decode_files(raw: &[u8]) -> Result<Vec<ProtectedFile>, ContractError> {
    if raw.len() > MAX_DOCUMENT_BYTES {
        return Err(ContractError::InvalidDocument);
    }
    let files: Vec<ProtectedFile> =
        serde_json::from_slice(raw).map_err(|_| ContractError::InvalidDocument)?;
    validate_files(&files)?;
    Ok(files)
}

fn validate_files(files: &[ProtectedFile]) -> Result<(), ContractError> {
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for file in files {
        let path =
            canonical_destination(&file.destination).ok_or(ContractError::InvalidDocument)?;
        if file.id.is_empty()
            || file.id.len() > 128
            || !file
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || !ids.insert(&file.id)
            || !insert_destination(&mut paths, path)
            || file.size > MAX_EXACT_INTEGER
            || !valid_sha512(&file.sha512)
        {
            return Err(ContractError::InvalidDocument);
        }
    }
    Ok(())
}

fn valid_sha512(value: &str) -> bool {
    valid_hash(value, 128)
}

fn valid_hash(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn digest(bytes: &[u8]) -> String {
    encode_hex(&Sha512::digest(bytes))
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut hash = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hash, "{byte:02x}").expect("writing into a string cannot fail");
    }
    hash
}

pub fn verify_signed_bytes(
    bytes: &[u8],
    signature: &str,
    trusted_key: &str,
    expected_digest: &str,
) -> Result<(), ContractError> {
    if bytes.len() > MAX_DOCUMENT_BYTES || signature.len() > MAX_SIGNATURE_BYTES {
        return Err(ContractError::InvalidDocument);
    }
    if !valid_sha512(expected_digest) || digest(bytes) != expected_digest {
        return Err(ContractError::InvalidDigest);
    }
    let signature = Signature::decode(signature).map_err(|_| ContractError::InvalidSignature)?;
    PublicKey::from_base64(trusted_key)
        .and_then(|key| key.verify(bytes, &signature, false))
        .map_err(|_| ContractError::InvalidSignature)
}
