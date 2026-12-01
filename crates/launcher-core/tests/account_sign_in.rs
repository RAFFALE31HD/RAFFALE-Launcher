#[path = "support/accounts.rs"]
mod support;

use launcher_core::accounts::{
    AccountService,
    endpoints::Endpoints,
    store::{Recovery, RegisteredAccount, Registry, RegistryStore},
    token_store::{TokenStore, VaultError, credential_location, namespace},
};
use launcher_core::ipc_types::AttemptPhase;
use secrecy::SecretString;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use support::{ACCOUNT, REFRESH_CANARY, Vault};
use tokio::sync::oneshot;

#[tokio::test]
async fn startup_recovery_only_registers_an_existing_vault_item() {
    for exists in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = RegistryStore::new(dir.path().join("accounts.json"));
        let namespace = namespace("fixture");
        let account = RegisteredAccount {
            uuid: ACCOUNT.into(),
            username: "Player".into(),
            namespace: namespace.clone(),
        };
        let mut registry = Registry::default();
        registry.recovery = Some(Recovery::Register {
            account,
            old_namespace: None,
        });
        store.save(&registry).unwrap();
        let vault = Arc::new(Vault::default());
        if exists {
            vault
                .write(
                    &credential_location(&namespace, ACCOUNT),
                    &SecretString::from(REFRESH_CANARY),
                )
                .unwrap();
        }
        let open = || {
            AccountService::new(
                store.clone(),
                vault.clone(),
                Ok("fixture".into()),
                Endpoints::production(),
            )
            .unwrap()
        };
        *vault.failure.lock().unwrap() = Some(VaultError::Unavailable);
        let unavailable = open();
        assert!(unavailable.reconcile().await.is_err());
        assert_eq!(unavailable.list().unwrap().accounts, Vec::new());
        assert!(store.load().unwrap().recovery.is_some());
        assert_eq!(
            unavailable.attempt(None).unwrap().attempt.unwrap().phase,
            AttemptPhase::RegistrationPending
        );
        *vault.failure.lock().unwrap() = None;
        let service = open();
        service.reconcile().await.unwrap();
        assert_eq!(service.list().unwrap().accounts.len(), usize::from(exists));
    }
}

#[tokio::test]
async fn browser_handoff_failure_remains_discoverable_and_cancellable() {
    let dir = tempfile::tempdir().unwrap();
    let service = AccountService::new(
        RegistryStore::new(dir.path().join("accounts.json")),
        Arc::new(Vault::default()),
        Ok("fixture".into()),
        Endpoints::production(),
    )
    .unwrap();
    let initial = service.attempt(None).unwrap();
    assert!(initial.attempt.is_none());
    let failure = service.add(None, |_| false, "Done".into()).await.unwrap();
    let attempt = failure.attempt.unwrap();
    assert_eq!(attempt.phase, AttemptPhase::FallbackAvailable);
    assert!(failure.revision > initial.revision);
    assert_eq!(
        service
            .cancel(&attempt.id)
            .await
            .unwrap()
            .attempt
            .unwrap()
            .phase,
        AttemptPhase::Cancelled
    );
}

#[tokio::test]
async fn browser_and_device_flows_register_one_identity() {
    use launcher_core::accounts::AccountEvent;
    use support::eventually;
    let log = support::LogCapture::install();
    let server = sign_in_server(true).await;
    let tmp = tempfile::tempdir().unwrap();
    let store_path = tmp.path().join("accounts.json");
    let vault = Arc::new(Vault::default());
    let service = AccountService::new(
        RegistryStore::new(store_path.clone()),
        vault.clone(),
        Ok("fixture".into()),
        Endpoints::local_fixture(&server.uri()).unwrap(),
    )
    .unwrap();
    let mut events = service.subscribe();
    complete_browser(&service).await;
    let fallback = service
        .add(None, |_| false, "Return to launcher".into())
        .await
        .unwrap()
        .attempt
        .unwrap();
    service.use_device_code(&fallback.id).await.unwrap();
    eventually(async || {
        service
            .attempt(None)
            .unwrap()
            .attempt
            .unwrap()
            .device
            .is_some()
    })
    .await;
    let instructions = service
        .attempt(None)
        .unwrap()
        .attempt
        .unwrap()
        .device
        .unwrap();
    assert_eq!(instructions.user_code, "FIXTURE-123");
    eventually(async || {
        service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::Success
    })
    .await;
    let list = service.list().unwrap();
    assert_eq!(list.active_uuid.as_deref(), Some(ACCOUNT));
    assert_eq!(list.accounts.len(), 1);
    let durable = std::fs::read_to_string(store_path).unwrap();
    let snapshots = serde_json::to_string(&service.attempt(None).unwrap()).unwrap();
    for secret in [
        REFRESH_CANARY,
        "fixture-private-device-code",
        "fixture-minecraft-canary",
        "FIXTURE-123",
    ] {
        assert!(!durable.contains(secret));
        assert!(!snapshots.contains(secret));
    }
    let mut progress = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let AccountEvent::Attempt(event) = event {
            progress.push(event);
        }
    }
    assert!(progress.iter().any(|event| {
        event
            .attempt
            .as_ref()
            .is_some_and(|a| a.phase == AttemptPhase::Committing)
    }));
    assert!(
        progress
            .windows(2)
            .all(|pair| pair[0].revision < pair[1].revision)
    );
    assert!(
        !serde_json::to_string(&progress)
            .unwrap()
            .contains("FIXTURE-123")
    );
    assert!(
        vault
            .read(&credential_location(&namespace("fixture"), ACCOUNT))
            .unwrap()
            .is_some()
    );
    service.remove(ACCOUNT).await.unwrap();
    log.assert_contains("account registered");
    log.assert_no_secrets(&[
        REFRESH_CANARY,
        "fixture-private-device-code",
        "fixture-minecraft-canary",
        "fixture-msa-canary",
        "FIXTURE-123",
        "fixture-authorization-code",
    ]);
}

async fn sign_in_server(exercise_device: bool) -> wiremock::MockServer {
    use serde_json::json;
    use support::{minecraft_chain, mock_provider};
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{body_string_contains, method, path},
    };

    let server = mock_provider().await;
    let browser_token=ResponseTemplate::new(200).set_body_json(json!({"access_token":"fixture-msa-canary","refresh_token":REFRESH_CANARY,"token_type":"Bearer"}));
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code_verifier="))
        .and(body_string_contains("code=fixture-authorization-code"))
        .and(body_string_contains(
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A",
        ))
        .respond_with(browser_token.clone())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/devicecode")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "device_code":"fixture-private-device-code","user_code":"FIXTURE-123","verification_uri":"https://www.microsoft.com/devicelogin","expires_in":30,"interval":1
    }))).expect(u64::from(exercise_device)).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains(
            "device_code=fixture-private-device-code",
        ))
        .respond_with(browser_token)
        .expect(u64::from(exercise_device))
        .mount(&server)
        .await;
    minecraft_chain(&server, 300).await;
    server
}

async fn complete_browser(service: &AccountService) {
    send_browser_callback(service, None).await;
    support::eventually(async || {
        service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::Success
    })
    .await;
}

async fn send_browser_callback(service: &AccountService, target: Option<&str>) {
    let captured = Mutex::new(None);
    service
        .add(
            target,
            |url| {
                *captured.lock().unwrap() = Some(url.clone());
                true
            },
            "Return to launcher".into(),
        )
        .await
        .unwrap();
    let authorization = captured.into_inner().unwrap().unwrap();
    let redirect = authorization
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .unwrap()
        .1;
    let state = authorization
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1;
    let mut callback = url::Url::parse(&redirect).unwrap();
    callback
        .query_pairs_mut()
        .append_pair("state", &state)
        .append_pair("code", "fixture-authorization-code");
    assert!(reqwest::get(callback).await.unwrap().status().is_success());
}

struct BlockingVault {
    vault: Vault,
    write_started: Mutex<Option<oneshot::Sender<()>>>,
    allow_write: Mutex<mpsc::Receiver<()>>,
}

impl TokenStore for BlockingVault {
    fn read(&self, location: &str) -> Result<Option<SecretString>, VaultError> {
        self.vault.read(location)
    }

    fn write(&self, location: &str, token: &SecretString) -> Result<(), VaultError> {
        let _ = self.write_started.lock().unwrap().take().unwrap().send(());
        self.allow_write
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| VaultError::Unavailable)?;
        self.vault.write(location, token)
    }

    fn delete(&self, location: &str) -> Result<(), VaultError> {
        self.vault.delete(location)
    }
}

#[tokio::test]
async fn cancellation_reports_commit_in_progress_and_startup_recovers_failed_finalization() {
    assert_commit_cutoff(None).await;
    assert_commit_cutoff(Some("fixture")).await;
    assert_commit_cutoff(Some("old-fixture")).await;
}

async fn assert_commit_cutoff(previous_client: Option<&str>) {
    let server = sign_in_server(false).await;
    let dir = tempfile::tempdir().unwrap();
    let registry_path = dir.path().join("accounts.json");
    let backup_path = dir.path().join("intent.json");
    let store = RegistryStore::new(registry_path.clone());
    let (write_started, started) = oneshot::channel();
    let (allow_write, resume) = mpsc::channel();
    let vault = Arc::new(BlockingVault {
        vault: Vault::default(),
        write_started: Mutex::new(Some(write_started)),
        allow_write: Mutex::new(resume),
    });
    if let Some(client) = previous_client {
        let mut registry = Registry::default();
        let previous_namespace = namespace(client);
        vault
            .vault
            .write(
                &credential_location(&previous_namespace, ACCOUNT),
                &SecretString::from("previous-token"),
            )
            .unwrap();
        registry.accounts.insert(
            ACCOUNT.into(),
            RegisteredAccount {
                uuid: ACCOUNT.into(),
                username: "Player".into(),
                namespace: previous_namespace,
            },
        );
        registry.active_uuid = Some(ACCOUNT.into());
        store.save(&registry).unwrap();
    }
    let open = || {
        AccountService::new(
            store.clone(),
            vault.clone(),
            Ok("fixture".into()),
            Endpoints::local_fixture(&server.uri()).unwrap(),
        )
        .unwrap()
    };
    let service = open();
    send_browser_callback(&service, previous_client.map(|_| ACCOUNT)).await;
    tokio::time::timeout(Duration::from_secs(5), started)
        .await
        .unwrap()
        .unwrap();
    let snapshot = service.attempt(None).unwrap().attempt.unwrap();
    let reply =
        tokio::time::timeout(Duration::from_millis(100), service.cancel(&snapshot.id)).await;
    assert_eq!(
        reply.unwrap().unwrap().attempt.unwrap().phase,
        AttemptPhase::Committing
    );
    let pending = store.load().unwrap();
    assert_eq!(
        pending.recovery.is_some(),
        previous_client != Some("fixture")
    );
    if previous_client.is_some() {
        allow_write.send(()).unwrap();
        support::eventually(async || {
            service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::Success
        })
        .await;
        assert_eq!(service.list().unwrap().accounts.len(), 1);
        return;
    }
    std::fs::rename(&registry_path, &backup_path).unwrap();
    std::fs::create_dir(&registry_path).unwrap();
    allow_write.send(()).unwrap();
    support::eventually(async || {
        service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::RegistrationPending
    })
    .await;
    assert_eq!(service.list().unwrap().accounts, Vec::new());
    let location = credential_location(&namespace("fixture"), ACCOUNT);
    assert!(vault.read(&location).unwrap().is_some());
    std::fs::remove_dir(&registry_path).unwrap();
    std::fs::rename(&backup_path, &registry_path).unwrap();
    let restarted = open();
    restarted.reconcile().await.unwrap();
    assert_eq!(
        restarted.list().unwrap().active_uuid.as_deref(),
        Some(ACCOUNT)
    );
    assert!(store.load().unwrap().recovery.is_none());
}

#[tokio::test]
async fn a_hostile_provider_failure_does_not_reach_ipc_or_logs() {
    use launcher_core::error::ErrorCode;
    use serde_json::json;
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{method, path},
    };

    let logs = support::LogCapture::install();
    let server = sign_in_server(false).await;
    let hostile_body = "fixture-hostile-response-canary";
    Mock::given(method("POST"))
        .and(path("/xsts/authorize"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "XErr": 2_148_916_238u64,
            "Message": hostile_body
        })))
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service = AccountService::new(
        RegistryStore::new(dir.path().join("accounts.json")),
        Arc::new(Vault::default()),
        Ok("fixture".into()),
        Endpoints::local_fixture(&server.uri()).unwrap(),
    )
    .unwrap();
    send_browser_callback(&service, None).await;
    support::eventually(async || {
        service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::Failure
    })
    .await;
    let attempt = service.attempt(None).unwrap().attempt.unwrap();
    assert_eq!(attempt.error, Some(ErrorCode::XboxParentalConsentRequired));
    let serialized = serde_json::to_string(&attempt).unwrap();
    assert!(!serialized.contains(hostile_body));
    assert!(!serialized.contains(REFRESH_CANARY));
    assert_eq!(service.list().unwrap().accounts, Vec::new());
    logs.assert_contains("account sign-in failed");
    logs.assert_no_secrets(&[
        hostile_body,
        REFRESH_CANARY,
        "fixture-msa-canary",
        "fixture-xbox-canary",
    ]);
}

#[tokio::test]
async fn a_targeted_reauthentication_cannot_replace_another_minecraft_identity() {
    use launcher_core::error::ErrorCode;
    use secrecy::ExposeSecret;

    let server = sign_in_server(false).await;
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path().join("accounts.json"));
    let mut registry = Registry::default();
    let other = "abcdef0123456789abcdef0123456789";
    let client = namespace("fixture");
    registry.accounts.insert(
        other.into(),
        RegisteredAccount {
            uuid: other.into(),
            username: "Other".into(),
            namespace: client.clone(),
        },
    );
    registry.active_uuid = Some(other.into());
    store.save(&registry).unwrap();
    let vault = Arc::new(Vault::default());
    let existing_location = credential_location(&client, other);
    vault
        .write(&existing_location, &SecretString::from("previous-token"))
        .unwrap();
    let service = AccountService::new(
        store,
        vault.clone(),
        Ok("fixture".into()),
        Endpoints::local_fixture(&server.uri()).unwrap(),
    )
    .unwrap();
    send_browser_callback(&service, Some(other)).await;
    support::eventually(async || {
        service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::Failure
    })
    .await;
    let snapshot = service.attempt(None).unwrap().attempt.unwrap();
    assert_eq!(snapshot.error, Some(ErrorCode::AccountMismatch));
    assert_eq!(service.list().unwrap().active_uuid.as_deref(), Some(other));
    assert_eq!(
        vault
            .read(&existing_location)
            .unwrap()
            .unwrap()
            .expose_secret(),
        "previous-token"
    );
    assert!(
        vault
            .read(&credential_location(&client, ACCOUNT))
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn reauthentication_after_a_client_change_removes_the_old_vault_item() {
    use secrecy::ExposeSecret;

    let server = sign_in_server(false).await;
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path().join("accounts.json"));
    let mut registry = Registry::default();
    let previous_namespace = namespace("old-fixture");
    registry.accounts.insert(
        ACCOUNT.into(),
        RegisteredAccount {
            uuid: ACCOUNT.into(),
            username: "Player".into(),
            namespace: previous_namespace.clone(),
        },
    );
    registry.active_uuid = Some(ACCOUNT.into());
    store.save(&registry).unwrap();
    let vault = Arc::new(Vault::default());
    let previous_location = credential_location(&previous_namespace, ACCOUNT);
    vault
        .write(&previous_location, &SecretString::from("previous-token"))
        .unwrap();
    let service = AccountService::new(
        store.clone(),
        vault.clone(),
        Ok("fixture".into()),
        Endpoints::local_fixture(&server.uri()).unwrap(),
    )
    .unwrap();
    send_browser_callback(&service, Some(ACCOUNT)).await;
    support::eventually(async || {
        service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::Success
    })
    .await;
    let current_namespace = namespace("fixture");
    assert_eq!(
        store.load().unwrap().accounts[ACCOUNT].namespace,
        current_namespace
    );
    assert!(vault.read(&previous_location).unwrap().is_none());
    let current_location = credential_location(&current_namespace, ACCOUNT);
    assert_eq!(
        vault
            .read(&current_location)
            .unwrap()
            .unwrap()
            .expose_secret(),
        REFRESH_CANARY
    );
    assert_eq!(service.list().unwrap().accounts.len(), 1);
}

#[tokio::test]
async fn removing_the_target_during_verification_discards_the_stale_sign_in() {
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{method, path},
    };

    let server = sign_in_server(false).await;
    let requested = Arc::new(AtomicBool::new(false));
    let signal = requested.clone();
    let _xsts = Mock::given(method("POST"))
        .and(path("/xsts/authorize"))
        .respond_with(move |_: &wiremock::Request| {
            signal.store(true, Ordering::Release);
            ResponseTemplate::new(200).set_delay(Duration::from_millis(400)).set_body_json(json!({
                "Token":"fixture-xsts-canary","DisplayClaims":{"xui":[{"uhs":"fixture-uhs-canary"}]}
            }))
        })
        .with_priority(1)
        .mount_as_scoped(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path().join("accounts.json"));
    let mut registry = Registry::default();
    let client = namespace("fixture");
    registry.accounts.insert(
        ACCOUNT.into(),
        RegisteredAccount {
            uuid: ACCOUNT.into(),
            username: "Player".into(),
            namespace: client.clone(),
        },
    );
    registry.active_uuid = Some(ACCOUNT.into());
    store.save(&registry).unwrap();
    let vault = Arc::new(Vault::default());
    let location = credential_location(&client, ACCOUNT);
    vault
        .write(&location, &SecretString::from("previous-token"))
        .unwrap();
    let service = AccountService::new(
        store,
        vault.clone(),
        Ok("fixture".into()),
        Endpoints::local_fixture(&server.uri()).unwrap(),
    )
    .unwrap();
    send_browser_callback(&service, Some(ACCOUNT)).await;
    support::eventually(async || requested.load(Ordering::Acquire)).await;
    service.remove(ACCOUNT).await.unwrap();
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert_eq!(
        service.attempt(None).unwrap().attempt.unwrap().phase,
        AttemptPhase::Cancelled
    );
    assert_eq!(service.list().unwrap().accounts, Vec::new());
    assert!(vault.read(&location).unwrap().is_none());
}

#[tokio::test]
async fn a_failed_intent_write_never_creates_a_credential() {
    use launcher_core::error::ErrorCode;

    let server = sign_in_server(false).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("accounts.json");
    let store = RegistryStore::new(path.clone());
    let vault = Arc::new(Vault::default());
    let service = AccountService::new(
        store.clone(),
        vault.clone(),
        Ok("fixture".into()),
        Endpoints::local_fixture(&server.uri()).unwrap(),
    )
    .unwrap();
    std::fs::create_dir(&path).unwrap();
    send_browser_callback(&service, None).await;
    support::eventually(async || {
        service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::Failure
    })
    .await;
    assert_eq!(
        service.attempt(None).unwrap().attempt.unwrap().error,
        Some(ErrorCode::AccountRegistryUnavailable)
    );
    assert!(
        vault
            .read(&credential_location(&namespace("fixture"), ACCOUNT))
            .unwrap()
            .is_none()
    );
    std::fs::remove_dir(&path).unwrap();
    assert!(store.load().unwrap().recovery.is_none());
}

#[tokio::test]
async fn a_failed_vault_write_leaves_the_registration_pending_until_restart() {
    let server = sign_in_server(false).await;
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path().join("accounts.json"));
    let vault = Arc::new(Vault::default());
    let open = || {
        AccountService::new(
            store.clone(),
            vault.clone(),
            Ok("fixture".into()),
            Endpoints::local_fixture(&server.uri()).unwrap(),
        )
        .unwrap()
    };
    let service = open();
    *vault.failure.lock().unwrap() = Some(VaultError::Unavailable);
    send_browser_callback(&service, None).await;
    support::eventually(async || {
        service.attempt(None).unwrap().attempt.unwrap().phase == AttemptPhase::RegistrationPending
    })
    .await;
    assert!(store.load().unwrap().recovery.is_some());
    assert_eq!(service.list().unwrap().accounts, Vec::new());
    *vault.failure.lock().unwrap() = None;
    let restarted = open();
    restarted.reconcile().await.unwrap();
    assert!(store.load().unwrap().recovery.is_none());
    assert_eq!(restarted.list().unwrap().accounts, Vec::new());
}
