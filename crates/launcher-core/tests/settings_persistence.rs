//! T036 — settings persistence and validation (data-model.md `Settings`).

use std::fs;
use std::path::PathBuf;

use launcher_core::error::ErrorCode;
use launcher_core::memory::MemoryBounds;
use launcher_core::settings::{SCHEMA_VERSION, Settings, SettingsStore};

fn store(dir: &tempfile::TempDir) -> SettingsStore {
    SettingsStore::new(dir.path().join("fr.raffale.launcher").join("settings.json"))
}

fn eight_gib() -> MemoryBounds {
    MemoryBounds::from_total_mib(8192)
}

#[test]
fn missing_file_gives_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(store(&tmp).load(), Settings::default());
}

#[test]
fn values_survive_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let saved = Settings {
        data_dir: Some(PathBuf::from("/games/raffale")),
        max_memory_mib: Some(4096),
        ..Settings::default()
    };
    store(&tmp).save(&saved).unwrap();
    // A new store instance simulates a new launcher process (SC-003).
    assert_eq!(store(&tmp).load(), saved);
}

#[test]
fn file_format_is_versioned_camel_case_json() {
    let tmp = tempfile::tempdir().unwrap();
    let s = store(&tmp);
    s.save(&Settings {
        data_dir: None,
        max_memory_mib: Some(2048),
        ..Settings::default()
    })
    .unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(s.path()).unwrap()).unwrap();
    assert_eq!(
        json,
        serde_json::json!({ "schemaVersion": SCHEMA_VERSION, "dataDir": null, "maxMemoryMib": 2048, "gameWindowBehavior": "keep_visible" })
    );
}

#[test]
fn corrupt_file_is_kept_aside_and_defaults_are_used() {
    let tmp = tempfile::tempdir().unwrap();
    let s = store(&tmp);
    fs::create_dir_all(s.path().parent().unwrap()).unwrap();
    fs::write(s.path(), b"{ not json").unwrap();
    assert_eq!(s.load(), Settings::default());
    let names: Vec<String> = fs::read_dir(s.path().parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(!names.contains(&"settings.json".to_owned()));
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("settings.json.corrupt-")),
        "{names:?}"
    );
}

#[test]
fn newer_schema_version_is_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let s = store(&tmp);
    fs::create_dir_all(s.path().parent().unwrap()).unwrap();
    fs::write(
        s.path(),
        br#"{ "schemaVersion": 99, "dataDir": "/x", "maxMemoryMib": 4096 }"#,
    )
    .unwrap();
    assert_eq!(s.load(), Settings::default());
}

#[cfg(unix)]
#[test]
fn failed_write_leaves_the_previous_file_intact() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let s = store(&tmp);
    let before = Settings {
        data_dir: None,
        max_memory_mib: Some(3072),
        ..Settings::default()
    };
    s.save(&before).unwrap();
    let dir = s.path().parent().unwrap().to_path_buf();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let result = s.save(&Settings {
        data_dir: None,
        max_memory_mib: Some(4096),
        ..Settings::default()
    });
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result.is_err());
    assert_eq!(s.load(), before);
}

#[test]
fn out_of_range_memory_is_clamped_on_load() {
    let mut settings = Settings {
        data_dir: None,
        max_memory_mib: Some(64_000),
        ..Settings::default()
    };
    assert!(settings.normalize(&eight_gib()));
    assert_eq!(settings.max_memory_mib, Some(6144));
    let mut ok = Settings {
        data_dir: None,
        max_memory_mib: Some(4096),
        ..Settings::default()
    };
    assert!(!ok.normalize(&eight_gib()));
}

#[test]
fn invalid_memory_is_refused_and_previous_value_kept() {
    let mut settings = Settings {
        data_dir: None,
        max_memory_mib: Some(4096),
        ..Settings::default()
    };
    for bad in [512, 1500, 6656] {
        let err = settings.set_max_memory(bad, &eight_gib()).unwrap_err();
        assert_eq!(err.code(), ErrorCode::MemoryOutOfRange);
        assert_eq!(settings.max_memory_mib, Some(4096));
    }
    settings.set_max_memory(5120, &eight_gib()).unwrap();
    assert_eq!(settings.max_memory_mib, Some(5120));
}

#[test]
fn effective_memory_falls_back_to_the_default() {
    let bounds = eight_gib();
    assert_eq!(
        Settings::default().effective_max_memory(&bounds),
        bounds.default_mib
    );
    let set = Settings {
        data_dir: None,
        max_memory_mib: Some(5120),
        ..Settings::default()
    };
    assert_eq!(set.effective_max_memory(&bounds), 5120);
}
