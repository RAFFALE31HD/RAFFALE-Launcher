//! T055 — SC-009: after a full session, log files contain neither the home directory nor the
//! operating-system username (FR-018a).
//!
//! The "home" is a temporary directory named after a fake user, so the test is hermetic and runs
//! identically on every OS.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use launcher_core::data_dir::mover::StdFileOps;
use launcher_core::data_dir::preflight::SpaceProbe;
use launcher_core::logging::LogHandle;
use launcher_core::logging::redact::Redactor;
use launcher_core::logging::writer::{RotatingWriter, RotationPolicy, SystemClock};
use launcher_core::memory::MemoryBounds;
use launcher_core::paths::AppPaths;
use launcher_core::settings::service::SettingsService;
use launcher_core::social_links::SocialLinks;

const USERNAME: &str = "jeanne-dupont-sc009";

struct Plenty;
impl SpaceProbe for Plenty {
    fn available_bytes(&self, _: &Path) -> io::Result<u64> {
        Ok(u64::MAX / 2)
    }
}

fn all_log_text(dirs: &[PathBuf]) -> String {
    let mut text = String::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            text.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
        }
    }
    text
}

#[test]
fn a_full_session_never_logs_the_home_directory_or_username() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join(USERNAME);
    let home_str = home.to_string_lossy().into_owned();
    let boot_logs = home.join("boot-logs");

    let writer = RotatingWriter::new(
        &boot_logs,
        RotationPolicy::default(),
        Box::new(SystemClock),
        Redactor::for_platform(Some(&home)),
    );
    let sink = writer.clone();
    tracing_subscriber::fmt()
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .init();
    let log = LogHandle::from_writer(writer);

    let paths = AppPaths::from_parts(
        home.join(".config").join("fr.raffale.launcher"),
        home.join(".local")
            .join("share")
            .join("fr.raffale.launcher"),
        Some(home.clone()),
    );
    fs::create_dir_all(paths.config_dir()).unwrap();
    // A corrupt settings file makes the store log a warning.
    fs::write(paths.settings_file(), b"{ corrupt").unwrap();

    let (service, _) = SettingsService::start_with(
        paths.clone(),
        MemoryBounds::from_total_mib(8192),
        Some(log.clone()),
        Box::new(Plenty),
        Box::new(StdFileOps),
    );
    service.set_max_memory(4096).unwrap();
    let _ = service.set_max_memory(1);

    let busy = home.join("busy");
    fs::create_dir_all(&busy).unwrap();
    fs::write(busy.join("x"), b"x").unwrap();
    let _ = service.preflight(&busy);
    let _ = service.preflight(&service.data_dir().join("nested"));

    fs::write(service.data_dir().join("world.dat"), b"save").unwrap();
    let target = home.join("Jeux").join("RAFFALE");
    service.move_data_dir(&target, &mut |_| {}).unwrap();

    let _ = SocialLinks::parse(
        r#"{ "schemaVersion": 1, "links": [ { "id": "x", "network": "x", "labelKey": "social.x", "url": "https://evil.example/" } ] }"#,
    );
    let _ = service.preflight(&target);

    let text = all_log_text(&[
        boot_logs,
        paths.default_data_dir().join("logs"),
        target.join("logs"),
    ]);
    assert!(!text.is_empty(), "the session must have produced log lines");
    assert!(
        text.contains('~'),
        "paths are expected in logs, in redacted form:\n{text}"
    );
    assert!(!text.contains(&home_str), "home directory leaked:\n{text}");
    assert!(!text.contains(USERNAME), "username leaked:\n{text}");
}
