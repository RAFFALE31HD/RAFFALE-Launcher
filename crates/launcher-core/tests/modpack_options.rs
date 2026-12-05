use std::{fs, path::Path};

use launcher_core::{
    error::ErrorCode,
    modpacks::{
        progress::{ModpackOperationState, ModpackProgress},
        service::ModpackService,
    },
};

#[path = "support/modpack_workflow.rs"]
mod workflow;
use workflow::{PACK_ID, Workflow, payload, run};

async fn change(
    fixture: &Workflow,
    service: &ModpackService,
    path: &str,
    enabled: bool,
) -> ModpackProgress {
    let options = service.options(&fixture.root(), PACK_ID).await.unwrap();
    let option = options
        .items
        .iter()
        .find(|option| option.display_path == path)
        .unwrap();
    let events = service.subscribe();
    let initial = service
        .set_optional(
            fixture.lease(),
            PACK_ID,
            options.generation,
            &option.option_id,
            enabled,
        )
        .await
        .unwrap();
    run(events, initial.operation_id).await.pop().unwrap()
}

fn read(directory: &Path, path: &str) -> Vec<u8> {
    fs::read(directory.join(path)).unwrap()
}

#[tokio::test]
async fn installed_options_preserve_edited_configs_and_restore_cached_bytes_after_restart() {
    let fixture = Workflow::new().await;
    let events = fixture.service.subscribe();
    let initial = fixture.install().await;
    assert_eq!(
        run(events, initial.operation_id)
            .await
            .last()
            .unwrap()
            .state,
        ModpackOperationState::Succeeded
    );
    let original = fixture.payload_requests().await;
    let path = fixture.instance();
    let jar = "mods/optional.jar";
    let config = "config/optional.properties";
    let options = fixture
        .service
        .options(&fixture.root(), PACK_ID)
        .await
        .unwrap();
    let jar_id = &options
        .items
        .iter()
        .find(|item| item.display_path == jar)
        .unwrap()
        .option_id;

    fs::write(path.join("mods/optional.jar.disabled"), b"occupied").unwrap();
    let result = change(&fixture, &fixture.service, jar, false).await;
    assert_eq!(
        result.issue.unwrap().code,
        ErrorCode::ModpackUnmanagedConflict
    );
    assert_eq!(read(&path, "mods/optional.jar.disabled"), b"occupied");
    fs::remove_file(path.join("mods/optional.jar.disabled")).unwrap();

    let expected = b"player configuration";
    fs::write(path.join(config), expected).unwrap();
    for option in [jar, config] {
        let result = change(&fixture, &fixture.service, option, false).await;
        assert_eq!(result.state, ModpackOperationState::Succeeded, "{result:?}");
        assert!(!path.join(option).exists());
    }
    assert_eq!(
        read(&path, "mods/optional.jar.disabled"),
        payload("optional-mod.txt")
    );
    assert_eq!(
        read(
            &fixture.root(),
            "modpack-work/instances/fixture-pack/inactive/config/optional.properties.disabled"
        ),
        expected
    );
    let restarted = fixture.reopened_service();
    assert_eq!(
        restarted
            .set_optional(fixture.lease(), PACK_ID, options.generation, jar_id, true)
            .await
            .unwrap_err()
            .code,
        ErrorCode::InstallTargetChanged,
    );
    for option in [jar, config] {
        let result = change(&fixture, &restarted, option, true).await;
        assert_eq!(result.state, ModpackOperationState::Succeeded, "{result:?}");
    }
    assert_eq!(read(&path, jar), payload("optional-mod.txt"));
    assert_eq!(read(&path, config), expected);
    assert_eq!(fixture.payload_requests().await, original);
}
