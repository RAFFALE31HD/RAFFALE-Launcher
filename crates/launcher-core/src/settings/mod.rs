//! Player settings (data-model.md `Settings`): model, persistence and validation.

pub mod service;
pub mod store;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::CoreError;
use crate::memory::MemoryBounds;

pub use self::store::SettingsStore;

/// Current `settings.json` format version (data-model.md `Settings.schemaVersion`).
pub const SCHEMA_VERSION: u32 = 1;

/// Launcher window behavior after the game process starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum GameWindowBehavior {
    #[default]
    KeepVisible,
    Minimize,
    CloseWindow,
}

/// Persisted preferences. `None` means "use the computed default" so defaults follow the machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub data_dir: Option<PathBuf>,
    pub max_memory_mib: Option<u32>,
    #[serde(default)]
    pub game_window_behavior: GameWindowBehavior,
}

impl Settings {
    /// Effective maximum memory: the saved value, or the computed default.
    pub fn effective_max_memory(&self, bounds: &MemoryBounds) -> u32 {
        self.max_memory_mib.unwrap_or(bounds.default_mib)
    }

    /// Validate and set the maximum memory (FR-016); on error the previous value is kept.
    pub fn set_max_memory(&mut self, mib: u32, bounds: &MemoryBounds) -> Result<(), CoreError> {
        if !bounds.contains(mib) {
            return Err(CoreError::MemoryOutOfRange {
                requested_mib: mib,
                min_mib: bounds.min_mib,
                max_mib: bounds.max_mib,
            });
        }
        self.max_memory_mib = Some(mib);
        Ok(())
    }

    /// Clamp a saved value that is no longer selectable (RAM changed, copied settings).
    /// Returns `true` when the value changed.
    pub fn normalize(&mut self, bounds: &MemoryBounds) -> bool {
        match self.max_memory_mib {
            Some(saved) if !bounds.contains(saved) => {
                let clamped = bounds.clamp(saved);
                tracing::warn!(saved, clamped, "saved maximum memory out of range; clamped");
                self.max_memory_mib = Some(clamped);
                true
            }
            _ => false,
        }
    }
}
