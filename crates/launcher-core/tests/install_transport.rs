use launcher_core::install::{
    archive::RelativePath,
    download::Downloader,
    endpoints::Endpoints,
    model::{Artifact, ArtifactRole, Digest},
    storage::Storage,
};
use sha2::{Digest as _, Sha256};
use tokio_util::sync::CancellationToken;
use wiremock::{MockServer, ResponseTemplate};

#[path = "support/install.rs"]
mod support;

fn artifact(body: &[u8]) -> Artifact {
    Artifact {
        role: ArtifactRole::Game,
        source: "https://piston-data.mojang.com/v1/objects/test/client.jar"
            .parse()
            .unwrap(),
        destination: RelativePath::new("versions/test/client.jar").unwrap(),
        hashes: vec![
            Digest::sha256(&launcher_core::install::model::hex(&Sha256::digest(body))).unwrap(),
        ],
        size: Some(body.len() as u64),
    }
}

#[test]
fn origin_policy_checks_role_https_port_and_credentials() {
    let endpoints = Endpoints::production();
    assert!(endpoints.allows(ArtifactRole::Game, &artifact(b"good").source));
    for url in [
        "https://piston-data.mojang.com.example.com/client.jar",
        "http://piston-data.mojang.com/client.jar",
        "https://player@piston-data.mojang.com/client.jar",
        "https://piston-data.mojang.com:8443/client.jar",
        "https://piston-data.mojang.com/client.jar?secret=x",
    ] {
        assert!(!endpoints.allows(ArtifactRole::Game, &url.parse().unwrap()));
    }
    assert!(!endpoints.allows(ArtifactRole::Asset, &artifact(b"good").source));
}

#[tokio::test]
async fn promotes_only_verified_files_and_reuses_under_concurrency() {
    let server = MockServer::start().await;
    let route = "/v1/objects/test/client.jar";
    support::response(
        &server,
        route,
        ResponseTemplate::new(200).set_body_bytes(b"valid".to_vec()),
        1,
    )
    .await;
    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    let downloader =
        Downloader::new(Endpoints::fixture(server.uri().parse().unwrap()).unwrap()).unwrap();
    let artifact = artifact(b"valid");
    let cancel = CancellationToken::new();
    let (first, second) = tokio::join!(
        downloader.ensure(&storage, &artifact, &cancel),
        downloader.ensure(&storage, &artifact, &cancel),
    );
    assert_ne!(first.unwrap(), second.unwrap());
    assert_eq!(
        std::fs::read(root.path().join("versions/test/client.jar")).unwrap(),
        b"valid"
    );
    let request = &server.received_requests().await.unwrap()[0];
    assert!(!request.headers.contains_key("authorization"));
    assert!(!request.headers.contains_key("cookie"));
}

#[tokio::test]
async fn leaves_no_final_file_after_an_invalid_response_or_disallowed_redirect() {
    for response in [
        ResponseTemplate::new(200).set_body_bytes(b"wrong".to_vec()),
        ResponseTemplate::new(302).insert_header("location", "https://example.com/redirect"),
    ] {
        let server = MockServer::start().await;
        support::response(&server, "/v1/objects/test/client.jar", response, 1).await;
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::new(root.path()).unwrap();
        let downloader =
            Downloader::new(Endpoints::fixture(server.uri().parse().unwrap()).unwrap()).unwrap();
        let expected = artifact(b"valid");
        assert!(
            downloader
                .ensure(&storage, &expected, &CancellationToken::new())
                .await
                .is_err()
        );
        assert!(!root.path().join("versions/test/client.jar").exists());
    }
}

#[tokio::test]
async fn rejects_conflicting_shared_content_after_a_restart() {
    let server = MockServer::start().await;
    support::response(
        &server,
        "/v1/objects/test/client.jar",
        ResponseTemplate::new(200).set_body_bytes(b"one".to_vec()),
        1,
    )
    .await;
    let root = tempfile::tempdir().unwrap();
    let endpoints = Endpoints::fixture(server.uri().parse().unwrap()).unwrap();
    let downloader = Downloader::new(endpoints).unwrap();
    let token = CancellationToken::new();
    downloader
        .ensure(
            &Storage::new(root.path()).unwrap(),
            &artifact(b"one"),
            &token,
        )
        .await
        .unwrap();
    let error = downloader
        .ensure(
            &Storage::new(root.path()).unwrap(),
            &artifact(b"two"),
            &token,
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(
        std::fs::read(root.path().join("versions/test/client.jar")).unwrap(),
        b"one"
    );
}

#[tokio::test]
async fn retries_transient_status_and_accepts_the_verified_response() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wiremock::{
        Mock, Request,
        matchers::{method, path},
    };
    let server = MockServer::start().await;
    let calls = AtomicUsize::new(0);
    Mock::given(method("GET"))
        .and(path("/v1/objects/test/client.jar"))
        .respond_with(move |_: &Request| {
            if calls.fetch_add(1, Ordering::Relaxed) == 0 {
                ResponseTemplate::new(503).insert_header("retry-after", "0")
            } else {
                ResponseTemplate::new(200).set_body_bytes(b"valid".to_vec())
            }
        })
        .expect(2)
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let storage = Storage::new(root.path()).unwrap();
    let downloader =
        Downloader::new(Endpoints::fixture(server.uri().parse().unwrap()).unwrap()).unwrap();
    let result = downloader
        .ensure(&storage, &artifact(b"valid"), &CancellationToken::new())
        .await;
    assert_eq!(
        result.unwrap(),
        launcher_core::install::download::Acquisition::Downloaded
    );
}

#[tokio::test]
async fn reuses_verified_shared_bytes_when_providers_publish_different_digest_algorithms() {
    use launcher_core::install::{
        download::Acquisition,
        model::{HashAlgorithm, hex},
    };
    use sha1::Sha1;

    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    support::response(
        &server,
        "/v1/objects/test/client.jar",
        ResponseTemplate::new(200).set_body_bytes(b"shared".to_vec()),
        1,
    )
    .await;
    let downloader =
        Downloader::new(Endpoints::fixture(server.uri().parse().unwrap()).unwrap()).unwrap();
    let token = CancellationToken::new();
    let stronger = artifact(b"shared");
    let mut original = stronger.clone();
    original.hashes =
        vec![Digest::new(HashAlgorithm::Sha1, &hex(&Sha1::digest(b"shared"))).unwrap()];
    downloader
        .ensure(&Storage::new(root.path()).unwrap(), &original, &token)
        .await
        .unwrap();
    assert_eq!(
        downloader
            .ensure(&Storage::new(root.path()).unwrap(), &stronger, &token)
            .await
            .unwrap(),
        Acquisition::Reused
    );
}
