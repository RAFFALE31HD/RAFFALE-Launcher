#![cfg(debug_assertions)]

use pack_cli::transfer::Transfer;
use sha1::Sha1;
use sha2::{Digest as _, Sha256, Sha512};
use url::Url;
use wiremock::{
    Mock, MockServer, Request, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    bytes.iter().fold(
        String::with_capacity(bytes.len() * 2),
        |mut result, byte| {
            write!(result, "{byte:02x}").unwrap();
            result
        },
    )
}

fn url(value: &str) -> Url {
    Url::parse(value).unwrap()
}

#[test]
fn fixture_requires_a_bare_http_loopback_origin() {
    for invalid in [
        "https://127.0.0.1/",
        "http://localhost/",
        "http://192.0.2.1/",
        "http://user@127.0.0.1/",
        "http://127.0.0.1/base",
        "http://127.0.0.1/?key=hidden",
        "http://127.0.0.1/#hidden",
    ] {
        assert!(Transfer::for_fixture(url(invalid)).is_err());
    }
    assert!(Transfer::for_fixture(url("http://[::1]:8080/")).is_ok());
}

#[tokio::test]
async fn payload_hashes_all_bytes_and_preserves_logical_path_and_query() {
    let server = MockServer::start().await;
    let transfer = Transfer::for_fixture(url(&server.uri())).unwrap();
    let source = url("https://cdn.modrinth.com/v1/a%2Fb?file=a%2Bb");
    let body = b"artifact";
    Mock::given(method("GET"))
        .and(path("/v1/a%2Fb"))
        .and(query_param("file", "a+b"))
        .and(header("accept-encoding", "identity"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .expect(2)
        .mount(&server)
        .await;

    let (size, hashes) = transfer.payload(&source, body.len() as u64).await.unwrap();
    assert_eq!(size, body.len() as u64);
    assert_eq!(hashes.sha1.unwrap(), hex(&Sha1::digest(body)));
    assert_eq!(hashes.sha256.unwrap(), hex(&Sha256::digest(body)));
    assert_eq!(hashes.sha512.unwrap(), hex(&Sha512::digest(body)));
    assert!(transfer.payload(&source, 1).await.is_err());
}

#[tokio::test]
async fn payload_applies_origin_policy_to_every_logical_hop() {
    let server = MockServer::start().await;
    let transfer = Transfer::for_fixture(url(&server.uri())).unwrap();
    Mock::given(path("/safe"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "https://edge.forgecdn.net/next/file"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/next/file"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "../last"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/last"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes("ok"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/unsafe"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "https://evil.example/last?secret-marker"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let safe = url("https://cdn.modrinth.com/safe");
    assert_eq!(transfer.payload(&safe, 2).await.unwrap().0, 2);
    let unsafe_source = url("https://cdn.modrinth.com/unsafe?secret-marker");
    let error = transfer.payload(&unsafe_source, 2).await.unwrap_err();
    let diagnostic = format!("{error:?} {error}");
    assert!(!diagnostic.contains("secret-marker"));
    assert!(!diagnostic.contains("evil.example"));
    assert!(transfer.payload(&url(&server.uri()), 2).await.is_err());
}

#[tokio::test]
async fn objects_reject_redirects_and_enforce_the_byte_limit() {
    let server = MockServer::start().await;
    let transfer = Transfer::for_fixture(url(&server.uri())).unwrap();
    let redirect = url("https://catalog.launcher.raffale.fr/redirect");
    let object = url("https://catalog.launcher.raffale.fr/catalog.json");
    Mock::given(path("/redirect"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/catalog.json"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/catalog.json"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes("data"))
        .expect(2)
        .mount(&server)
        .await;

    assert!(transfer.object(&redirect, 8).await.is_err());
    assert!(transfer.object(&object, 3).await.is_err());
    assert_eq!(transfer.object(&object, 4).await.unwrap(), b"data");
}

#[tokio::test]
async fn transient_http_responses_retry_with_a_finite_budget() {
    let server = MockServer::start().await;
    let transfer = Transfer::for_fixture(url(&server.uri())).unwrap();
    let source = url("https://cdn.modrinth.com/retry");
    Mock::given(path("/retry"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/retry"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes("ok"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/unavailable"))
        .respond_with(ResponseTemplate::new(503))
        .expect(3)
        .mount(&server)
        .await;

    assert_eq!(transfer.payload(&source, 2).await.unwrap().0, 2);
    assert!(
        transfer
            .payload(&url("https://cdn.modrinth.com/unavailable"), 2)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn concurrent_requests_share_a_transfer_limit() {
    let server = MockServer::start().await;
    let transfer = Transfer::for_fixture(url(&server.uri())).unwrap();
    let source = url("https://cdn.modrinth.com/parallel");
    let active = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let started = active.clone();
    Mock::given(path("/parallel"))
        .respond_with(move |_: &Request| {
            started.add_permits(1);
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(200))
                .set_body_bytes("ok")
        })
        .expect(5)
        .mount(&server)
        .await;

    let requests = tokio::spawn(async move {
        let (first, second, third, fourth, fifth) = tokio::join!(
            transfer.payload(&source, 2),
            transfer.payload(&source, 2),
            transfer.payload(&source, 2),
            transfer.payload(&source, 2),
            transfer.payload(&source, 2)
        );
        assert!(
            [first, second, third, fourth, fifth]
                .into_iter()
                .all(|result| result.is_ok())
        );
    });
    active.acquire_many(4).await.unwrap().forget();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), active.acquire())
            .await
            .is_err()
    );
    requests.await.unwrap();
}

#[tokio::test]
async fn provider_credentials_are_bound_to_the_logical_api_origin() {
    use secrecy::SecretString;

    let server = MockServer::start().await;
    let transfer = Transfer::for_fixture(url(&server.uri())).unwrap();
    let key = SecretString::from("fixture-api-key");
    Mock::given(path("/v2/project/sample/version"))
        .and(query_param("loaders", "[\"fabric\"]"))
        .respond_with(|request: &Request| {
            assert!(!request.headers.contains_key("x-api-key"));
            assert!(request.headers.contains_key("user-agent"));
            ResponseTemplate::new(200).set_body_bytes("[]")
        })
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/v1/mods/1"))
        .and(header("x-api-key", "fixture-api-key"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "location",
            "https://api.modrinth.com/v2/project/sample/version",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let modrinth =
        url("https://api.modrinth.com/v2/project/sample/version?loaders=%5B%22fabric%22%5D");
    let curseforge = url("https://api.curseforge.com/v1/mods/1");
    assert_eq!(
        transfer.modrinth_metadata(&modrinth, 4).await.unwrap(),
        b"[]"
    );
    assert!(
        transfer
            .curseforge_metadata(&modrinth, 4, &key)
            .await
            .is_err()
    );
    assert!(
        transfer
            .curseforge_metadata(&curseforge, 4, &key)
            .await
            .is_err()
    );
}

async fn scripted_server(
    responses: Vec<&'static str>,
) -> (Transfer, tokio::task::JoinHandle<Vec<String>>) {
    use std::time::Duration;

    use tokio::{
        io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
        net::TcpListener,
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let transfer =
        Transfer::for_fixture(url(&format!("http://{}/", listener.local_addr().unwrap()))).unwrap();
    let task = tokio::spawn(async move {
        let mut requests = Vec::new();
        for response in responses {
            let (stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut stream = BufReader::new(stream);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                headers.push_str(&line);
            }
            stream.write_all(response.as_bytes()).await.unwrap();
            // Allow the client to consume the prefix before simulating a connection loss.
            if response == INTERRUPTED {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            stream.shutdown().await.unwrap();
            requests.push(headers.to_ascii_lowercase());
        }
        requests
    });
    (transfer, task)
}

const INTERRUPTED: &str =
    "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nETag: \"v1\"\r\nConnection: close\r\n\r\nabc";
const RESUMED: &str = "HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\nETag: \"v1\"\r\nConnection: close\r\n\r\ndef";
const WRONG_RANGE: &str = "HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 2-4/6\r\nETag: \"v1\"\r\nConnection: close\r\n\r\ncde";
const COMPLETE: &str =
    "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nETag: \"v1\"\r\nConnection: close\r\n\r\nabcdef";
const UNAVAILABLE: &str =
    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

fn digests(bytes: &[u8]) -> launcher_core::catalog::Digests {
    launcher_core::catalog::Digests {
        sha1: Some(hex(&Sha1::digest(bytes))),
        sha256: Some(hex(&Sha256::digest(bytes))),
        sha512: Some(hex(&Sha512::digest(bytes))),
    }
}

#[tokio::test]
async fn retained_partial_survives_a_failed_call_and_resumes_at_the_validated_offset() {
    let (transfer, requests) =
        scripted_server(vec![INTERRUPTED, UNAVAILABLE, UNAVAILABLE, RESUMED]).await;
    let (_directory, workspace) = staging_workspace();
    let destination = "downloads/mod.jar";
    let source = url("https://cdn.modrinth.com/mod.jar");
    let hashes = digests(b"abcdef");

    assert!(
        transfer
            .retain(&source, &workspace, destination, 6, &hashes)
            .await
            .is_err()
    );
    assert!(!workspace.path(destination).unwrap().exists());
    transfer
        .retain(&source, &workspace, destination, 6, &hashes)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path(destination).unwrap()).unwrap(),
        b"abcdef"
    );
    let requests = requests.await.unwrap();
    assert!(!requests[0].contains("range:"));
    for request in &requests[1..] {
        assert!(request.contains("range: bytes=3-\r\n"));
        assert!(request.contains("if-range: \"v1\"\r\n"));
    }
}

#[tokio::test]
async fn unsafe_range_restarts_and_a_bad_digest_preserves_previous_destination() {
    let (transfer, requests) = scripted_server(vec![INTERRUPTED, WRONG_RANGE, COMPLETE]).await;
    let (_directory, workspace) = staging_workspace();
    let destination = "mod.jar";
    let source = url("https://cdn.modrinth.com/mod.jar");
    let mut hashes = digests(b"abcdef");
    hashes.sha1 = digests(b"wrong!").sha1;
    std::fs::write(workspace.path(destination).unwrap(), b"previous").unwrap();

    assert!(
        transfer
            .retain(&source, &workspace, destination, 6, &hashes)
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read(workspace.path(destination).unwrap()).unwrap(),
        b"previous"
    );
    let requests = requests.await.unwrap();
    assert!(requests[1].contains("range: bytes=3-\r\n"));
    assert!(!requests[2].contains("range:"));
}

#[tokio::test]
async fn resumed_range_is_scoped_to_the_final_logical_url() {
    const FIRST: &str = "HTTP/1.1 302 Found\r\nLocation: https://cdn.modrinth.com/file\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    const SECOND: &str = "HTTP/1.1 302 Found\r\nLocation: https://edge.forgecdn.net/file\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (transfer, requests) = scripted_server(vec![FIRST, INTERRUPTED, SECOND, COMPLETE]).await;
    let (directory, workspace) = staging_workspace();
    let source = url("https://cdn.modrinth.com/redirect");
    transfer
        .retain(&source, &workspace, "mod.jar", 6, &digests(b"abcdef"))
        .await
        .unwrap();

    assert_eq!(
        std::fs::read(directory.path().join("mod.jar")).unwrap(),
        b"abcdef"
    );
    for request in requests.await.unwrap() {
        assert!(!request.contains("range:"));
    }
}

fn staging_workspace() -> (tempfile::TempDir, pack_cli::workspace::Workspace) {
    let directory = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let root = directory.path().canonicalize().unwrap();
    #[cfg(not(unix))]
    let root = directory.path().to_path_buf();
    let workspace = pack_cli::workspace::Workspace::open(&root).unwrap();
    (directory, workspace)
}
