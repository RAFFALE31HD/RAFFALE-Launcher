use launcher_core::{catalog::CatalogSource, error::ErrorCode};

const KEY: &str = include_str!("fixtures/catalog/fixture.pub");
const BASE: &str = "https://catalog.launcher.raffale.fr/catalog.json";
const BODY: &[u8] = include_bytes!("fixtures/catalog/baseline.json");
const SIGNATURE: &[u8] = include_bytes!("fixtures/catalog/baseline.json.minisig");

#[test]
fn verifies_exact_bytes_and_rejects_wrong_or_legacy_signatures() {
    use ErrorCode::CatalogSignatureInvalid;
    let source = CatalogSource::new(BASE, KEY).unwrap();
    assert_eq!(source.verify_catalog(BODY, SIGNATURE).unwrap().revision, 1);
    let mut changed = BODY.to_vec();
    changed[0] ^= 1;
    for (body, signature) in [
        (changed.as_slice(), SIGNATURE),
        (BODY, b"".as_slice()),
        (
            BODY,
            include_bytes!("fixtures/catalog/wrong-key.json.minisig").as_slice(),
        ),
        (
            BODY,
            include_bytes!("fixtures/catalog/legacy.json.minisig").as_slice(),
        ),
    ] {
        assert_eq!(
            source.verify_catalog(body, signature).unwrap_err().code,
            CatalogSignatureInvalid
        );
    }
    assert!(CatalogSource::new(BASE, "").is_err());
    for url in [
        "https://catalog.raffale.fr/catalog.json",
        "https://catalog.launcher.raffale.fr.example/catalog.json",
    ] {
        assert!(CatalogSource::new(url, KEY).is_err(), "{url}");
    }
}

#[test]
fn reports_schema_only_after_authorization() {
    let source = CatalogSource::new(BASE, KEY).unwrap();
    assert_eq!(
        source
            .verify_catalog(
                include_bytes!("fixtures/catalog/future.json"),
                include_bytes!("fixtures/catalog/future.json.minisig"),
            )
            .unwrap_err()
            .to_ipc()
            .params["direction"],
        "newer"
    );
}

#[path = "support/catalog.rs"]
mod support;

#[tokio::test]
async fn rejects_redirects_and_oversized_catalog_responses() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    let server = MockServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let service = support::service(&server, folder.path());
    Mock::given(method("GET"))
        .and(path("/catalog.json"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/redirected"))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/redirected"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    assert_eq!(
        service.refresh().await.issue.unwrap().code,
        ErrorCode::CatalogUnreachable
    );
    server.reset().await;
    support::response(&server, "/catalog.json", vec![0; 1024 * 1024 + 1], 5).await;
    assert_eq!(
        service.refresh().await.issue.unwrap().code,
        ErrorCode::CatalogInvalid
    );
}

#[tokio::test]
async fn missing_key_leaves_discovery_available_as_a_safe_status() {
    use launcher_core::catalog::{CatalogFreshness, CatalogService};
    let folder = tempfile::tempdir().unwrap();
    let service = CatalogService::new(
        Err(ErrorCode::CatalogNotConfigured),
        folder.path().to_owned(),
        None,
    );
    let view = service.refresh().await;
    assert_eq!(view.freshness, CatalogFreshness::Unavailable);
    assert_eq!(view.issue.unwrap().code, ErrorCode::CatalogNotConfigured);
}
