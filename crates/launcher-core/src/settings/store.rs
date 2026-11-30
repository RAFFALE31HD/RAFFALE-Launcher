//! `settings.json` persistence with atomic writes (FR-015, research R18).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::{SCHEMA_VERSION, Settings};
use crate::error::CoreError;
use crate::fsutil::write_atomic;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsFile {
    schema_version: u32,
    #[serde(flatten)]
    settings: Settings,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionOnly {
    schema_version: u32,
}

#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Never fails: missing → defaults; unreadable or invalid → file renamed
    /// `settings.json.corrupt-<unix secs>` and defaults; newer `schemaVersion` → defaults.
    pub fn load(&self) -> Settings {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Settings::default(),
            Err(err) => {
                tracing::warn!(event = "settings.load_failed", error = %err, "settings unreadable; using defaults");
                self.set_aside();
                return Settings::default();
            }
        };
        match serde_json::from_slice::<VersionOnly>(&bytes) {
            Ok(v) if v.schema_version > SCHEMA_VERSION => {
                tracing::warn!(
                    event = "settings.load_failed",
                    found = v.schema_version,
                    supported = SCHEMA_VERSION,
                    "settings written by a newer launcher; using defaults"
                );
                return Settings::default();
            }
            _ => {}
        }
        match serde_json::from_slice::<SettingsFile>(&bytes) {
            Ok(file) => file.settings,
            Err(err) => {
                tracing::warn!(event = "settings.load_failed", error = %err, "settings invalid; using defaults");
                self.set_aside();
                Settings::default()
            }
        }
    }

    /// Atomic replace: temp file in the same directory, `sync_all`, rename.
    pub fn save(&self, settings: &Settings) -> Result<(), CoreError> {
        let file = SettingsFile {
            schema_version: SCHEMA_VERSION,
            settings: settings.clone(),
        };
        let json = serde_json::to_vec_pretty(&file)?;
        write_atomic(&self.path, &json)?;
        Ok(())
    }

    /// Keep a corrupt file for diagnosis instead of deleting it.
    fn set_aside(&self) {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut name = self.path.file_name().unwrap_or_default().to_owned();
        name.push(format!(".corrupt-{secs}"));
        if let Err(err) = fs::rename(&self.path, self.path.with_file_name(name)) {
            tracing::warn!(error = %err, "could not set the corrupt settings file aside");
        }
    }
}
