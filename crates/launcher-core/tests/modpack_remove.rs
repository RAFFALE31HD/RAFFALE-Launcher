use std::{collections::BTreeMap, fs, path::Path};

use launcher_core::{
    error::ErrorCode,
    install::{model::hex, platform::CompatibilityMode, storage::Storage},
    modpacks::{
        model::{EntryKind, Inventory, InventoryStatus, ManagedEntry, Placement},
        remove::{open_folder, remove, retained},
        store::{placement_path, write_inventory},
    },
};
use sha2::{Digest as _, Sha512};

fn seed(storage: &Storage, id: &str) {
    let mut entries = Vec::new();
    for (path, placement, kind, optional) in [
        ("mods/managed.jar", Placement::Active, EntryKind::Mod, false),
        (
            "config/edited.toml",
            Placement::Inactive,
            EntryKind::Config,
            true,
        ),
    ] {
        let hash = hex(&Sha512::digest(b"launcher"));
        let destination = placement_path(id, path, placement).unwrap();
        fs::write(
            storage.prepare(&destination).unwrap(),
            if optional { b"player!!" } else { b"launcher" },
        )
        .unwrap();
        entries.push(ManagedEntry {
            path: path.into(),
            hash: hash.clone(),
            blob: hash,
            size: 8,
            kind,
            placement,
            optional,
        });
    }
    write_inventory(
        storage,
        &Inventory {
            pack_id: id.into(),
            installed_version: Some("1.0".into()),
            status: InventoryStatus::Complete,
            generation: 3,
            manifest_digest: Some("a".repeat(64)),
            release_evidence: None,
            compatibility_mode: CompatibilityMode::Native,
            prepared_game_generation: Some("b".repeat(64)),
            entries,
            optional_choices: BTreeMap::from([("config/edited.toml".into(), false)]),
        },
    )
    .unwrap();
    let saves = storage.root().join("instances").join(id).join("saves");
    fs::create_dir(&saves).unwrap();
    fs::write(saves.join("world"), b"player world").unwrap();
}

fn retained_path(storage: &Storage, id: &str) -> std::path::PathBuf {
    open_folder(storage, None, Some(id)).unwrap()
}

#[test]
fn removes_a_local_pack_and_retains_player_files_without_touching_shared_dependencies() {
    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    seed(&storage, "withdrawn");
    seed(&storage, "other");
    let shared = storage.root().join("libraries");
    fs::create_dir(&shared).unwrap();
    fs::write(shared.join("dependency.jar"), b"shared").unwrap();
    let active = open_folder(&storage, Some("withdrawn"), None).unwrap();
    assert!(open_folder(&storage, Some("withdrawn"), Some("retained-unknown")).is_err());
    assert!(open_folder(&storage, None, None).is_err());
    assert!(open_folder(&storage, Some("../other"), None).is_err());

    assert_eq!(
        remove(&storage, "withdrawn", 2).unwrap_err().code,
        ErrorCode::ModpackConfirmationExpired
    );
    assert!(active.is_dir());
    assert_eq!(retained(&storage).unwrap().len(), 0);

    let recovery = remove(&storage, "withdrawn", 3).unwrap();
    let saved = retained_path(&storage, &recovery.retained_id);
    assert!(!active.exists());
    assert!(open_folder(&storage, Some("withdrawn"), None).is_err());
    assert_eq!(
        fs::read(saved.join("game/saves/world")).unwrap(),
        b"player world"
    );
    assert_eq!(
        fs::read(saved.join("inactive/config/edited.toml.disabled")).unwrap(),
        b"player!!"
    );
    assert!(!saved.join("game/mods/managed.jar").exists());
    assert!(
        storage
            .root()
            .join("instances/other/mods/managed.jar")
            .is_file()
    );
    assert_eq!(fs::read(shared.join("dependency.jar")).unwrap(), b"shared");

    let reloaded = Storage::new(root.path()).unwrap();
    assert_eq!(
        retained(&reloaded).unwrap()[0].retained_id,
        recovery.retained_id
    );
    assert_eq!(
        remove(&reloaded, "withdrawn", 3).unwrap().retained_id,
        recovery.retained_id
    );

    seed(&storage, "withdrawn");
    let second = remove(&storage, "withdrawn", 3).unwrap();
    assert_ne!(second.retained_id, recovery.retained_id);
    assert!(saved.join("game/saves/world").is_file());
}

#[test]
fn resumes_an_interrupted_post_move_cleanup() {
    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    seed(&storage, "pack");
    let record = remove(&storage, "pack", 3).unwrap();
    let saved = retained_path(&storage, &record.retained_id);

    let marker = saved.join("retained.json");
    let mut pending: serde_json::Value =
        serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    pending["complete"] = false.into();
    fs::write(&marker, serde_json::to_vec(&pending).unwrap()).unwrap();
    fs::rename(
        saved.join("inactive"),
        storage.root().join("modpack-work/instances/pack/inactive"),
    )
    .unwrap();
    fs::write(saved.join("game/mods/managed.jar"), b"launcher").unwrap();

    let restarted = Storage::new(root.path()).unwrap();
    assert_eq!(
        retained(&restarted).unwrap()[0].retained_id,
        record.retained_id
    );
    assert_eq!(
        remove(&restarted, "pack", 3).unwrap().retained_id,
        record.retained_id
    );
    assert!(saved.join("inactive/config/edited.toml.disabled").is_file());
    assert!(!saved.join("game/mods/managed.jar").exists());
    assert!(!storage.root().join("instances/pack").exists());
}

#[cfg(unix)]
#[test]
fn confinement_refuses_redirected_roots_and_preserves_links_inside_a_retained_game() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    seed(&storage, "pack");
    fs::write(outside.path().join("valuable"), b"outside").unwrap();
    symlink(outside.path(), storage.root().join("retained-instances")).unwrap();
    assert_eq!(
        remove(&storage, "pack", 3).unwrap_err().code,
        ErrorCode::ModpackRetentionFailed
    );
    assert!(storage.root().join("instances/pack").is_dir());
    assert!(open_folder(&storage, None, Some("retained-unknown")).is_err());
    fs::remove_file(storage.root().join("retained-instances")).unwrap();

    let live = storage.root().join("instances/pack/mods/managed.jar");
    fs::remove_file(&live).unwrap();
    symlink(outside.path().join("valuable"), &live).unwrap();
    let record = remove(&storage, "pack", 3).unwrap();
    let saved = retained_path(&storage, &record.retained_id);
    assert!(saved.join("game/mods/managed.jar").is_symlink());
    assert_eq!(
        fs::read(outside.path().join("valuable")).unwrap(),
        b"outside"
    );
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);

    let other = Path::new("instances/redirect");
    symlink(outside.path(), storage.root().join(other)).unwrap();
    assert!(open_folder(&storage, Some("redirect"), None).is_err());
}

#[path = "support/modpack_workflow.rs"]
mod workflow;

#[tokio::test]
async fn stale_removal_confirmation_cannot_remove_a_reinstalled_pack() {
    use launcher_core::modpacks::progress::ModpackOperationState;
    use workflow::{PACK_ID, Workflow, run};

    let fixture = Workflow::new().await;
    let events = fixture.service.subscribe();
    let first = fixture.install().await;
    let result = run(events, first.operation_id).await;
    assert_eq!(
        result.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{result:?}"
    );
    let generation = fixture.view().await.generation.unwrap();
    fixture
        .service
        .remove(fixture.lease(), PACK_ID, generation)
        .await
        .unwrap();

    let events = fixture.service.subscribe();
    let second = fixture.install().await;
    let result = run(events, second.operation_id).await;
    assert_eq!(
        result.last().unwrap().state,
        ModpackOperationState::Succeeded,
        "{result:?}"
    );
    assert!(fixture.view().await.generation.unwrap() > generation);
    let error = fixture
        .service
        .remove(fixture.lease(), PACK_ID, generation)
        .await
        .unwrap_err();
    assert_eq!(
        error.code,
        launcher_core::error::ErrorCode::ModpackConfirmationExpired
    );
    assert!(fixture.instance().join("mods/stable.jar").is_file());
}
