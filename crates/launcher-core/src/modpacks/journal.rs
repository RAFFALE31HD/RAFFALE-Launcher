//! Versioned, durable transaction intent for one modpack instance.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    error::ErrorCode,
    install::{archive::RelativePath, platform::CompatibilityMode, storage::Storage},
};

use super::{
    model::deserialize_choices,
    store::{
        INVENTORY_BYTE_LIMIT, MAX_ENTRIES, MAX_EXACT_INTEGER, SCHEMA_VERSION, SHA256_HEX_LEN,
        SHA512_HEX_LEN, Versioned, ensure_pack_id, insert_path, invalid, managed_destination,
        read_bounded, sync_parents, valid_digest, valid_version, write_record,
    },
};

// A transaction can reference both sides of a full replacement. Each side is
// budgeted one inventory's worth of encoded identities and placement data.
pub const JOURNAL_BYTE_LIMIT: usize = 2 * INVENTORY_BYTE_LIMIT;
const TRANSACTION_ENTRY_LIMIT: usize = 2 * MAX_ENTRIES;

/// Each action carries its expected prior file state. The caller validates the
/// concrete action type on both reads and writes and verifies disk state and
/// release evidence before using a recovered action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Journal<A> {
    pub operation_id: u32,
    pub intent: JournalIntent,
    pub pack_id: String,
    pub baseline_generation: Option<u64>,
    pub target: PinnedTarget,
    #[serde(deserialize_with = "deserialize_choices")]
    pub choices: BTreeMap<String, bool>,
    pub compatibility_mode: CompatibilityMode,
    pub preference_write: Option<String>,
    pub actions: Vec<A>,
    pub staged_blobs: Vec<String>,
    #[serde(default)]
    pub prepared_game_generation: Option<String>,
    pub phase: JournalPhase,
    pub last_error: Option<ErrorCode>,
    pub committed_generation: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalIntent {
    Install,
    Update,
    Repair,
    SetOption,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PinnedTarget {
    pub version: String,
    pub catalog_revision: u64,
    pub manifest_digest: String,
    pub evidence_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalPhase {
    Staging,
    PreparingGame,
    Applying,
    Committed,
}

pub fn read_journal<A: DeserializeOwned>(
    storage: &Storage,
    pack_id: &str,
    validate_action: impl FnMut(&A) -> io::Result<()>,
) -> io::Result<Option<Journal<A>>> {
    let path = storage.path(&journal_path(pack_id)?)?;
    let Some(bytes) = read_bounded(&path, JOURNAL_BYTE_LIMIT)? else {
        return Ok(None);
    };
    let envelope: Versioned<Journal<A>> = serde_json::from_slice(&bytes)?;
    if envelope.schema_version != SCHEMA_VERSION {
        return Err(invalid("unsupported transaction journal schema"));
    }
    validate(&envelope.record, pack_id, validate_action)?;
    Ok(Some(envelope.record))
}

pub fn write_journal<A: Serialize>(
    storage: &Storage,
    journal: &Journal<A>,
    validate_action: impl FnMut(&A) -> io::Result<()>,
) -> io::Result<()> {
    validate(journal, &journal.pack_id, validate_action)?;
    write_record(
        storage,
        &journal_path(&journal.pack_id)?,
        journal,
        JOURNAL_BYTE_LIMIT,
    )
}

/// Clear the per-pack record after verified completion, under the instance lock.
pub fn remove_journal(storage: &Storage, pack_id: &str) -> io::Result<()> {
    let path = storage.path(&journal_path(pack_id)?)?;
    match fs::remove_file(&path) {
        Ok(()) => sync_parents(storage, &path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn journal_path(pack_id: &str) -> io::Result<RelativePath> {
    ensure_pack_id(pack_id)?;
    RelativePath::new(&format!("modpack-work/instances/{pack_id}/journal.json"))
}

fn validate<A>(
    journal: &Journal<A>,
    pack_id: &str,
    mut validate_action: impl FnMut(&A) -> io::Result<()>,
) -> io::Result<()> {
    ensure_pack_id(pack_id)?;
    let baseline = journal.baseline_generation.unwrap_or(0);
    let commit = journal.committed_generation;
    if journal.pack_id != pack_id
        || journal.operation_id == 0
        || journal.baseline_generation == Some(0)
        || !valid_version(&journal.target.version)
        || !(1..=MAX_EXACT_INTEGER).contains(&journal.target.catalog_revision)
        || !valid_digest(&journal.target.manifest_digest, SHA256_HEX_LEN)
        || !valid_digest(&journal.target.evidence_id, SHA256_HEX_LEN)
        || journal.choices.len() > MAX_ENTRIES
        || journal
            .preference_write
            .as_ref()
            .is_some_and(|option| !journal.choices.contains_key(option))
        || journal.actions.len() > TRANSACTION_ENTRY_LIMIT
        || journal.staged_blobs.len() > TRANSACTION_ENTRY_LIMIT
        || journal
            .prepared_game_generation
            .as_deref()
            .is_some_and(|digest| !valid_digest(digest, SHA256_HEX_LEN))
        || matches!(
            journal.phase,
            JournalPhase::Applying | JournalPhase::Committed
        ) != journal.prepared_game_generation.is_some()
        || (journal.phase == JournalPhase::Committed) != commit.is_some()
        || commit.is_some_and(|generation| generation <= baseline)
    {
        return Err(invalid("invalid transaction journal"));
    }

    let mut option_paths = BTreeSet::new();
    for path in journal.choices.keys() {
        if managed_destination(path)? != *path || !insert_path(&mut option_paths, path.clone()) {
            return Err(invalid("invalid transaction option identity"));
        }
    }

    let mut staged = BTreeSet::new();
    for blob in &journal.staged_blobs {
        if !valid_digest(blob, SHA512_HEX_LEN) || !staged.insert(blob) {
            return Err(invalid("invalid staged blob identity"));
        }
    }
    journal.actions.iter().try_for_each(&mut validate_action)
}

/// A single durable record replaces the installed inventory atomically. Pending records
/// retain the prior ownership and block use until the exact target can be replayed.
pub(super) mod protected {
    use access_contract::SignedVariant;
    use serde::{Deserialize, Serialize};

    use super::{
        CompatibilityMode, RelativePath, SCHEMA_VERSION, Storage, Versioned, ensure_pack_id,
        invalid, io, read_bounded, valid_digest, write_record,
    };

    // Applying can carry two escaped signed manifests, each bounded by access-contract.
    const RECORD_LIMIT: usize = 2 * 24 * 1024 * 1024;

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(crate) struct Installed {
        pub generation: u64,
        pub release: SignedVariant,
        pub prepared_game_generation: String,
        pub compatibility: CompatibilityMode,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(tag = "state", rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::modpacks) enum State {
        Applying {
            previous: Option<Installed>,
            target: SignedVariant,
            compatibility: CompatibilityMode,
        },
        Active {
            installed: Installed,
        },
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::modpacks) struct Record {
        pub owner: String,
        pub pack_id: String,
        pub state: State,
    }

    pub(in crate::modpacks) fn read(
        storage: &Storage,
        owner: &str,
        pack_id: &str,
    ) -> io::Result<Option<Record>> {
        let path = storage.path(&record_path(owner, pack_id)?)?;
        let Some(bytes) = read_bounded(&path, RECORD_LIMIT)? else {
            return Ok(None);
        };
        let envelope: Versioned<Record> = serde_json::from_slice(&bytes)?;
        if envelope.schema_version != SCHEMA_VERSION
            || envelope.record.owner != owner
            || envelope.record.pack_id != pack_id
        {
            return Err(invalid("invalid protected installation scope"));
        }
        Ok(Some(envelope.record))
    }

    pub(in crate::modpacks) fn write(storage: &Storage, record: &Record) -> io::Result<()> {
        write_record(
            storage,
            &record_path(&record.owner, &record.pack_id)?,
            record,
            RECORD_LIMIT,
        )
    }

    fn record_path(owner: &str, pack_id: &str) -> io::Result<RelativePath> {
        ensure_pack_id(pack_id)?;
        if !valid_digest(owner, 32) {
            return Err(invalid("invalid protected installation owner"));
        }
        RelativePath::new(&format!(
            "restricted-state/{owner}/{pack_id}/installation.json"
        ))
    }
}

/// Protected ownership for shared public instances. Public receipts and journals stay public-only.
pub(crate) mod supplement {
    use access_contract::{ReleaseBinding, TargetKind};
    use serde::{Deserialize, Serialize};

    use super::{
        BTreeSet, RelativePath, SCHEMA_VERSION, Storage, Versioned, ensure_pack_id, fs,
        insert_path, invalid, io, read_bounded, sync_parents, valid_digest, write_record,
    };
    use crate::modpacks::{
        model::Placement,
        store::{INVENTORY_BYTE_LIMIT, MAX_ENTRIES, SHA512_HEX_LEN, managed_destination},
    };

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(crate) struct Record {
        pub owner: String,
        pub binding: ReleaseBinding,
        pub generation: u64,
        pub phase: Phase,
        pub entries: Vec<Entry>,
    }

    #[derive(Deserialize, Serialize, PartialEq, Eq)]
    #[serde(rename_all = "camelCase")]
    pub(crate) enum Phase {
        Applying,
        Active,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(crate) struct Entry {
        pub path: String,
        pub sha512: String,
        pub placement: Placement,
    }

    pub(crate) fn read(storage: &Storage, pack_id: &str) -> io::Result<Option<Record>> {
        let path = storage.path(&relative(pack_id, "placements.json")?)?;
        let Some(bytes) = read_bounded(&path, INVENTORY_BYTE_LIMIT)? else {
            return Ok(None);
        };
        let envelope: Versioned<Record> = serde_json::from_slice(&bytes)?;
        if envelope.schema_version != SCHEMA_VERSION {
            return Err(invalid("unsupported supplement ownership schema"));
        }
        validate(&envelope.record, pack_id)?;
        Ok(Some(envelope.record))
    }

    pub(crate) fn write(storage: &Storage, record: &Record) -> io::Result<()> {
        let pack_id = &record.binding.pack_id;
        validate(record, pack_id)?;
        write_record(
            storage,
            &relative(pack_id, "placements.json")?,
            record,
            INVENTORY_BYTE_LIMIT,
        )
    }

    pub(crate) fn clear(storage: &Storage, pack_id: &str) -> io::Result<()> {
        let path = storage.path(&relative(pack_id, "placements.json")?)?;
        match fs::remove_file(&path) {
            Ok(()) => sync_parents(storage, &path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn relative(pack_id: &str, suffix: &str) -> io::Result<RelativePath> {
        ensure_pack_id(pack_id)?;
        RelativePath::new(&format!("restricted-state/public/{pack_id}/{suffix}"))
    }

    fn validate(record: &Record, pack_id: &str) -> io::Result<()> {
        let mut paths = BTreeSet::new();
        if record.binding.kind != TargetKind::Supplement
            || record.binding.pack_id != pack_id
            || record.binding.validate().is_err()
            || !valid_digest(&record.owner, 32)
            || record.generation == 0
            || record.entries.len() > MAX_ENTRIES
        {
            return Err(invalid("invalid supplement ownership"));
        }
        for entry in &record.entries {
            if !valid_digest(&entry.sha512, SHA512_HEX_LEN)
                || managed_destination(&entry.path)? != entry.path
                || !insert_path(&mut paths, entry.path.clone())
            {
                return Err(invalid("invalid supplement placement"));
            }
        }
        Ok(())
    }
}
