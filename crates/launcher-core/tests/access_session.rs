#[path = "support/accounts.rs"]
mod support;

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use launcher_core::{
    access::{
        AccessClient, AccessClock, AccessService, DecisionMetadata, DecisionScope, DecisionTarget,
        ProtectedCatalog, catalog::CatalogAccess,
    },
    accounts::{
        AccountService,
        endpoints::Endpoints,
        store::{RegisteredAccount, Registry, RegistryStore},
        token_store::{TokenStore, credential_location, namespace},
    },
    catalog::{CatalogService, CatalogSource},
    error::{AccessError, ErrorCode},
    ipc_types::AccountSessionState,
};
use secrecy::SecretString;
use serde_json::json;
use support::{ACCOUNT, REFRESH_CANARY, Vault, minecraft_chain};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, method, path},
};

const WIRE_ACCOUNT: &str = "01234567-89ab-cdef-0123-456789abcdef";
const OTHER: &str = "abcdef0123456789abcdef0123456789";
const CLIENT_ID: &str = "fixture";
const MINECRAFT_BEARER: &str = "Bearer fixture-minecraft-canary";
const BEARER: &str = "fixture-raffale-bearer-canary";

#[derive(Debug)]
struct Clock(AtomicU64);

impl Clock {
    fn new() -> Self {
        Self(AtomicU64::new(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        ))
    }

    fn advance(&self, seconds: u64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl AccessClock for Clock {
    fn unix_seconds(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

async fn accounts() -> (MockServer, tempfile::TempDir, AccountService) {
    let provider = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "fixture-msa-canary", "token_type":"Bearer",
        })))
        .mount(&provider)
        .await;
    minecraft_chain(&provider, 300).await;
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path().join("accounts.json"));
    let vault = Arc::new(Vault::default());
    let namespace = namespace(CLIENT_ID);
    vault
        .write(
            &credential_location(&namespace, ACCOUNT),
            &SecretString::from(REFRESH_CANARY),
        )
        .unwrap();
    let mut registry = Registry::default();
    for uuid in [ACCOUNT, OTHER] {
        registry.accounts.insert(
            uuid.into(),
            RegisteredAccount {
                uuid: uuid.into(),
                username: "Player".into(),
                namespace: namespace.clone(),
            },
        );
    }
    registry.active_uuid = Some(ACCOUNT.into());
    store.save(&registry).unwrap();
    let accounts = AccountService::new(
        store,
        vault,
        Ok(CLIENT_ID.into()),
        Endpoints::local_fixture(&provider.uri()).unwrap(),
    )
    .unwrap();
    (provider, dir, accounts)
}

async fn session(server: &MockServer, uuid: &str, expires_at: u64) {
    Mock::given(method("POST"))
        .and(path("/v1/session"))
        .and(header("authorization", MINECRAFT_BEARER))
        .and(body_json(json!({"uuid": ACCOUNT})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "uuid": uuid, "bearer": BEARER, "expiresAt": expires_at,
        })))
        .expect(1)
        .mount(server)
        .await;
}

fn client(server: &MockServer) -> AccessClient {
    AccessClient::local_fixture(&server.uri()).unwrap()
}

#[tokio::test]
async fn reuses_only_until_the_earlier_minecraft_or_raffale_expiry() {
    for (service_lifetime, advance, error) in [
        (
            600,
            301,
            AccessError::Account(ErrorCode::ReauthenticationRequired),
        ),
        (60, 60, AccessError::SessionRequired),
    ] {
        let (_provider, _dir, accounts) = accounts().await;
        let server = MockServer::start().await;
        let clock = Arc::new(Clock::new());
        session(
            &server,
            WIRE_ACCOUNT,
            clock.unix_seconds() + service_lifetime,
        )
        .await;
        Mock::given(method("GET"))
            .and(path("/v1/catalog"))
            .and(header("authorization", format!("Bearer {BEARER}")))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let service = AccessService::new(accounts, client(&server), clock.clone());
        let scope = service.activate_scope(0).await.unwrap();
        let cancel = CancellationToken::new();
        service.acquire_session(&scope, &cancel).await.unwrap();
        service.acquire_session(&scope, &cancel).await.unwrap();
        assert!(matches!(
            service.request_catalog(&scope, &cancel).await.unwrap(),
            ProtectedCatalog::Empty
        ));

        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].url.path(), "/v1/session");
        assert_eq!(requests[1].url.path(), "/v1/catalog");
        for request in &requests {
            assert!(!String::from_utf8_lossy(&request.body).contains("canary"));
        }

        clock.advance(advance);
        assert_eq!(
            service.request_catalog(&scope, &cancel).await.unwrap_err(),
            error
        );
        assert_eq!(
            server.received_requests().await.unwrap().len(),
            requests.len()
        );
        server.verify().await;
    }
}

#[tokio::test]
async fn rejects_wrong_returned_identity_without_exposing_the_bearer() {
    let (_provider, _dir, accounts) = accounts().await;
    let server = MockServer::start().await;
    let clock = Arc::new(Clock::new());
    session(&server, OTHER, clock.unix_seconds() + 60).await;
    let service = AccessService::new(accounts, client(&server), clock);
    let scope = service.activate_scope(0).await.unwrap();
    let cancel = CancellationToken::new();
    assert_eq!(
        service.acquire_session(&scope, &cancel).await,
        Err(AccessError::Account(ErrorCode::AccountMismatch))
    );
    assert_eq!(
        service.request_catalog(&scope, &cancel).await.unwrap_err(),
        AccessError::SessionRequired
    );
    let diagnostics = format!("{service:?} {scope:?}");
    for private in [ACCOUNT, OTHER, BEARER, &server.uri()] {
        assert!(!diagnostics.contains(private));
    }
}

async fn pending_exchange(server: &MockServer, clock: &Clock) -> Arc<Notify> {
    let started = Arc::new(Notify::new());
    let notify = started.clone();
    let expires = clock.unix_seconds() + 60;
    Mock::given(path("/v1/session"))
        .and(header("authorization", MINECRAFT_BEARER))
        .respond_with(move |_: &wiremock::Request| {
            notify.notify_one();
            ResponseTemplate::new(200)
                .set_body_json(json!({"uuid": ACCOUNT, "bearer": BEARER, "expiresAt": expires}))
                .set_delay(Duration::from_secs(5))
        })
        .expect(1)
        .mount(server)
        .await;
    started
}

#[tokio::test]
async fn cancellation_and_scope_retirement_stop_an_in_flight_exchange() {
    for retire in [false, true] {
        let (_provider, _dir, accounts) = accounts().await;
        let server = MockServer::start().await;
        let clock = Arc::new(Clock::new());
        let started = pending_exchange(&server, &clock).await;
        let service = AccessService::new(accounts, client(&server), clock);
        let scope = service.activate_scope(0).await.unwrap();
        let cancel = CancellationToken::new();
        let (result, ()) = tokio::join!(service.acquire_session(&scope, &cancel), async {
            tokio::time::timeout(Duration::from_secs(10), started.notified())
                .await
                .unwrap();
            if retire {
                service.activate_scope(1).await.unwrap();
            } else {
                cancel.cancel();
            }
        });
        assert_eq!(result, Err(AccessError::ViewChanged));
        server.verify().await;
    }
}

#[tokio::test]
async fn a_to_b_to_a_rejects_in_flight_exchange() {
    let (_provider, _dir, accounts) = accounts().await;
    let server = MockServer::start().await;
    let clock = Arc::new(Clock::new());
    let started = pending_exchange(&server, &clock).await;
    let service = AccessService::new(accounts.clone(), client(&server), clock);
    let scope = service.activate_scope(0).await.unwrap();
    let cancel = CancellationToken::new();
    let (result, ()) = tokio::join!(service.acquire_session(&scope, &cancel), async {
        tokio::time::timeout(Duration::from_secs(10), started.notified())
            .await
            .unwrap();
        accounts.select(OTHER).await.unwrap();
        accounts.select(ACCOUNT).await.unwrap();
    });
    assert_eq!(
        result,
        Err(AccessError::Account(ErrorCode::AccountMismatch))
    );
    let fresh = service.activate_scope(0).await.unwrap();
    assert_eq!(
        service
            .request_catalog(&fresh, &CancellationToken::new())
            .await
            .unwrap_err(),
        AccessError::SessionRequired
    );
}

#[tokio::test]
async fn observes_online_sign_in_without_a_modpacks_request_and_preserves_public_login_on_outage() {
    let (_provider, dir, accounts) = accounts().await;
    let server = MockServer::start().await;
    let entered = Arc::new(Notify::new());
    let notify = entered.clone();
    Mock::given(method("POST"))
        .and(path("/v1/session"))
        .and(header("authorization", MINECRAFT_BEARER))
        .and(body_json(json!({"uuid": ACCOUNT})))
        .respond_with(move |_: &wiremock::Request| {
            notify.notify_one();
            ResponseTemplate::new(503)
        })
        .expect(1)
        .mount(&server)
        .await;
    let service = Arc::new(AccessService::new(
        accounts.clone(),
        client(&server),
        Arc::new(Clock::new()),
    ));
    let key = include_str!("fixtures/restricted_catalog/fixture.pub");
    let catalog = CatalogService::new(
        CatalogSource::fixture(
            "https://catalog.launcher.raffale.fr/catalog.json",
            key.trim(),
            server.uri().parse().unwrap(),
        ),
        dir.path().to_owned(),
        Some(dir.path().to_owned()),
    );
    let access = CatalogAccess::new(service, key).unwrap();
    tokio::spawn(access.monitor_sessions(catalog));
    accounts.start().await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    let view = accounts.list().unwrap();
    assert_eq!(view.active_uuid.as_deref(), Some(ACCOUNT));
    assert_eq!(
        view.accounts
            .iter()
            .find(|entry| entry.uuid == ACCOUNT)
            .unwrap()
            .state,
        AccountSessionState::Ready
    );
    server.verify().await;
}

#[tokio::test]
async fn requires_https_origins_and_never_follows_redirects() {
    for origin in [
        "http://localhost",
        "https://user@example.test",
        "https://example.test/path",
        "https://example.test/?query",
        "https://example.test/#fragment",
    ] {
        assert_eq!(
            AccessClient::new(origin).unwrap_err(),
            AccessError::OriginInvalid
        );
    }
    assert!(AccessClient::new("https://unapproved.invalid/").is_err());
    assert!(AccessClient::local_fixture("http://192.0.2.1").is_err());

    let (_provider, _dir, accounts) = accounts().await;
    let server = MockServer::start().await;
    let foreign = MockServer::start().await;
    assert!(AccessClient::new(&foreign.uri()).is_err());
    assert!(foreign.received_requests().await.unwrap().is_empty());
    Mock::given(path("/v1/session"))
        .respond_with(
            ResponseTemplate::new(307)
                .insert_header("location", format!("{}/foreign-canary", foreign.uri())),
        )
        .mount(&server)
        .await;
    let service = AccessService::new(accounts, client(&server), Arc::new(Clock::new()));
    let scope = service.activate_scope(0).await.unwrap();
    assert_eq!(
        service
            .acquire_session(&scope, &CancellationToken::new())
            .await,
        Err(AccessError::ServiceUnavailable)
    );
    assert!(foreign.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn untrusted_error_body_and_private_headers_cannot_escape_or_change_safe_status() {
    let (_provider, _dir, accounts) = accounts().await;
    let server = MockServer::start().await;
    Mock::given(path("/v1/session"))
        .respond_with(
            ResponseTemplate::new(503)
                .insert_header("raffale-binding-digest", "private-binding-canary")
                .set_body_string("private-body-canary"),
        )
        .mount(&server)
        .await;
    let service = AccessService::new(accounts, client(&server), Arc::new(Clock::new()));
    let scope = service.activate_scope(0).await.unwrap();
    let error = service
        .acquire_session(&scope, &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.as_str(), "access_service_unavailable");
}

#[test]
fn decision_ordering_fences_stale_success_and_applies_older_denials() {
    use access_contract::DecisionRevisions;
    let target = DecisionTarget::Catalog;
    let mut scope = DecisionScope::default();
    let old = scope.issue(target.clone(), &[]);
    let newer = scope.issue(target.clone(), &[]);
    let revisions = DecisionRevisions {
        membership: 2,
        publication: 3,
    };
    scope.accept(&newer, revisions).unwrap();
    assert_eq!(scope.accept(&old, revisions), Err(AccessError::ViewChanged));
    scope.invalidate(&old).unwrap();
    assert!(!scope.is_current(&newer));
    assert_eq!(
        scope.accept(&newer, revisions),
        Err(AccessError::ViewChanged)
    );

    let fresh = scope.issue(target, &[]);
    for regressed in [
        DecisionRevisions {
            membership: 1,
            publication: 4,
        },
        DecisionRevisions {
            membership: 3,
            publication: 2,
        },
    ] {
        assert_eq!(
            scope.accept(&fresh, regressed),
            Err(AccessError::ViewChanged)
        );
    }
    scope.accept(&fresh, revisions).unwrap();
    assert!(scope.is_current(&fresh));
    assert_eq!(
        DecisionScope::default().accept(&fresh, revisions),
        Err(AccessError::ViewChanged)
    );
}

#[test]
fn unrelated_targets_stay_current_after_invalidation() {
    let mut scope = DecisionScope::default();
    let catalog = DecisionTarget::Catalog;
    let exact = DecisionTarget::Binding("fixture-binding".into());
    let cover = DecisionTarget::Cover("fixture-pack".into());
    let request = scope.issue(catalog.clone(), &[]);
    let card_cover = scope.issue(cover, &[catalog]);
    let exact_release = scope.issue(exact, &[]);
    let revisions = access_contract::DecisionRevisions {
        membership: 2,
        publication: 3,
    };
    scope.accept(&card_cover, revisions).unwrap();
    scope.accept(&exact_release, revisions).unwrap();
    scope.invalidate(&request).unwrap();
    assert!(!scope.is_current(&card_cover));
    assert!(scope.is_current(&exact_release));
}

#[tokio::test]
async fn protected_catalog_rejects_redirect_and_missing_metadata_and_fences_empty_results() {
    let (_provider, _dir, accounts) = accounts().await;
    let server = MockServer::start().await;
    let foreign = MockServer::start().await;
    let clock = Arc::new(Clock::new());
    session(&server, WIRE_ACCOUNT, clock.unix_seconds() + 60).await;
    let service = AccessService::new(accounts, client(&server), clock);
    let scope = service.activate_scope(0).await.unwrap();
    let cancel = CancellationToken::new();
    service.acquire_session(&scope, &cancel).await.unwrap();

    for response in [
        ResponseTemplate::new(307).insert_header("location", format!("{}/foreign", foreign.uri())),
        ResponseTemplate::new(200).set_body_json(json!([{"private": "canary"}])),
    ] {
        let mock = Mock::given(path("/v1/catalog"))
            .respond_with(response)
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        assert_eq!(
            service.request_catalog(&scope, &cancel).await.unwrap_err(),
            AccessError::ServiceUnavailable
        );
        drop(mock);
    }
    assert!(foreign.received_requests().await.unwrap().is_empty());

    Mock::given(path("/v1/catalog"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;
    assert!(matches!(
        service.request_catalog(&scope, &cancel).await.unwrap(),
        ProtectedCatalog::Empty
    ));
}

#[test]
fn decision_metadata_requires_both_revisions_and_an_exact_binding() {
    use access_contract::{
        BINDING_DIGEST, DecisionRevisions, MEMBERSHIP_REVISION, PUBLICATION_REVISION,
    };
    use reqwest::header::{HeaderMap, HeaderValue};

    let binding = access_contract::ReleaseBinding {
        kind: access_contract::TargetKind::Restricted,
        pack_id: "fixture-pack".into(),
        version: "1.0.0".into(),
        signed_manifest_digest: access_contract::digest(b"trusted fixture"),
        origin_publication_revision: 1,
        public_manifest_digest: None,
    }
    .binding_digest()
    .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(MEMBERSHIP_REVISION, HeaderValue::from_static("1"));
    assert_eq!(
        DecisionMetadata::parse(&headers).unwrap_err(),
        AccessError::ServiceUnavailable
    );
    headers.insert(PUBLICATION_REVISION, HeaderValue::from_static("3"));
    headers.insert(BINDING_DIGEST, HeaderValue::from_str(&binding).unwrap());
    let decision = DecisionMetadata::parse(&headers).unwrap().unwrap();
    assert_eq!(
        decision.validate(Some(&binding)),
        Ok(DecisionRevisions {
            membership: 1,
            publication: 3
        })
    );
    assert_eq!(
        decision.validate(None),
        Err(AccessError::ServiceUnavailable)
    );
    assert_eq!(
        decision.validate(Some("different")),
        Err(AccessError::ServiceUnavailable)
    );
    headers.append(PUBLICATION_REVISION, HeaderValue::from_static("4"));
    assert_eq!(
        DecisionMetadata::parse(&headers).unwrap_err(),
        AccessError::ServiceUnavailable
    );
}

#[test]
fn an_accepted_new_snapshot_requires_old_authorizations_to_be_refreshed() {
    use access_contract::DecisionRevisions;
    let mut decisions = launcher_core::access::DecisionScope::default();
    let pack = decisions.issue(
        launcher_core::access::DecisionTarget::Binding("installed".into()),
        &[],
    );
    decisions
        .accept(
            &pack,
            DecisionRevisions {
                membership: 1,
                publication: 2,
            },
        )
        .unwrap();
    let catalog = decisions.issue(launcher_core::access::DecisionTarget::Catalog, &[]);
    decisions
        .accept(
            &catalog,
            DecisionRevisions {
                membership: 2,
                publication: 2,
            },
        )
        .unwrap();
    assert!(!decisions.is_current(&pack));
    assert!(decisions.is_current(&catalog));
}
