//! Application directories (research R8): `<base>/<identifier>`, local variants only.

use std::path::{Path, PathBuf};

use crate::error::CoreError;

/// Permanent application identifier (ADR-008). Never change it.
pub const IDENTIFIER: &str = "fr.raffale.launcher";

/// Operating-system base directories, injectable for tests.
pub trait BaseDirs: Send + Sync {
    fn config_local_dir(&self) -> Option<PathBuf>;
    fn data_local_dir(&self) -> Option<PathBuf>;
    fn home_dir(&self) -> Option<PathBuf>;
}

/// Real base directories from the `dirs` crate.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemBaseDirs;

impl BaseDirs for SystemBaseDirs {
    fn config_local_dir(&self) -> Option<PathBuf> {
        dirs::config_local_dir()
    }
    fn data_local_dir(&self) -> Option<PathBuf> {
        dirs::data_local_dir()
    }
    fn home_dir(&self) -> Option<PathBuf> {
        dirs::home_dir()
    }
}

/// Resolved application paths.
#[allow(clippy::struct_field_names)] // `*_dir` names mirror the operating-system concepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    config_dir: PathBuf,
    default_data_dir: PathBuf,
    home_dir: Option<PathBuf>,
}

impl AppPaths {
    pub fn resolve(base: &dyn BaseDirs) -> Result<Self, CoreError> {
        let config = base.config_local_dir().ok_or(CoreError::PathsUnavailable)?;
        let data = base.data_local_dir().ok_or(CoreError::PathsUnavailable)?;
        Ok(Self {
            config_dir: config.join(IDENTIFIER),
            default_data_dir: data.join(IDENTIFIER),
            home_dir: base.home_dir(),
        })
    }

    /// Like [`Self::resolve`], but falls back to `<temp>/<identifier>/{config,data}` when the OS
    /// base directories are unavailable, so the launcher can still start and log.
    pub fn resolve_or_temp(base: &dyn BaseDirs) -> Self {
        Self::resolve(base).unwrap_or_else(|_| {
            let root = std::env::temp_dir().join(IDENTIFIER);
            Self {
                config_dir: root.join("config"),
                default_data_dir: root.join("data"),
                home_dir: base.home_dir(),
            }
        })
    }

    /// Explicit paths (tests and tools).
    pub fn from_parts(
        config_dir: PathBuf,
        default_data_dir: PathBuf,
        home_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            config_dir,
            default_data_dir,
            home_dir,
        }
    }

    pub fn accounts_file(&self) -> PathBuf {
        self.config_dir.join("accounts.json")
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }
    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }
    pub fn move_journal_file(&self) -> PathBuf {
        self.config_dir.join("data-dir-move.json")
    }
    pub fn default_data_dir(&self) -> &Path {
        &self.default_data_dir
    }
    pub fn home_dir(&self) -> Option<&Path> {
        self.home_dir.as_deref()
    }
}

/// Log directory inside a data directory.
pub fn logs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[derive(Debug, Clone)]
    pub(crate) struct FakeBaseDirs {
        pub(crate) root: PathBuf,
        pub(crate) missing: bool,
    }

    impl BaseDirs for FakeBaseDirs {
        fn config_local_dir(&self) -> Option<PathBuf> {
            (!self.missing).then(|| self.root.join("config"))
        }
        fn data_local_dir(&self) -> Option<PathBuf> {
            (!self.missing).then(|| self.root.join("data"))
        }
        fn home_dir(&self) -> Option<PathBuf> {
            Some(self.root.clone())
        }
    }

    fn fake() -> FakeBaseDirs {
        FakeBaseDirs {
            root: PathBuf::from("/base"),
            missing: false,
        }
    }

    #[test]
    fn settings_file_is_under_config_local_identifier() {
        let paths = AppPaths::resolve(&fake()).unwrap();
        assert_eq!(
            paths.settings_file(),
            PathBuf::from("/base/config/fr.raffale.launcher/settings.json")
        );
    }

    #[test]
    fn move_journal_is_next_to_settings() {
        let paths = AppPaths::resolve(&fake()).unwrap();
        assert_eq!(
            paths.move_journal_file(),
            PathBuf::from("/base/config/fr.raffale.launcher/data-dir-move.json")
        );
    }

    #[test]
    fn default_data_dir_is_under_data_local_identifier() {
        let paths = AppPaths::resolve(&fake()).unwrap();
        assert_eq!(
            paths.default_data_dir(),
            Path::new("/base/data/fr.raffale.launcher")
        );
    }

    #[test]
    fn logs_live_in_data_dir() {
        assert_eq!(
            logs_dir(Path::new("/games/raffale")),
            PathBuf::from("/games/raffale/logs")
        );
    }

    #[test]
    fn missing_base_dirs_is_an_error() {
        let base = FakeBaseDirs {
            root: PathBuf::from("/base"),
            missing: true,
        };
        assert!(AppPaths::resolve(&base).is_err());
    }

    #[test]
    fn missing_base_dirs_fall_back_to_temp() {
        let base = FakeBaseDirs {
            root: PathBuf::from("/base"),
            missing: true,
        };
        let paths = AppPaths::resolve_or_temp(&base);
        let root = std::env::temp_dir().join(IDENTIFIER);
        assert_eq!(paths.config_dir(), root.join("config"));
        assert_eq!(paths.default_data_dir(), root.join("data"));
    }

    #[test]
    fn system_base_dirs_resolve_on_this_machine() {
        assert!(AppPaths::resolve(&SystemBaseDirs).is_ok());
    }
}
