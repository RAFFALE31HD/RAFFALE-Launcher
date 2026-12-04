#[path = "support/catalog.rs"]
mod catalog_fixture;

use std::{collections::BTreeMap, fs, io};

use launcher_core::{
    catalog::{LocalState, installed_state},
    install::{platform::CompatibilityMode, storage::Storage},
    modpacks::{
        journal::{
            Journal, JournalIntent, JournalPhase, PinnedTarget, read_journal, remove_journal,
            write_journal,
        },
        model::{EntryKind, Inventory, InventoryStatus, ManagedEntry, Placement},
        store::{managed_destination, placement_path, read_inventory, write_inventory},
    },
};

fn inventory(pack_id: &str) -> Inventory {
    Inventory {
        pack_id: pack_id.into(),
        installed_version: Some("1.0".into()),
        status: InventoryStatus::Complete,
        generation: 1,
        manifest_digest: Some("a".repeat(64)),
        release_evidence: Some("d".repeat(64)),
        compatibility_mode: CompatibilityMode::Native,
        prepared_game_generation: Some("b".repeat(64)),
        entries: Vec::new(),
        optional_choices: BTreeMap::new(),
    }
}

#[test]
fn projects_legacy_records_without_adopting_them_as_managed_inventory() {
    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    let dir = root.path().join("instances/pack");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("instance.json");
    fs::write(
        &file,
        br#"{"schemaVersion":1,"packId":"pack","installedVersion":"1.0","status":"complete"}"#,
    )
    .unwrap();
    assert_eq!(
        installed_state(Some(root.path()), "pack", "1.0"),
        LocalState::UpToDate
    );
    assert!(read_inventory(&storage, "pack").is_err());

    fs::write(
        &file,
        br#"{"schemaVersion":2,"packId":"pack","installedVersion":"1.0","status":"complete"}"#,
    )
    .unwrap();
    assert!(read_inventory(&storage, "pack").is_err());
    assert_eq!(
        installed_state(Some(root.path()), "pack", "1.0"),
        LocalState::NotInstalled
    );

    fs::write(
        &file,
        br#"{"schemaVersion":1,"packId":"pack","installedVersion":"1.0","status":"complete","generation":1}"#,
    )
    .unwrap();
    assert_eq!(
        installed_state(Some(root.path()), "pack", "1.0"),
        LocalState::NotInstalled
    );
}

#[test]
fn incomplete_inventory_preserves_the_last_version_only_if_one_exists() {
    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    let mut record = inventory("pack");
    record.status = InventoryStatus::Incomplete;
    for version in [Some("1.0".to_owned()), None] {
        record.installed_version = version;
        if record.installed_version.is_none() {
            record.generation = 0;
            record.manifest_digest = None;
            record.prepared_game_generation = None;
        }
        write_inventory(&storage, &record).unwrap();
        assert_eq!(
            read_inventory(&storage, "pack").unwrap(),
            Some(record.clone())
        );
        assert_eq!(
            installed_state(Some(root.path()), "pack", "1.0"),
            LocalState::NotInstalled
        );
    }
    record.status = InventoryStatus::Complete;
    assert!(write_inventory(&storage, &record).is_err());
    assert_eq!(
        read_inventory(&storage, "pack").unwrap().unwrap().status,
        InventoryStatus::Incomplete
    );
}

#[test]
fn largest_inventory_projects_and_stays_isolated_in_its_data_root() {
    // Feature 003 publication bounds allow 8,192 entries with 200-byte paths.
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    let mut record = inventory("releases");
    for index in 0..8192 {
        let path = format!("config/{index:04}-{}", "x".repeat(188));
        assert_eq!(path.len(), 200);
        record.optional_choices.insert(path.clone(), false);
        record.entries.push(ManagedEntry {
            path,
            hash: "c".repeat(128),
            size: 9_007_199_254_740_991,
            blob: "c".repeat(128),
            kind: EntryKind::Config,
            placement: Placement::Inactive,
            optional: true,
        });
    }
    write_inventory(&storage, &record).unwrap();
    assert_eq!(read_inventory(&storage, "releases").unwrap(), Some(record));
    assert_eq!(
        installed_state(Some(root.path()), "releases", "1.0"),
        LocalState::UpToDate
    );
    assert_eq!(
        installed_state(Some(other.path()), "releases", "1.0"),
        LocalState::NotInstalled
    );
    assert_eq!(
        placement_path("releases", "config/demo.toml", Placement::Inactive)
            .unwrap()
            .as_str(),
        "modpack-work/instances/releases/inactive/config/demo.toml.disabled"
    );
}

#[test]
fn managed_paths_are_portable_and_keep_game_owned_namespaces_reserved() {
    for path in [
        "../escape",
        "mods/../escape",
        "config/con.txt",
        "mods/custom/escape",
        "instance.json/a",
        "game-install.json",
        "game-install-pending.json",
        "game-natives/file",
        "resources/legacy",
    ] {
        assert!(managed_destination(path).is_err(), "{path}");
    }
    assert_eq!(
        managed_destination("Mods/Example.Jar").unwrap(),
        "mods/example.jar"
    );
    assert!(placement_path("../pack", "config/demo.toml", Placement::Active).is_err());
}

#[cfg(unix)]
#[test]
fn linked_inventory_and_work_paths_cannot_redirect_reads_or_writes() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    fs::create_dir_all(root.path().join("instances")).unwrap();
    symlink(elsewhere.path(), root.path().join("instances/pack")).unwrap();
    symlink(elsewhere.path(), root.path().join("modpack-work")).unwrap();
    assert!(read_inventory(&storage, "pack").is_err());
    assert!(write_inventory(&storage, &inventory("pack")).is_err());
    assert!(read_journal::<String>(&storage, "pack", validate_action).is_err());
    assert!(write_journal(&storage, &journal(), validate_action).is_err());
    assert!(elsewhere.path().read_dir().unwrap().next().is_none());
}

fn validate_action(path: &impl AsRef<str>) -> io::Result<()> {
    managed_destination(path.as_ref()).map(|_| ())
}

fn journal() -> Journal<String> {
    Journal {
        operation_id: 1,
        intent: JournalIntent::Install,
        pack_id: "pack".into(),
        baseline_generation: None,
        target: PinnedTarget {
            version: "1.0".into(),
            catalog_revision: 1,
            manifest_digest: "a".repeat(64),
            evidence_id: "c".repeat(64),
        },
        choices: BTreeMap::new(),
        compatibility_mode: CompatibilityMode::Native,
        preference_write: None,
        actions: vec!["mods/example.jar".into()],
        staged_blobs: vec!["b".repeat(128)],
        prepared_game_generation: None,
        phase: JournalPhase::Staging,
        last_error: None,
        committed_generation: None,
    }
}

#[test]
fn journal_round_trips_and_validates_before_replacement_and_after_reload() {
    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    assert_eq!(
        read_journal::<String>(&storage, "pack", validate_action).unwrap(),
        None
    );
    let mut record = journal();
    write_journal(&storage, &record, validate_action).unwrap();
    let reloaded = Storage::new(root.path()).unwrap();
    assert_eq!(
        read_journal(&reloaded, "pack", validate_action).unwrap(),
        Some(record.clone())
    );

    record.phase = JournalPhase::Committed;
    assert!(write_journal(&storage, &record, validate_action).is_err());
    record.committed_generation = Some(1);
    record.prepared_game_generation = Some("d".repeat(64));
    write_journal(&storage, &record, validate_action).unwrap();

    let path = root.path().join("modpack-work/instances/pack/journal.json");
    let current = fs::read_to_string(&path).unwrap();
    fs::write(&path, current.replace("mods/example.jar", "../escape")).unwrap();
    assert!(read_journal::<String>(&reloaded, "pack", validate_action).is_err());
    remove_journal(&reloaded, "pack").unwrap();
    remove_journal(&reloaded, "pack").unwrap();
    assert!(!path.exists());
}

#[test]
fn compatibility_defaults_and_duplicate_choices_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    let record = inventory("pack");
    write_inventory(&storage, &record).unwrap();
    let path = root.path().join("instances/pack/instance.json");
    let saved = fs::read_to_string(&path).unwrap();
    let legacy = saved.replace(r#""compatibilityMode":"native","#, "");
    fs::write(&path, &legacy).unwrap();
    assert_eq!(
        read_inventory(&storage, "pack").unwrap(),
        Some(record.clone())
    );
    fs::write(
        &path,
        legacy.replace(
            r#""optionalChoices":{}"#,
            r#""optionalChoices":{"mods/opt.jar":true,"mods/opt.jar":false}"#,
        ),
    )
    .unwrap();
    assert!(read_inventory(&storage, "pack").is_err());

    let mut invalid = record;
    invalid.release_evidence = Some("../not-an-evidence-id".into());
    assert!(write_inventory(&storage, &invalid).is_err());
}

#[tokio::test]
async fn reloads_signed_evidence_referenced_by_the_installed_inventory() {
    let server = wiremock::MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let catalog = catalog_fixture::service(&server, root.path());
    catalog_fixture::publication(&server, "baseline", 5).await;
    catalog_fixture::response(
        &server,
        "/packs/fabric/1.json",
        catalog_fixture::fixture("fabric-1.json"),
        5,
    )
    .await;
    catalog.refresh().await;
    let release = catalog.pin_release("fabric", 1, "1").await.unwrap();
    let mut installed = inventory("fabric");
    installed.installed_version = Some(release.version().into());
    installed.manifest_digest = Some(release.manifest_digest().into());
    installed.release_evidence = Some(release.persist(root.path()).unwrap());
    write_inventory(&Storage::new(root.path()).unwrap(), &installed).unwrap();

    let restarted = catalog_fixture::service(&server, root.path());
    let storage = Storage::new(root.path()).unwrap();
    let installed = read_inventory(&storage, "fabric").unwrap().unwrap();
    let requests = server.received_requests().await.unwrap().len();
    let loaded = restarted
        .load_release_evidence(
            storage.root(),
            installed.release_evidence.as_deref().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(loaded.pack_id(), installed.pack_id);
    assert_eq!(
        Some(loaded.version()),
        installed.installed_version.as_deref()
    );
    assert_eq!(
        Some(loaded.manifest_digest()),
        installed.manifest_digest.as_deref()
    );
    assert_eq!(loaded.manifest_bytes(), release.manifest_bytes());
    assert_eq!(server.received_requests().await.unwrap().len(), requests);
}
