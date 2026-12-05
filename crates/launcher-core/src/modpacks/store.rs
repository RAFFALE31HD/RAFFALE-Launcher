//! Bounded schema-1 inventory persistence and instance path derivation.

use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read as _, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    fsutil,
    install::{archive::RelativePath, storage::Storage},
};

use super::model::{Inventory, InventoryStatus, Placement};

pub(crate) const SCHEMA_VERSION: u32 = 1;

// Feature 003 publication bounds for the installed manifest projection.
pub const MAX_ENTRIES: usize = 8192;
const MAX_PATH_BYTES: usize = 200;
pub(crate) const MAX_EXACT_INTEGER: u64 = 9_007_199_254_740_991;
pub(crate) const SHA256_HEX_LEN: usize = 64;
pub(crate) const SHA512_HEX_LEN: usize = 128;

// Portable ASCII paths cannot contain any characters JSON needs to escape.
// Allow two paths per entry (ownership and option key), two SHA-512 hex
// strings, a u64 decimal, 128 bytes for field names, enums and separators,
// and 1024 bytes for the envelope and its short identities.
pub const INVENTORY_BYTE_LIMIT: usize =
    MAX_ENTRIES * (2 * MAX_PATH_BYTES + 2 * SHA512_HEX_LEN + 20 + 128) + 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Versioned<T> {
    #[serde(rename = "schemaVersion")]
    pub(super) schema_version: u32,
    #[serde(flatten)]
    pub(super) record: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InventoryProjection {
    pub(crate) schema_version: u32,
    pub(crate) pack_id: String,
    pub(crate) installed_version: Option<String>,
    pub(crate) status: InventoryStatus,
}

pub fn read_inventory(storage: &Storage, pack_id: &str) -> io::Result<Option<Inventory>> {
    let Some(bytes) = read_bounded(
        &storage.path(&inventory_path(pack_id)?)?,
        INVENTORY_BYTE_LIMIT,
    )?
    else {
        return Ok(None);
    };
    decode_inventory(&bytes, pack_id).map(Some)
}

pub fn write_inventory(storage: &Storage, inventory: &Inventory) -> io::Result<()> {
    validate_inventory(inventory, &inventory.pack_id)?;
    write_record(
        storage,
        &inventory_path(&inventory.pack_id)?,
        inventory,
        INVENTORY_BYTE_LIMIT,
    )
}

/// Read the schema-1 catalog fields from validated inventories and legacy records.
pub(crate) fn read_projection(
    storage: &Storage,
    pack_id: &str,
) -> io::Result<Option<InventoryProjection>> {
    let path = storage.path(&inventory_path(pack_id)?)?;
    let bytes = match read_bounded(&path, INVENTORY_BYTE_LIMIT) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(None),
        Err(error) => return Err(error),
    };
    if let Ok(projection) = serde_json::from_slice::<InventoryProjection>(&bytes) {
        return Ok((projection.schema_version == SCHEMA_VERSION
            && projection.pack_id == pack_id
            && projection
                .installed_version
                .as_deref()
                .is_none_or(valid_version))
        .then_some(projection));
    }
    Ok(decode_inventory(&bytes, pack_id)
        .ok()
        .map(|inventory| InventoryProjection {
            schema_version: SCHEMA_VERSION,
            pack_id: inventory.pack_id,
            installed_version: inventory.installed_version,
            status: inventory.status,
        }))
}

pub(super) fn decode_inventory(bytes: &[u8], pack_id: &str) -> io::Result<Inventory> {
    let envelope: Versioned<Inventory> = serde_json::from_slice(bytes)?;
    if envelope.schema_version != SCHEMA_VERSION {
        return Err(invalid("unsupported inventory schema"));
    }
    validate_inventory(&envelope.record, pack_id)?;
    Ok(envelope.record)
}

fn validate_inventory(inventory: &Inventory, pack_id: &str) -> io::Result<()> {
    let version = inventory.installed_version.as_deref();
    let invalid_record = || invalid("invalid modpack inventory");
    if !valid_pack_id(pack_id)
        || inventory.pack_id != pack_id
        || version.is_some_and(|version| !valid_version(version))
        || version.is_some() != (inventory.generation != 0)
        || inventory
            .manifest_digest
            .as_deref()
            .is_some_and(|digest| !valid_digest(digest, SHA256_HEX_LEN))
        || inventory
            .release_evidence
            .as_deref()
            .is_some_and(|digest| !valid_digest(digest, SHA256_HEX_LEN))
        || inventory
            .prepared_game_generation
            .as_deref()
            .is_some_and(|digest| !valid_digest(digest, SHA256_HEX_LEN))
        || (inventory.status == InventoryStatus::Complete
            && (version.is_none()
                || inventory.manifest_digest.is_none()
                || inventory.prepared_game_generation.is_none()))
        || (version.is_none()
            && (!inventory.entries.is_empty() || !inventory.optional_choices.is_empty()))
        || inventory.entries.len() > MAX_ENTRIES
        || inventory.optional_choices.len() > MAX_ENTRIES
    {
        return Err(invalid_record());
    }

    // Canonical destinations and option identities share one collision domain.
    // Active and disabled physical placements have their own collision domain.
    let mut identities = BTreeSet::new();
    let mut placed = BTreeSet::new();
    for entry in &inventory.entries {
        let applied = inventory.optional_choices.get(&entry.path);
        if managed_destination(&entry.path)? != entry.path
            || !insert_path(&mut identities, entry.path.clone())
            || !(valid_digest(&entry.hash, SHA256_HEX_LEN)
                || (valid_digest(&entry.hash, SHA512_HEX_LEN) && entry.hash == entry.blob))
            || !valid_digest(&entry.blob, SHA512_HEX_LEN)
            || entry.size > MAX_EXACT_INTEGER
            || (entry.optional && applied != Some(&(entry.placement == Placement::Active)))
            || (!entry.optional && (applied.is_some() || entry.placement != Placement::Active))
            || !insert_path(
                &mut placed,
                placement_path(pack_id, &entry.path, entry.placement)?.to_string(),
            )
        {
            return Err(invalid_record());
        }
    }
    for (path, enabled) in &inventory.optional_choices {
        if managed_destination(path)? != *path
            || (!identities.contains(path)
                && (*enabled || !insert_path(&mut identities, path.clone())))
        {
            return Err(invalid_record());
        }
    }
    if identities.len() > MAX_ENTRIES {
        return Err(invalid_record());
    }
    Ok(())
}

pub(super) fn insert_path(paths: &mut BTreeSet<String>, path: String) -> bool {
    let child_prefix = format!("{path}/");
    if path
        .match_indices('/')
        .any(|(end, _)| paths.contains(&path[..end]))
        || paths
            .range(child_prefix.clone()..)
            .next()
            .is_some_and(|child| child.starts_with(&child_prefix))
    {
        return false;
    }
    paths.insert(path)
}

/// Return the canonical manifest identity, protecting player and game-owned paths.
pub fn managed_destination(path: &str) -> io::Result<String> {
    const PROTECTED: &[&str] = &[
        "mods/custom",
        "saves",
        "screenshots",
        "options.txt",
        "instance.json",
        "game-install.json",
        "game-install-pending.json",
        "game-natives",
        "resources",
    ];
    if path.len() > MAX_PATH_BYTES {
        return Err(invalid("managed path exceeds publication bounds"));
    }
    RelativePath::new(path)?;
    let path = path.to_ascii_lowercase();
    if PROTECTED.iter().any(|reserved| {
        path == *reserved
            || path
                .strip_prefix(reserved)
                .is_some_and(|tail| tail.starts_with('/'))
            || reserved
                .strip_prefix(&path)
                .is_some_and(|tail| tail.starts_with('/'))
    }) {
        return Err(invalid("managed path overlaps a protected destination"));
    }
    Ok(path)
}

/// Derive a storage-relative path. Resolve it via `Storage::path` or `Storage::prepare`
/// under the instance lock just before touching the filesystem.
pub fn placement_path(pack_id: &str, path: &str, placement: Placement) -> io::Result<RelativePath> {
    let path = managed_destination(path)?;
    ensure_pack_id(pack_id)?;
    let relative = match placement {
        Placement::Active => format!("instances/{pack_id}/{path}"),
        Placement::AdjacentDisabled
            if path.strip_prefix("mods/").is_some_and(|name| {
                !name.contains('/')
                    && Path::new(name)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
            }) =>
        {
            format!("instances/{pack_id}/{path}.disabled")
        }
        Placement::AdjacentDisabled => {
            return Err(invalid("invalid adjacent disabled destination"));
        }
        Placement::Inactive => format!("modpack-work/instances/{pack_id}/inactive/{path}.disabled"),
    };
    RelativePath::new(&relative)
}

fn inventory_path(pack_id: &str) -> io::Result<RelativePath> {
    ensure_pack_id(pack_id)?;
    RelativePath::new(&format!("instances/{pack_id}/instance.json"))
}

pub(crate) fn ensure_pack_id(pack_id: &str) -> io::Result<()> {
    if valid_pack_id(pack_id) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid pack ID",
        ))
    }
}

fn valid_pack_id(id: &str) -> bool {
    id.len() <= 64
        && !fsutil::windows_device(id)
        && id.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

pub(crate) fn valid_version(version: &str) -> bool {
    version.len() <= 64
        && version
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

pub(crate) fn valid_digest(digest: &str, length: usize) -> bool {
    digest.len() == length
        && digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn read_bounded(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid("record is not a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.nlink() != 1 {
            return Err(invalid("record has multiple hard links"));
        }
    }
    if metadata.len() > limit as u64 {
        return Err(invalid("record exceeds serialized size limit"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid("record exceeds serialized size limit"));
    }
    Ok(Some(bytes))
}

pub(super) fn write_record<T: Serialize>(
    storage: &Storage,
    relative: &RelativePath,
    record: &T,
    limit: usize,
) -> io::Result<()> {
    let mut buffer = RecordBuffer {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer(
        &mut buffer,
        &Versioned {
            schema_version: SCHEMA_VERSION,
            record,
        },
    )?;
    let path = storage.prepare(relative)?;
    fsutil::write_atomic(&path, &buffer.bytes)?;
    sync_parents(storage, &path)
}

struct RecordBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for RecordBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(invalid("record exceeds serialized size limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(unix)]
pub(super) fn sync_parents(storage: &Storage, path: &Path) -> io::Result<()> {
    for parent in path.ancestors().skip(1) {
        File::open(parent)?.sync_all()?;
        if parent == storage.root() {
            break;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "same durability helper signature on all targets"
)]
pub(super) fn sync_parents(_storage: &Storage, _path: &Path) -> io::Result<()> {
    Ok(())
}

pub(super) fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
