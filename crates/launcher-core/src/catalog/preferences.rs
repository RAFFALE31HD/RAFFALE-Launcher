use std::{collections::BTreeMap, fs, io::Read, path::Path};

use serde::{Deserialize, Serialize};

use crate::{error::ErrorCode, fsutil::write_atomic};

const LIMIT: usize = 8 * 1024 * 1024;
const ERROR: ErrorCode = ErrorCode::CatalogPreferencesUnavailable;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Preferences {
    schema_version: u32,
    choices: BTreeMap<String, BTreeMap<String, bool>>,
}

impl Preferences {
    pub fn load(path: &Path) -> Result<Self, ErrorCode> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    schema_version: 1,
                    choices: BTreeMap::new(),
                });
            }
            Err(_) => return Err(ERROR),
        };
        let mut bytes = Vec::new();
        file.take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ERROR)?;
        if bytes.len() > LIMIT {
            return Err(ERROR);
        }
        let preferences: Self = serde_json::from_slice(&bytes).map_err(|_| ERROR)?;
        (preferences.schema_version == 1)
            .then_some(preferences)
            .ok_or(ERROR)
    }

    pub fn get(&self, pack: &str, path: &str) -> Option<bool> {
        self.choices.get(pack)?.get(path).copied()
    }

    pub fn save_choice(
        mut self,
        path: &Path,
        pack: String,
        item: String,
        enabled: bool,
    ) -> Result<Self, ErrorCode> {
        self.choices.entry(pack).or_default().insert(item, enabled);
        let bytes = serde_json::to_vec(&self).map_err(|_| ERROR)?;
        if bytes.len() > LIMIT {
            return Err(ERROR);
        }
        write_atomic(path, &bytes).map_err(|_| ERROR)?;
        Ok(self)
    }
}
