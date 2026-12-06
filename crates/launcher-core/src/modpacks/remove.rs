//! Recoverable removal that retains files of uncertain ownership.

use std::{
    fs::{self, File, Metadata},
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256, Sha512};

use crate::{
    error::ErrorCode::{
        InstallTargetUnavailable, ModpackConfirmationExpired, ModpackRetentionFailed,
    },
    install::{archive::RelativePath, model::hex, storage::Storage},
    launch::preferences::MEMORY_FILE,
};

use super::{
    error::ModpackError,
    model::{Inventory, InventoryStatus, ManagedEntry, Placement},
    progress::ModpackRetainedFolder,
    store::{
        INVENTORY_BYTE_LIMIT, SCHEMA_VERSION, Versioned, decode_inventory, ensure_pack_id, invalid,
        placement_path, read_bounded, read_inventory, sync_parents, write_record,
    },
};

const RETAINED_ROOT: &str = "retained-instances";
const ID_PREFIX: &str = "retained-";
const ID_RANDOM_BYTES: usize = 16;
// The marker contains only the schema number, short IDs, a u64 and a boolean.
const MARKER_LIMIT: usize = 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Removal {
    pack_id: String,
    retained_id: String,
    generation: u64,
    complete: bool,
}

impl Removal {
    fn directory(&self) -> String {
        format!("{RETAINED_ROOT}/{}", self.retained_id)
    }

    fn folder(&self) -> ModpackRetainedFolder {
        ModpackRetainedFolder {
            pack_id: self.pack_id.clone(),
            retained_id: self.retained_id.clone(),
        }
    }
}

/// The caller holds the data-root lease and the shared instance mutation lock.
pub fn remove(
    storage: &Storage,
    pack_id: &str,
    generation: u64,
) -> Result<ModpackRetainedFolder, ModpackError> {
    ensure_pack_id(pack_id).map_err(|_| ModpackConfirmationExpired)?;
    let active_relative = format!("instances/{pack_id}");
    let active = directory(storage, &active_relative).map_err(|_| ModpackRetentionFailed)?;
    let records = removals(storage).map_err(|_| ModpackRetentionFailed)?;
    let mut matching = records.iter().filter(|record| record.pack_id == pack_id);
    if let Some(pending) = matching.clone().find(|record| !record.complete) {
        if pending.generation != generation {
            return Err(ModpackConfirmationExpired.into());
        }
        if active.is_some() {
            check_generation(storage, pack_id, generation)?;
        }
        return finish(storage, pending, active.as_deref())
            .map_err(|_| ModpackRetentionFailed.into());
    }

    let Some(active) = active else {
        return matching
            .rfind(|record| record.complete && record.generation == generation)
            .map(Removal::folder)
            .ok_or_else(|| ModpackConfirmationExpired.into());
    };
    check_generation(storage, pack_id, generation)?;
    directory(
        storage,
        &format!("modpack-work/instances/{pack_id}/inactive"),
    )
    .map_err(|_| ModpackRetentionFailed)?;
    let record = begin(storage, pack_id, generation).map_err(|_| ModpackRetentionFailed)?;
    finish(storage, &record, Some(&active)).map_err(|_| ModpackRetentionFailed.into())
}

pub fn is_removing(storage: &Storage, pack_id: &str) -> Result<bool, ModpackError> {
    removing_generation(storage, pack_id).map(|generation| generation.is_some())
}

pub fn removing_generation(storage: &Storage, pack_id: &str) -> Result<Option<u64>, ModpackError> {
    ensure_pack_id(pack_id).map_err(|_| InstallTargetUnavailable)?;
    Ok(removals(storage)
        .map_err(|_| ModpackRetentionFailed)?
        .into_iter()
        .find(|record| !record.complete && record.pack_id == pack_id)
        .map(|record| record.generation))
}

pub(super) fn generation_floor(storage: &Storage, pack_id: &str) -> Result<u64, ModpackError> {
    Ok(removals(storage)
        .map_err(|_| ModpackRetentionFailed)?
        .into_iter()
        .filter(|record| record.pack_id == pack_id)
        .map(|record| record.generation)
        .max()
        .unwrap_or(0))
}

pub fn retained(storage: &Storage) -> Result<Vec<ModpackRetainedFolder>, ModpackError> {
    removals(storage)
        .map_err(|_| ModpackRetentionFailed)?
        .into_iter()
        .filter_map(
            |record| match directory(storage, &format!("{}/game", record.directory())) {
                Ok(Some(_)) => Some(Ok(record.folder())),
                Ok(None) => None,
                Err(_) => Some(Err(ModpackRetentionFailed.into())),
            },
        )
        .collect()
}

pub fn open_folder(
    storage: &Storage,
    pack_id: Option<&str>,
    retained_id: Option<&str>,
) -> Result<PathBuf, ModpackError> {
    let path = match (pack_id, retained_id) {
        (Some(pack_id), None) => {
            ensure_pack_id(pack_id).map_err(|_| InstallTargetUnavailable)?;
            format!("instances/{pack_id}")
        }
        (None, Some(id)) if valid_retained_id(id) => {
            let record = read_marker(storage, id)
                .map_err(|_| ModpackRetentionFailed)?
                .ok_or(InstallTargetUnavailable)?;
            directory(storage, &format!("{}/game", record.directory()))
                .map_err(|_| ModpackRetentionFailed)?
                .ok_or(InstallTargetUnavailable)?;
            record.directory()
        }
        _ => return Err(InstallTargetUnavailable.into()),
    };
    directory(storage, &path)
        .map_err(|_| ModpackRetentionFailed)?
        .ok_or_else(|| InstallTargetUnavailable.into())
}

fn check_generation(storage: &Storage, pack_id: &str, generation: u64) -> Result<(), ModpackError> {
    if read_inventory(storage, pack_id)
        .map_err(|_| ModpackRetentionFailed)?
        .is_none_or(|inventory| inventory.generation != generation)
    {
        return Err(ModpackConfirmationExpired.into());
    }
    Ok(())
}

fn begin(storage: &Storage, pack_id: &str, generation: u64) -> io::Result<Removal> {
    let root = storage.root().join(RETAINED_ROOT);
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let root =
        directory(storage, RETAINED_ROOT)?.ok_or_else(|| invalid("retained root is missing"))?;
    let folder = tempfile::Builder::new()
        .prefix(ID_PREFIX)
        .rand_bytes(ID_RANDOM_BYTES)
        .tempdir_in(root)?;
    let retained_id = folder
        .path()
        .file_name()
        .and_then(|id| id.to_str())
        .filter(|id| valid_retained_id(id))
        .ok_or_else(|| invalid("invalid generated retained ID"))?
        .to_owned();
    let record = Removal {
        pack_id: pack_id.into(),
        retained_id,
        generation,
        complete: false,
    };
    // Keep a durable intent before renaming either source directory.
    write_marker(storage, &record)?;
    let _ = folder.keep();
    Ok(record)
}

fn finish(
    storage: &Storage,
    record: &Removal,
    active: Option<&Path>,
) -> io::Result<ModpackRetainedFolder> {
    let recovery = record.directory();
    let game = format!("{recovery}/game");
    let inactive = format!("{recovery}/inactive");
    let work = format!("modpack-work/instances/{}", record.pack_id);
    let source_inactive = directory(storage, &format!("{work}/inactive"))?;
    let record_paths = |file: &str| -> io::Result<_> {
        let source = storage.path(&RelativePath::new(&format!("{work}/{file}"))?)?;
        let saved = storage.path(&RelativePath::new(&format!("{recovery}/{file}"))?)?;
        Ok((source, saved))
    };
    let records = [record_paths("journal.json")?, record_paths(MEMORY_FILE)?];
    let game_destination = directory(storage, &game)?;
    if let Some(active) = active {
        if game_destination.is_some() {
            return Err(invalid("active and retained instance both exist"));
        }
        move_path(storage, active, &storage.root().join(&game))?;
    } else if game_destination.is_none() {
        return Err(invalid("instance is missing during retention"));
    }
    if let Some(source) = source_inactive {
        if directory(storage, &inactive)?.is_some() {
            return Err(invalid("active and retained inactive storage both exist"));
        }
        move_path(storage, &source, &storage.root().join(&inactive))?;
    }
    for (source, saved) in records {
        if source.try_exists()? {
            if saved.try_exists()? {
                return Err(invalid("active and retained instance records both exist"));
            }
            move_path(storage, &source, &saved)?;
        }
    }

    if let Some(inventory) = retained_inventory(storage, record, &game) {
        prune_managed(storage, &inventory, &game, &inactive)?;
    }
    write_marker(
        storage,
        &Removal {
            complete: true,
            ..record.clone()
        },
    )?;
    Ok(record.folder())
}

fn move_path(storage: &Storage, source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)?;
    sync_parents(storage, destination)?;
    sync_parents(storage, source)
}

fn retained_inventory(storage: &Storage, record: &Removal, game: &str) -> Option<Inventory> {
    let relative = RelativePath::new(&format!("{game}/instance.json")).ok()?;
    let path = storage.path(&relative).ok()?;
    let bytes = read_bounded(&path, INVENTORY_BYTE_LIMIT).ok()??;
    let inventory = decode_inventory(&bytes, &record.pack_id).ok()?;
    (inventory.status == InventoryStatus::Complete && inventory.generation == record.generation)
        .then_some(inventory)
}

fn prune_managed(
    storage: &Storage,
    inventory: &Inventory,
    game: &str,
    inactive: &str,
) -> io::Result<()> {
    for entry in &inventory.entries {
        let original = placement_path(&inventory.pack_id, &entry.path, entry.placement)?;
        let (prefix, retained) = if entry.placement == Placement::Inactive {
            (
                format!("modpack-work/instances/{}/inactive", inventory.pack_id),
                inactive,
            )
        } else {
            (format!("instances/{}", inventory.pack_id), game)
        };
        let suffix = original
            .as_str()
            .strip_prefix(&prefix)
            .ok_or_else(|| invalid("invalid retained managed placement"))?;
        let relative = RelativePath::new(&format!("{retained}{suffix}"))?;
        let Ok(path) = storage.path(&relative) else {
            continue;
        };
        if verified_file(storage, &relative, &path, entry) {
            fs::remove_file(&path)?;
            sync_parents(storage, &path)?;
        }
    }
    Ok(())
}

fn verified_file(
    storage: &Storage,
    relative: &RelativePath,
    path: &Path,
    entry: &ManagedEntry,
) -> bool {
    use io::Read as _;

    let verify = || -> io::Result<bool> {
        let before = fs::symlink_metadata(path)?;
        if !before.is_file() || is_redirect(&before) || before.len() != entry.size {
            return Ok(false);
        }
        let mut file = File::open(path)?.take(entry.size + 1);
        if !same_file(&before, &file.get_ref().metadata()?) {
            return Ok(false);
        }
        let mut hash = Sha512::new();
        let mut legacy_hash = (entry.hash != entry.blob).then(Sha256::new);
        let mut buffer = [0; 16 * 1024];
        let mut read = 0;
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            if let Some(legacy_hash) = &mut legacy_hash {
                legacy_hash.update(&buffer[..count]);
            }
            read += count as u64;
        }
        Ok(read == entry.size
            && hex(&hash.finalize()) == entry.blob
            && legacy_hash.is_none_or(|hash| hex(&hash.finalize()) == entry.hash)
            && same_file(&before, &file.get_ref().metadata()?)
            && same_file(&before, &fs::symlink_metadata(storage.path(relative)?)?))
    };
    verify().unwrap_or(false)
}

fn same_file(before: &Metadata, after: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if before.nlink() != 1
            || after.nlink() != 1
            || before.dev() != after.dev()
            || before.ino() != after.ino()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return false;
        }
    }
    after.is_file()
        && !is_redirect(after)
        && before.len() == after.len()
        && before
            .modified()
            .is_ok_and(|time| after.modified().is_ok_and(|actual| actual == time))
}

fn valid_retained_id(id: &str) -> bool {
    id.strip_prefix(ID_PREFIX).is_some_and(|suffix| {
        suffix.len() == ID_RANDOM_BYTES && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

fn marker_path(id: &str) -> io::Result<RelativePath> {
    if !valid_retained_id(id) {
        return Err(invalid("invalid retained ID"));
    }
    RelativePath::new(&format!("{RETAINED_ROOT}/{id}/retained.json"))
}

fn read_marker(storage: &Storage, id: &str) -> io::Result<Option<Removal>> {
    let path = storage.path(&marker_path(id)?)?;
    let Some(bytes) = read_bounded(&path, MARKER_LIMIT)? else {
        return Ok(None);
    };
    let envelope: Versioned<Removal> = serde_json::from_slice(&bytes)?;
    if envelope.schema_version != SCHEMA_VERSION || envelope.record.retained_id != id {
        return Err(invalid("invalid retention marker"));
    }
    ensure_pack_id(&envelope.record.pack_id)?;
    Ok(Some(envelope.record))
}

fn write_marker(storage: &Storage, record: &Removal) -> io::Result<()> {
    write_record(
        storage,
        &marker_path(&record.retained_id)?,
        record,
        MARKER_LIMIT,
    )
}

fn removals(storage: &Storage) -> io::Result<Vec<Removal>> {
    let Some(root) = directory(storage, RETAINED_ROOT)? else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for item in fs::read_dir(root)? {
        let item = item?;
        let name = item.file_name();
        let Some(id) = name.to_str().filter(|name| valid_retained_id(name)) else {
            continue;
        };
        if let Ok(Some(record)) = read_marker(storage, id) {
            found.push((item.metadata()?.modified()?, record));
        }
    }
    found.sort_unstable_by(|(left_time, left), (right_time, right)| {
        (left_time, &left.retained_id).cmp(&(right_time, &right.retained_id))
    });
    Ok(found.into_iter().map(|(_, record)| record).collect())
}

fn directory(storage: &Storage, path: &str) -> io::Result<Option<PathBuf>> {
    let relative = RelativePath::new(path)?;
    let mut resolved = storage.root().to_owned();
    let metadata = fs::symlink_metadata(&resolved)?;
    if !metadata.is_dir() || is_redirect(&metadata) {
        return Err(invalid("unsafe data root directory"));
    }
    for component in relative.as_str().split('/') {
        resolved.push(component);
        match fs::symlink_metadata(&resolved) {
            Ok(metadata) if metadata.is_dir() && !is_redirect(&metadata) => {}
            Ok(_) => return Err(invalid("unsafe instance directory")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    Ok(Some(resolved))
}

fn is_redirect(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}
