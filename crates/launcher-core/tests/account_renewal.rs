#[path = "support/accounts.rs"]
mod support;

use launcher_core::accounts::{
    AccountService,
    endpoints::Endpoints,
    store::{RegisteredAccount, Registry, RegistryStore},
    token_store::{TokenStore, credential_location, namespace},
};
use launcher_core::ipc_types::AccountSessionState;
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use std::sync::Arc;
use support::{ACCOUNT, REFRESH_CANARY, Vault, eventually, minecraft_chain, mock_provider};
use wiremock::{
    Mock, ResponseTemplate,
    matchers::{method, path},
};

#[tokio::test]
async fn startup_rotation_and_expiry_are_silent_and_single_flight() {
    let log = support::LogCapture::install();
    let server = mock_provider().await;
    Mock::given(method("POST")).and(path("/token")).respond_with(
        ResponseTemplate::new(200).set_body_json(json!({"access_token":"fixture-msa-canary","refresh_token":"fixture-rotated-canary","token_type":"Bearer"}))
    ).expect(2).mount(&server).await;
    minecraft_chain(&server, 300).await;
    let (_dir, service, vault, location) = registered_service(&server);
    service.start().await.unwrap();
    let _ = tokio::join!(service.resume(), service.resume(), service.retry(ACCOUNT));
    eventually(async || service.list().unwrap().accounts[0].state == AccountSessionState::Ready)
        .await;
    assert_eq!(
        vault.read(&location).unwrap().unwrap().expose_secret(),
        "fixture-rotated-canary"
    );
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(301)).await;
    tokio::time::resume();
    let () = service.resume().await;
    eventually(async || {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|req| req.url.path() == "/minecraft/profile")
            .count()
            >= 2
    })
    .await;
    assert!(service.attempt(None).unwrap().attempt.is_none());
    service.remove(ACCOUNT).await.unwrap();
    assert!(vault.read(&location).unwrap().is_none());
    log.assert_contains("account renewal completed");
    log.assert_no_secrets(&[
        REFRESH_CANARY,
        "fixture-rotated-canary",
        "fixture-msa-canary",
        "fixture-minecraft-canary",
    ]);
}

#[tokio::test]
async fn a_provider_failure_after_the_grant_retains_the_replacement_token() {
    let server = mock_provider().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "fixture-msa-canary",
            "refresh_token": "fixture-rotated-canary",
            "token_type": "Bearer"
        })))
        .mount(&server)
        .await;
    let (_dir, service, vault, location) = registered_service(&server);
    service.start().await.unwrap();
    eventually(async || {
        service.list().unwrap().accounts[0].state == AccountSessionState::Unavailable
    })
    .await;
    assert_eq!(
        vault.read(&location).unwrap().unwrap().expose_secret(),
        "fixture-rotated-canary"
    );
}

#[tokio::test]
async fn a_refresh_completing_after_removal_cannot_restore_the_credential() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let server = mock_provider().await;
    let requested = Arc::new(AtomicBool::new(false));
    let signal = requested.clone();
    let _grant = Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(move |_: &wiremock::Request| {
            signal.store(true, Ordering::Release);
            ResponseTemplate::new(200).set_delay(Duration::from_millis(400)).set_body_json(json!({
                "access_token":"fixture-msa-canary", "refresh_token":"fixture-rotated-canary", "token_type":"Bearer"
            }))
        })
        .mount_as_scoped(&server)
        .await;
    let (_dir, service, vault, location) = registered_service(&server);
    service.start().await.unwrap();
    eventually(async || requested.load(Ordering::Acquire)).await;
    service.remove(ACCOUNT).await.unwrap();
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert!(vault.read(&location).unwrap().is_none());
    assert_eq!(service.list().unwrap().accounts, Vec::new());
}

fn registered_service(
    server: &wiremock::MockServer,
) -> (tempfile::TempDir, AccountService, Arc<Vault>, String) {
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path().join("accounts.json"));
    let vault = Arc::new(Vault::default());
    let namespace = namespace("fixture");
    let location = credential_location(&namespace, ACCOUNT);
    vault
        .write(&location, &SecretString::from(REFRESH_CANARY))
        .unwrap();
    let mut registry = Registry::default();
    registry.accounts.insert(
        ACCOUNT.into(),
        RegisteredAccount {
            uuid: ACCOUNT.into(),
            username: "Player".into(),
            namespace,
        },
    );
    registry.active_uuid = Some(ACCOUNT.into());
    store.save(&registry).unwrap();
    let service = AccountService::new(
        store,
        vault.clone(),
        Ok("fixture".into()),
        Endpoints::local_fixture(&server.uri()).unwrap(),
    )
    .unwrap();
    (dir, service, vault, location)
}

#[tokio::test]
async fn startup_retains_selection_for_revocation_and_storage_outage() {
    use launcher_core::accounts::token_store::VaultError;

    let server = mock_provider().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"invalid_grant"})))
        .expect(1)
        .mount(&server)
        .await;
    let (_dir, service, vault, location) = registered_service(&server);
    *vault.failure.lock().unwrap() = Some(VaultError::Unavailable);
    service.start().await.unwrap();
    eventually(async || {
        service.list().unwrap().accounts[0].state == AccountSessionState::Unavailable
    })
    .await;
    assert_eq!(
        service.list().unwrap().active_uuid.as_deref(),
        Some(ACCOUNT)
    );
    *vault.failure.lock().unwrap() = None;
    service.retry(ACCOUNT).await.unwrap();
    eventually(async || {
        service.list().unwrap().accounts[0].state == AccountSessionState::ReauthenticationRequired
    })
    .await;
    assert_eq!(
        service.list().unwrap().active_uuid.as_deref(),
        Some(ACCOUNT)
    );
    assert!(vault.read(&location).unwrap().is_some());
    assert!(service.attempt(None).unwrap().attempt.is_none());
}

#[tokio::test]
async fn a_refresh_without_a_replacement_preserves_the_stored_credential() {
    let server = mock_provider().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token":"fixture-msa-canary", "token_type":"Bearer"
        })))
        .mount(&server)
        .await;
    minecraft_chain(&server, 300).await;
    let (_dir, service, vault, location) = registered_service(&server);
    service.start().await.unwrap();
    eventually(async || service.list().unwrap().accounts[0].state == AccountSessionState::Ready)
        .await;
    assert_eq!(
        vault.read(&location).unwrap().unwrap().expose_secret(),
        REFRESH_CANARY
    );
}

#[tokio::test]
async fn a_vault_write_failure_keeps_the_registration_and_the_previous_credential() {
    use launcher_core::accounts::token_store::VaultError;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let server = mock_provider().await;
    let requested = Arc::new(AtomicBool::new(false));
    let signal = requested.clone();
    let _grant = Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(move |_: &wiremock::Request| {
            signal.store(true, Ordering::Release);
            ResponseTemplate::new(200).set_delay(Duration::from_millis(400)).set_body_json(json!({
                "access_token":"fixture-msa-canary", "refresh_token":"fixture-rotated-canary", "token_type":"Bearer"
            }))
        })
        .mount_as_scoped(&server)
        .await;
    let (_dir, service, vault, location) = registered_service(&server);
    service.start().await.unwrap();
    eventually(async || requested.load(Ordering::Acquire)).await;
    *vault.failure.lock().unwrap() = Some(VaultError::Unavailable);
    eventually(async || {
        service.list().unwrap().accounts[0].state == AccountSessionState::Unavailable
    })
    .await;
    *vault.failure.lock().unwrap() = None;
    assert_eq!(
        service.list().unwrap().active_uuid.as_deref(),
        Some(ACCOUNT)
    );
    assert_eq!(
        vault.read(&location).unwrap().unwrap().expose_secret(),
        REFRESH_CANARY
    );
}

#[tokio::test]
async fn an_offline_startup_keeps_the_account_selected_without_opening_sign_in() {
    let server = mock_provider().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut endpoints = Endpoints::local_fixture(&server.uri()).unwrap();
    endpoints.token =
        url::Url::parse(&format!("http://{}/token", listener.local_addr().unwrap())).unwrap();
    drop(listener);
    let (dir, _, vault, location) = registered_service(&server);
    let service = AccountService::new(
        RegistryStore::new(dir.path().join("accounts.json")),
        vault.clone(),
        Ok("fixture".into()),
        endpoints,
    )
    .unwrap();
    service.start().await.unwrap();
    eventually(async || service.list().unwrap().accounts[0].state == AccountSessionState::Offline)
        .await;
    assert_eq!(
        service.list().unwrap().active_uuid.as_deref(),
        Some(ACCOUNT)
    );
    assert!(service.attempt(None).unwrap().attempt.is_none());
    assert!(vault.read(&location).unwrap().is_some());
}

#[tokio::test]
async fn changing_selection_cancels_the_former_timer_and_renews_the_new_active_account() {
    let server = mock_provider().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token":"fixture-msa-canary", "token_type":"Bearer"
        })))
        .expect(2)
        .mount(&server)
        .await;
    minecraft_chain(&server, 300).await;
    let (dir, _, vault, _) = registered_service(&server);
    let store = RegistryStore::new(dir.path().join("accounts.json"));
    let mut registry = store.load().unwrap();
    let other = "abcdef0123456789abcdef0123456789";
    registry.accounts.insert(
        other.into(),
        RegisteredAccount {
            uuid: other.into(),
            username: "Other".into(),
            namespace: namespace("fixture"),
        },
    );
    store.save(&registry).unwrap();
    let service = AccountService::new(
        store,
        vault,
        Ok("fixture".into()),
        Endpoints::local_fixture(&server.uri()).unwrap(),
    )
    .unwrap();
    service.start().await.unwrap();
    eventually(async || service.list().unwrap().accounts[0].state == AccountSessionState::Ready)
        .await;
    service.select(other).await.unwrap();
    eventually(async || {
        service.list().unwrap().accounts[1].state == AccountSessionState::ReauthenticationRequired
    })
    .await;
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(301)).await;
    tokio::time::resume();
    assert_eq!(
        service.list().unwrap().accounts[0].state,
        AccountSessionState::Ready
    );
    service.select(ACCOUNT).await.unwrap();
    eventually(async || service.list().unwrap().accounts[0].state == AccountSessionState::Ready)
        .await;
    assert_eq!(
        service.list().unwrap().active_uuid.as_deref(),
        Some(ACCOUNT)
    );
}
