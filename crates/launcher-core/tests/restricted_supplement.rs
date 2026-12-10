#[path = "support/launch.rs"]
mod fixture;

use std::{fs, time::Duration};

use access_contract::ReleaseBinding;
#[cfg(unix)]
use launcher_core::{
    launch::{policy::CachedSessionPolicy, service::LaunchService, state::LaunchStage},
    modpacks::model::Placement,
};
use serde_json::json;
use sha2::{Digest as _, Sha512};

const MANAGED: &str = "mods/restricted.jar";
#[cfg(unix)]
const EDITED: &str = "config/restricted.toml";
const ORIGINAL: &[u8] = b"protected-original";
#[cfg(unix)]
const OWNER: &str = "0123456789abcdef0123456789abcdef";

#[cfg(unix)]
fn previous_placement(workflow: &fixture::Workflow, files: &[&str]) -> String {
    let storage = launcher_core::install::storage::Storage::new(&workflow.root()).unwrap();
    let inventory = launcher_core::modpacks::store::read_inventory(&storage, fixture::PACK_ID)
        .unwrap()
        .unwrap();
    let binding: ReleaseBinding = serde_json::from_value(json!({
        "kind": "supplement",
        "packId": fixture::PACK_ID,
        "version": inventory.installed_version,
        "signedManifestDigest": "a".repeat(128),
        "originPublicationRevision": 1,
        "publicManifestDigest": inventory.manifest_digest,
    }))
    .unwrap();
    let state = workflow
        .root()
        .join("restricted-state/public")
        .join(fixture::PACK_ID)
        .join("placements.json");
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    fs::write(
        &state,
        serde_json::to_vec(&json!({
            "schemaVersion": 1,
            "owner": OWNER,
            "binding": binding,
            "generation": inventory.generation,
            "phase": "active",
            "entries": files.iter().map(|path| json!({
                "path": path,
                "sha512": hex(ORIGINAL),
                "placement": Placement::Active,
            })).collect::<Vec<_>>(),
        }))
        .unwrap(),
    )
    .unwrap();
    binding.binding_digest().unwrap()
}

fn hex(bytes: &[u8]) -> String {
    launcher_core::install::model::hex(&Sha512::digest(bytes))
}

fn put(workflow: &fixture::Workflow, path: &str, bytes: &[u8]) {
    let path = workflow.instance().join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[cfg(unix)]
async fn offline_launcher(workflow: &fixture::Workflow) -> LaunchService {
    fs::create_dir_all(workflow.root().join("libraries")).unwrap();
    let accounts = fixture::account_fixture().await;
    accounts.warm().await;
    let address = *accounts.provider.address();
    drop(accounts.provider);
    fixture::eventually(async || tokio::net::TcpStream::connect(address).await.is_err()).await;
    LaunchService::with_cached_session_policy(
        workflow.settings.clone(),
        workflow.service.clone(),
        workflow.catalog.clone(),
        Ok(accounts.service),
        None,
        CachedSessionPolicy::local_fixture(),
    )
}

#[cfg(unix)]
async fn terminal(launcher: &LaunchService) -> LaunchStage {
    let selector = launcher
        .view(fixture::PACK_ID)
        .await
        .unwrap()
        .play_selector
        .unwrap();
    let mut events = launcher.subscribe();
    launcher.start(selector).await.unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.stage.is_terminal() {
                return event.stage;
            }
        }
    })
    .await
    .unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn offline_public_play_deactivates_prior_placements_and_preserves_edited_bytes() {
    let workflow = fixture::Workflow::with_java(b"#!/bin/sh\nexit 0\n", &[]).await;
    fixture::install_initial(&workflow).await;
    let binding = previous_placement(&workflow, &[MANAGED, EDITED]);
    let edited = b"player edit";
    put(&workflow, MANAGED, ORIGINAL);
    put(&workflow, EDITED, edited);
    put(&workflow, "saves/world/level.dat", b"world");
    put(&workflow, "mods/unmanaged.jar", b"player mod");
    let launcher = offline_launcher(&workflow).await;

    assert_eq!(terminal(&launcher).await, LaunchStage::ExitedNormally);
    assert!(!workflow.instance().join(MANAGED).exists());
    assert!(!workflow.instance().join(EDITED).exists());
    let retained = workflow.root().join(format!(
        "restricted-state/public/{}/retained/{OWNER}/{binding}/{}/{EDITED}",
        fixture::PACK_ID,
        hex(edited),
    ));
    assert_eq!(fs::read(retained).unwrap(), edited);
    assert_eq!(
        fs::read(workflow.instance().join("saves/world/level.dat")).unwrap(),
        b"world"
    );
    assert_eq!(
        fs::read(workflow.instance().join("mods/unmanaged.jar")).unwrap(),
        b"player mod"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn offline_public_play_blocks_when_cleanup_cannot_verify_the_loader_path() {
    let workflow = fixture::Workflow::with_java(b"#!/bin/sh\nexit 0\n", &[]).await;
    fixture::install_initial(&workflow).await;
    previous_placement(&workflow, &[MANAGED]);
    let outside = tempfile::NamedTempFile::new().unwrap();
    fs::write(outside.path(), ORIGINAL).unwrap();
    let path = workflow.instance().join(MANAGED);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(outside.path(), &path).unwrap();
    let launcher = offline_launcher(&workflow).await;

    assert_eq!(terminal(&launcher).await, LaunchStage::StartFailed);
    assert!(path.is_symlink());
    assert_eq!(fs::read(outside.path()).unwrap(), ORIGINAL);
}

const KEY: &str = "RWRkpKTVATgXmjWhpXXmWOpiw6m+KWjHuAGWwTsiRkrrFJgJUPHF51xg";

const MANIFEST: &str = r#"{"schemaVersion":1,"packId":"fixture-pack","version":"1","kind":"supplement","publicManifestDigest":"c1548945ebb01a0ac8b59a0a087c1340a64ddd080bca1dd55a058265862247e8","files":[{"id":"required","destination":"mods/restricted.jar","size":18,"sha512":"4b142d1e84575ab20f2a827507975c3a0a5183204186938a6ae3ecb57405500886d2640538ca9d2959e2758348cad44e839119a4ab319d50ca20e7ab15ed0909","side":"client","optional":false},{"id":"optional","destination":"mods/optional-restricted.jar","size":18,"sha512":"c9ecc2811b8e36eeaf3fd52c4f69d260f129e8a0972e3a183046b0cdfc54043beceaf69444488bf96aa115bb02c3c71c56ae1d305b727c4af528b34efcb9f056","side":"client","optional":true}]}"#;

const SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RURkpKTVATgXmu4iZE5wgVNYEmX+H+jhs2bQto8p0CtqiKrSAcRdiUYpF2QR7XWiJudeWv+jWOJtWPZWc5kfXXNoTPAqzDU+1ws=
trusted comment: synthetic protected supplement
OJSuxEwtwKfsWIi3l9At4SZeV0TbNPol328/btB0KsAUOOwKut1Mad4lIh1lLUsp8UT79Wc4qzraH5HpZUITBQ==
";

const PUBLIC_V1_SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RURkpKTVATgXmqs0cmrgIGvIHU8+GoGXhSxNI+L6Wh9N7GChCYOcypy8SnXAy1sZ1lW4lwQkglHJMAdDV9yvooQWoBBzCKxxnQU=
trusted comment: synthetic public v1
3ET4eA05sONYE5eOGFovnTmoOVQ2gswxRvsRCLPDlt07igpApyKDfXgWI3G0gQq8e8GY3QHMwZXfUy+F/kNgBQ==
";

const PUBLIC_V2_SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RURkpKTVATgXmidmJH6kTLFp3gde0l1+BzqrPb3wz+IeQBVWKOu0vSZug6eEYHUxZqo0ISBW5G0m19lYvzinu/daT3F/qJpxZAw=
trusted comment: synthetic public v2
XUze0b2w+E8AGRLkGvGux2a051ckKU2Ctiwig6lpTJWEPQLBMSrvVm01cVAelsRny8pmoOXygCi88av6yNglAA==
";
use std::sync::Arc;

use access_contract::{
    BINDING_DIGEST, MEMBERSHIP_REVISION, PUBLICATION_REVISION, ProtectedManifest, SignedVariant,
    TargetKind,
};
use launcher_core::{
    access::{
        AccessClient, AccessScope, AccessService, SystemAccessClock, catalog::CatalogAccess,
        download::ProtectedDownloader,
    },
    catalog::{CatalogService, CatalogSource},
    install::{endpoints::Endpoints, platform::CompatibilityMode, service::InstallationService},
    modpacks::{
        progress::ModpackOperationState,
        service::{ModpackService, SupplementAccess},
    },
    settings::service::DataRootLease,
};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, method, path},
};

const OPTIONAL: &str = "mods/optional-restricted.jar";
const OPTIONAL_BYTES: &[u8] = b"protected optional";

struct Online {
    access: CatalogAccess,
    scope: AccessScope,
    downloader: Arc<ProtectedDownloader>,
    accounts: fixture::AccountFixture,
    server: MockServer,
}

impl Online {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let accounts = fixture::account_fixture().await;
        accounts.warm().await;
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        Mock::given(method("POST"))
            .and(path("/v1/session"))
            .and(header("authorization", "Bearer fixture-minecraft-canary"))
            .and(body_json(json!({"uuid": fixture::ACCOUNT})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "uuid": fixture::ACCOUNT, "bearer": "fixture-bearer", "expiresAt": now + 120,
            })))
            .mount(&server)
            .await;
        let service = Arc::new(AccessService::new(
            accounts.service.clone(),
            AccessClient::local_fixture(&server.uri()).unwrap(),
            Arc::new(SystemAccessClock),
        ));
        let scope = service.activate_scope(1).await.unwrap();
        Self {
            access: CatalogAccess::new(service, KEY).unwrap(),
            scope,
            downloader: Arc::new(ProtectedDownloader::local_fixture(&server.uri()).unwrap()),
            accounts,
            server,
        }
    }

    fn context(&self, lease: &DataRootLease) -> SupplementAccess {
        SupplementAccess::new(
            self.access.clone(),
            self.downloader.clone(),
            self.scope.clone(),
            lease,
        )
    }

    async fn grant_v1(&self) {
        let manifest: ProtectedManifest = serde_json::from_str(MANIFEST).unwrap();
        let signed = SignedVariant {
            binding: ReleaseBinding {
                kind: TargetKind::Supplement,
                pack_id: manifest.pack_id,
                version: manifest.version,
                signed_manifest_digest: hex(MANIFEST.as_bytes()),
                origin_publication_revision: 1,
                public_manifest_digest: manifest.public_manifest_digest,
            },
            manifest: MANIFEST.to_owned(),
            signature: SIGNATURE.to_owned(),
        };
        let binding = signed.binding.binding_digest().unwrap();
        let decision = |reply: ResponseTemplate| {
            reply
                .insert_header(MEMBERSHIP_REVISION, "1")
                .insert_header(PUBLICATION_REVISION, "1")
                .insert_header(BINDING_DIGEST, &binding)
        };
        Mock::given(method("GET"))
            .and(path(format!("/v1/packs/{}/1/supplement", fixture::PACK_ID)))
            .and(header(
                "raffale-public-manifest-digest",
                signed.binding.public_manifest_digest.as_ref().unwrap(),
            ))
            .respond_with(decision(ResponseTemplate::new(200).set_body_json(&signed)))
            .mount(&self.server)
            .await;
        for (file, bytes) in manifest.files.iter().zip([ORIGINAL, OPTIONAL_BYTES]) {
            let object = format!("/objects/{}", file.sha512);
            Mock::given(method("GET"))
                .and(path(&object))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
                .mount(&self.server)
                .await;
            Mock::given(method("POST"))
                .and(path("/v1/delivery"))
                .and(body_json(json!({"bindingDigest":binding,"fileId":file.id})))
                .respond_with(decision(ResponseTemplate::new(200).set_body_json(json!({
                    "fileId": file.id,
                    "url": format!("{}{object}?versionId=fixture&grant=fixture", self.server.uri()),
                    "expiresAt": std::time::UNIX_EPOCH.elapsed().unwrap().as_secs()+60
                }))))
                .mount(&self.server)
                .await;
        }
    }
}

async fn public_signature(server: &MockServer, signature: &'static str, priority: u8) {
    Mock::given(method("GET"))
        .and(path("/catalog.json.minisig"))
        .respond_with(ResponseTemplate::new(200).set_body_string(signature))
        .with_priority(priority)
        .mount(server)
        .await;
}

async fn signed_workflow() -> fixture::Workflow {
    signed_workflow_with_java(b"fixture java").await
}

async fn signed_workflow_with_java(java: &[u8]) -> fixture::Workflow {
    let mut workflow = fixture::Workflow::with_java(java, &[]).await;
    let public = &workflow.fixtures.server;
    public_signature(public, PUBLIC_V1_SIGNATURE, 3).await;
    let config = workflow.fixtures.config.path().join("supplement-fixture");
    fs::create_dir_all(&config).unwrap();
    workflow.catalog = CatalogService::new(
        CatalogSource::fixture(
            "https://catalog.launcher.raffale.fr/catalog.json",
            KEY,
            public.uri().parse().unwrap(),
        ),
        config,
        Some(workflow.root()),
    );
    assert_eq!(
        workflow.catalog.refresh().await.publication_revision,
        Some(1)
    );
    let game = InstallationService::new(
        Endpoints::fixture(workflow.downloads.uri().parse().unwrap()).unwrap(),
    )
    .unwrap();
    workflow.service = ModpackService::new(game, workflow.catalog.clone());
    workflow
}

#[cfg(unix)]
#[tokio::test]
async fn online_public_play_retains_eligible_files_without_exposing_their_console() {
    let workflow = signed_workflow_with_java(
        b"#!/bin/sh\necho restricted-console-canary\ntest -f mods/restricted.jar\n",
    )
    .await;
    let online = Online::new().await;
    online.grant_v1().await;
    install_online(&workflow, &online).await;
    fs::create_dir_all(workflow.root().join("libraries")).unwrap();
    let launcher = LaunchService::new(
        workflow.settings.clone(),
        workflow.service.clone(),
        workflow.catalog.clone(),
        Ok(online.accounts.service.clone()),
        None,
    );
    let selector = launcher
        .view(fixture::PACK_ID)
        .await
        .unwrap()
        .play_selector
        .unwrap();
    let mut events = launcher.subscribe();
    launcher
        .start_with_supplement(selector, online.context(&workflow.lease()))
        .await
        .unwrap();
    let finished = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.stage.is_terminal() {
                return event;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(finished.stage, LaunchStage::ExitedNormally, "{finished:?}");
    assert!(!finished.diagnostics.console_available);
    assert_eq!(
        fs::read(workflow.instance().join(MANAGED)).unwrap(),
        ORIGINAL
    );
}

async fn install_online(workflow: &fixture::Workflow, online: &Online) {
    let events = workflow.service.subscribe();
    let lease = workflow.lease();
    let access = online.context(&lease);
    let started = workflow
        .service
        .install_with_supplement(
            lease,
            fixture::PACK_ID,
            "1",
            1,
            CompatibilityMode::Native,
            access,
        )
        .await
        .unwrap();
    let progress = operation_end(events, started.operation_id).await;
    assert_eq!(
        progress.state,
        ModpackOperationState::Succeeded,
        "{progress:?}"
    );
}

#[tokio::test]
async fn authorized_install_and_optional_operations_keep_private_choices_out_of_public_inventory() {
    let workflow = signed_workflow().await;
    let online = Online::new().await;
    online.grant_v1().await;
    install_online(&workflow, &online).await;
    assert_eq!(
        fs::read(workflow.instance().join(MANAGED)).unwrap(),
        ORIGINAL
    );
    assert!(!workflow.instance().join(OPTIONAL).exists());

    let lease = workflow.lease();
    let access = online.context(&lease);
    let scoped = workflow
        .service
        .supplement_options(&lease, fixture::PACK_ID, &access)
        .await
        .unwrap();
    let option = scoped
        .items
        .iter()
        .find(|item| item.display_path == OPTIONAL)
        .unwrap();
    assert!(!option.enabled);
    let public = workflow
        .service
        .options(&workflow.root(), fixture::PACK_ID)
        .await
        .unwrap();
    assert!(
        public
            .items
            .iter()
            .all(|item| item.display_path != OPTIONAL)
    );
    put(&workflow, "saves/world/level.dat", b"world");

    for enabled in [true, false] {
        workflow
            .service
            .set_supplement_optional(
                workflow.lease(),
                fixture::PACK_ID,
                scoped.generation,
                &option.option_id,
                enabled,
                access.clone(),
            )
            .await
            .unwrap();
        if enabled {
            assert_eq!(
                fs::read(workflow.instance().join(OPTIONAL)).unwrap(),
                OPTIONAL_BYTES
            );
        } else {
            assert!(!workflow.instance().join(OPTIONAL).exists());
        }
        assert_eq!(
            fs::read(workflow.instance().join(MANAGED)).unwrap(),
            ORIGINAL
        );
    }
    assert_eq!(
        fs::read(workflow.instance().join("saves/world/level.dat")).unwrap(),
        b"world"
    );
    online
        .accounts
        .service
        .remove(fixture::ACCOUNT)
        .await
        .unwrap();
    assert!(
        workflow
            .service
            .supplement_options(&lease, fixture::PACK_ID, &access)
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

#[tokio::test]
async fn replay_of_an_interrupted_apply_needs_fresh_authorization() {
    let workflow = signed_workflow().await;
    let online = Online::new().await;
    online.grant_v1().await;
    install_online(&workflow, &online).await;
    let receipt = workflow
        .root()
        .join("restricted-state/public")
        .join(fixture::PACK_ID)
        .join("placements.json");
    let mut record: serde_json::Value =
        serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    record["phase"] = json!("applying");
    fs::write(&receipt, serde_json::to_vec(&record).unwrap()).unwrap();
    put(&workflow, "saves/world/level.dat", b"world");

    let events = workflow.service.subscribe();
    let started = workflow
        .service
        .repair(workflow.lease(), fixture::PACK_ID)
        .await
        .unwrap();
    assert_eq!(
        operation_end(events, started.operation_id).await.state,
        ModpackOperationState::Succeeded
    );
    assert!(!receipt.exists());
    assert!(!workflow.instance().join(MANAGED).exists());

    let lease = workflow.lease();
    let access = online.context(&lease);
    let events = workflow.service.subscribe();
    let started = workflow
        .service
        .repair_with_supplement(lease, fixture::PACK_ID, access)
        .await
        .unwrap();
    assert_eq!(
        operation_end(events, started.operation_id).await.state,
        ModpackOperationState::Succeeded
    );
    assert_eq!(
        fs::read(workflow.instance().join(MANAGED)).unwrap(),
        ORIGINAL
    );
    assert_eq!(
        fs::read(workflow.instance().join("saves/world/level.dat")).unwrap(),
        b"world"
    );
}

#[tokio::test]
async fn denied_update_deactivates_prior_files_and_preserves_public_installation() {
    let workflow = signed_workflow().await;
    let online = Online::new().await;
    online.grant_v1().await;
    install_online(&workflow, &online).await;
    put(&workflow, "mods/unmanaged.jar", b"player mod");
    public_signature(&workflow.fixtures.server, PUBLIC_V2_SIGNATURE, 2).await;
    workflow.publish_v2().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/packs/{}/2/supplement", fixture::PACK_ID)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&online.server)
        .await;

    let lease = workflow.lease();
    let access = online.context(&lease);
    let events = workflow.service.subscribe();
    let started = workflow
        .service
        .update_with_supplement(
            lease,
            fixture::PACK_ID,
            "2",
            2,
            CompatibilityMode::Native,
            access,
        )
        .await
        .unwrap();
    let progress = operation_end(events, started.operation_id).await;
    assert_eq!(
        progress.state,
        ModpackOperationState::Succeeded,
        "{progress:?}"
    );
    assert!(!workflow.instance().join(MANAGED).exists());
    assert_eq!(
        fs::read(workflow.instance().join("mods/unmanaged.jar")).unwrap(),
        b"player mod"
    );
}

#[tokio::test]
async fn authorized_install_preserves_an_unmanaged_file_at_a_supplement_destination() {
    let workflow = signed_workflow().await;
    let online = Online::new().await;
    online.grant_v1().await;
    put(&workflow, MANAGED, b"unmanaged replacement");
    install_online(&workflow, &online).await;
    assert_eq!(
        fs::read(workflow.instance().join(MANAGED)).unwrap(),
        b"unmanaged replacement"
    );
}

#[tokio::test]
async fn a_denied_delivery_keeps_the_public_installation_complete() {
    let workflow = signed_workflow().await;
    let online = Online::new().await;
    online.grant_v1().await;
    Mock::given(method("POST"))
        .and(path("/v1/delivery"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .expect(1)
        .mount(&online.server)
        .await;

    install_online(&workflow, &online).await;
    assert!(!workflow.instance().join(MANAGED).exists());
    assert!(!workflow.instance().join(OPTIONAL).exists());
    assert!(
        online
            .server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|request| !request.url.path().starts_with("/objects/"))
    );
}

async fn operation_end(
    mut events: tokio::sync::broadcast::Receiver<
        launcher_core::modpacks::progress::ModpackProgress,
    >,
    id: u32,
) -> launcher_core::modpacks::progress::ModpackProgress {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.operation_id == id && !event.state.active() {
                return event;
            }
        }
    })
    .await
    .unwrap()
}
