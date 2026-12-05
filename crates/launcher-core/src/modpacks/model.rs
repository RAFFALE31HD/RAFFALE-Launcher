//! Durable ownership and placement for one modpack instance.

use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Deserializer, Serialize, de};

use crate::install::platform::CompatibilityMode;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Inventory {
    pub pack_id: String,
    pub installed_version: Option<String>,
    pub status: InventoryStatus,
    pub generation: u64,
    pub manifest_digest: Option<String>,
    pub release_evidence: Option<String>,
    #[serde(default)]
    pub compatibility_mode: CompatibilityMode,
    pub prepared_game_generation: Option<String>,
    pub entries: Vec<ManagedEntry>,
    #[serde(deserialize_with = "deserialize_choices")]
    pub optional_choices: BTreeMap<String, bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InventoryStatus {
    Complete,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManagedEntry {
    pub path: String,
    /// Last installed digest, including when a player edit is retained.
    pub hash: String,
    pub size: u64,
    /// SHA-512 identity of the verified bytes. The cache may evict the blob.
    pub blob: String,
    pub kind: EntryKind,
    pub placement: Placement,
    pub optional: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Mod,
    Config,
    ResourcePack,
    ShaderPack,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    Active,
    AdjacentDisabled,
    Inactive,
}

pub(super) fn deserialize_choices<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, bool>, D::Error>
where
    D: Deserializer<'de>,
{
    struct Choices;
    impl<'de> de::Visitor<'de> for Choices {
        type Value = BTreeMap<String, bool>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("an object of unique modpack option IDs")
        }

        fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut choices = BTreeMap::new();
            while let Some((path, enabled)) = map.next_entry()? {
                if choices.insert(path, enabled).is_some() {
                    return Err(de::Error::custom("duplicate modpack option"));
                }
            }
            Ok(choices)
        }
    }
    deserializer.deserialize_map(Choices)
}
