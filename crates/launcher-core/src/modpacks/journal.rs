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
