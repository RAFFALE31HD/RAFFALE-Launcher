use launcher_core::install::transfer_journal::{ContentRange, strong_etag};

#[test]
fn resumes_only_with_strong_validators_and_contiguous_ranges() {
    assert_eq!(strong_etag("\"pinned\""), Some("\"pinned\""));
    assert_eq!(strong_etag("W/\"weak\""), None);
    assert_eq!(strong_etag("\"pinned\", \"other\""), None);
    let range: ContentRange = "bytes 4-7/8".parse().unwrap();
    assert!(range.completes(4, Some(8)));
    assert!(!range.completes(3, Some(8)));
    assert!(!range.completes(4, Some(9)));
    assert!("bytes 4-7/*".parse::<ContentRange>().is_err());
    assert!("bytes 4-8/8".parse::<ContentRange>().is_err());
}

#[tokio::test]
async fn reopens_strongly_bound_partial_and_requests_only_the_missing_bytes() {
    use wiremock::ResponseTemplate;

    verify_resume_scenario(
        ResponseTemplate::new(206)
            .insert_header("etag", "\"stable\"")
            .insert_header("content-range", "bytes 4-7/8")
            .set_body_bytes(b"efgh".to_vec()),
        0,
    )
    .await;
}

#[tokio::test]
async fn unsafe_partial_responses_restart_with_a_clean_full_download() {
    use wiremock::ResponseTemplate;

    for response in [
        ResponseTemplate::new(416).insert_header("content-range", "bytes */8"),
        ResponseTemplate::new(206)
            .insert_header("etag", "\"changed\"")
            .insert_header("content-range", "bytes 4-7/8")
            .set_body_bytes(b"efgh".to_vec()),
        ResponseTemplate::new(206)
            .insert_header("etag", "\"stable\"")
            .insert_header("content-range", "bytes 3-7/8")
            .set_body_bytes(b"defgh".to_vec()),
    ] {
        verify_resume_scenario(response, 1).await;
    }
}

#[tokio::test]
async fn ignored_range_uses_the_complete_response_without_appending() {
    verify_resume_scenario(
        wiremock::ResponseTemplate::new(200)
            .insert_header("etag", "\"changed\"")
            .set_body_bytes(b"abcdefgh".to_vec()),
        0,
    )
    .await;
}

async fn verify_resume_scenario(response: wiremock::ResponseTemplate, full_requests: u64) {
    use launcher_core::install::{
        archive::RelativePath,
        download::{Acquisition, Downloader},
        endpoints::Endpoints,
        model::{Artifact, ArtifactRole, Digest, hex},
        storage::Storage,
    };
    use sha2::{Digest as _, Sha256};
    use tokio_util::sync::CancellationToken;
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{header, method, path},
    };

    let body = b"abcdefgh";
    let artifact = Artifact {
        role: ArtifactRole::Game,
        source: "https://piston-data.mojang.com/test/client"
            .parse()
            .unwrap(),
        destination: RelativePath::new("versions/test/client.jar").unwrap(),
        hashes: vec![Digest::sha256(&hex(&Sha256::digest(body))).unwrap()],
        size: Some(8),
    };
    let fingerprint = hex(&Sha256::digest(serde_json::to_vec(&artifact).unwrap()));
    let root = tempfile::tempdir().unwrap();
    let store = Storage::new(root.path()).unwrap();
    let part = RelativePath::new(&format!("versions/test/.raffale-{fingerprint}.part")).unwrap();
    let record = RelativePath::new(&format!("install-work/transfers/{fingerprint}.json")).unwrap();
    std::fs::write(store.prepare(&part).unwrap(), b"abcd").unwrap();
    std::fs::write(store.prepare(&record).unwrap(), br#"{"etag":"\"stable\""}"#).unwrap();

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/test/client"))
        .and(header("range", "bytes=4-"))
        .and(header("if-range", "\"stable\""))
        .respond_with(response)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/test/client"))
        .and(|request: &Request| !request.headers.contains_key("range"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
        .expect(full_requests)
        .mount(&server)
        .await;
    let downloader =
        Downloader::new(Endpoints::fixture(server.uri().parse().unwrap()).unwrap()).unwrap();
    let store = Storage::new(root.path()).unwrap();
    assert_eq!(
        downloader
            .ensure(&store, &artifact, &CancellationToken::new())
            .await
            .unwrap(),
        Acquisition::Downloaded
    );
    assert_eq!(
        std::fs::read(store.path(&artifact.destination).unwrap()).unwrap(),
        body
    );
    assert_eq!(
        downloader
            .ensure(&store, &artifact, &CancellationToken::new())
            .await
            .unwrap(),
        Acquisition::Reused
    );
    assert!(!store.path(&record).unwrap().exists());
}
