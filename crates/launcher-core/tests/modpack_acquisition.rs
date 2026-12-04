use std::{collections::BTreeSet, fs, io::Cursor, path::Path};

use launcher_core::{
    catalog::Archive,
    install::{
        download::Downloader,
        endpoints::Endpoints,
        model::{Digest, HashAlgorithm, hex},
    },
    modpacks::{
        cache::{Cache, CachePins},
        overrides,
    },
};
use sha1::Sha1;
use sha2::{Digest as _, Sha256, Sha512};
use tokio_util::sync::CancellationToken;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
use zip::{ZipWriter, write::SimpleFileOptions};

fn hashes(bytes: &[u8]) -> Vec<Digest> {
    vec![
        Digest::new(HashAlgorithm::Sha1, &hex(&Sha1::digest(bytes))).unwrap(),
        Digest::sha256(&hex(&Sha256::digest(bytes))).unwrap(),
    ]
}

fn signed(bytes: &[u8]) -> Vec<Digest> {
    vec![Digest::new(HashAlgorithm::Sha512, &hex(&Sha512::digest(bytes))).unwrap()]
}

fn url(path: &str) -> String {
    format!("https://cdn.modrinth.com{path}")
}

fn cache(root: &Path, server: &MockServer) -> Cache {
    let endpoints = Endpoints::fixture(server.uri().parse().unwrap()).unwrap();
    Cache::new(root, Downloader::new(endpoints).unwrap()).unwrap()
}

async fn respond(server: &MockServer, route: &str, response: ResponseTemplate, count: u64) {
    Mock::given(path(route))
        .respond_with(response)
        .expect(count)
        .mount(server)
        .await;
}

#[tokio::test]
async fn falls_back_in_order_and_reuses_the_same_object_for_both_digest_forms() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let bytes = b"pack";
    respond(
        &server,
        "/wrong",
        ResponseTemplate::new(200).set_body_bytes(b"nope"),
        1,
    )
    .await;
    respond(
        &server,
        "/mirror",
        ResponseTemplate::new(302)
            .insert_header("location", "https://mediafilez.forgecdn.net/blob?fixture=1"),
        1,
    )
    .await;
    respond(
        &server,
        "/blob",
        ResponseTemplate::new(200).set_body_bytes(bytes),
        1,
    )
    .await;
    respond(
        &server,
        "/unused",
        ResponseTemplate::new(200).set_body_bytes(bytes),
        0,
    )
    .await;
    let cache = cache(root.path(), &server);
    let token = CancellationToken::new();
    let acquired = cache
        .acquire(
            &[url("/wrong"), url("/mirror"), url("/unused")],
            4,
            hashes(bytes),
            &token,
        )
        .await
        .unwrap();
    assert_eq!(
        acquired,
        root.path()
            .canonicalize()
            .unwrap()
            .join("cache/files")
            .join(hex(&Sha512::digest(bytes)))
    );
    assert_eq!(fs::read(&acquired).unwrap(), bytes);
    assert_eq!(
        cache
            .acquire(&[url("/unused")], 4, signed(bytes), &token)
            .await
            .unwrap(),
        acquired
    );
}

#[tokio::test]
async fn rejects_unapproved_redirects_and_every_mismatched_digest_or_size() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    respond(
        &server,
        "/redirect",
        ResponseTemplate::new(302).insert_header("location", "https://other.example/forbidden"),
        1,
    )
    .await;
    respond(
        &server,
        "/forbidden",
        ResponseTemplate::new(200).set_body_bytes(b"pack"),
        0,
    )
    .await;
    respond(
        &server,
        "/body",
        ResponseTemplate::new(200).set_body_bytes(b"pack"),
        3,
    )
    .await;
    let cache = cache(root.path(), &server);
    let token = CancellationToken::new();
    assert!(
        cache
            .acquire(&[url("/redirect")], 4, signed(b"pack"), &token)
            .await
            .is_err()
    );
    assert!(
        cache
            .acquire(&[url("/body")], 3, signed(b"pack"), &token)
            .await
            .is_err()
    );
    assert!(
        cache
            .acquire(&[url("/body")], 5, signed(b"pack"), &token)
            .await
            .is_err()
    );
    let mut inconsistent = signed(b"pack");
    inconsistent.extend(hashes(b"else"));
    assert!(
        cache
            .acquire(&[url("/body")], 4, inconsistent, &token)
            .await
            .is_err()
    );
    assert!(
        !root
            .path()
            .join("cache/files")
            .join(hex(&Sha512::digest(b"pack")))
            .exists()
    );
}

#[tokio::test]
async fn rechecks_receipts_and_keeps_pinned_blobs_under_pressure() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    respond(
        &server,
        "/a",
        ResponseTemplate::new(200).set_body_bytes(b"aaaa"),
        2,
    )
    .await;
    respond(
        &server,
        "/b",
        ResponseTemplate::new(200).set_body_bytes(b"bbbb"),
        1,
    )
    .await;
    let cache = cache(root.path(), &server);
    let token = CancellationToken::new();
    let a = cache
        .acquire(&[url("/a")], 4, hashes(b"aaaa"), &token)
        .await
        .unwrap();
    let b = cache
        .acquire(&[url("/b")], 4, signed(b"bbbb"), &token)
        .await
        .unwrap();
    let receipt = root
        .path()
        .join("cache/lookup")
        .join(format!("4-{}", hex(&Sha256::digest(b"aaaa"))));
    let forged = "0".repeat(128);
    let forged_object = root.path().join("cache/files").join(&forged);
    fs::write(&forged_object, b"aaaa").unwrap();
    fs::write(&receipt, &forged).unwrap();
    assert_eq!(
        cache
            .acquire(&[url("/a")], 4, hashes(b"aaaa"), &token)
            .await
            .unwrap(),
        a
    );
    fs::remove_file(forged_object).unwrap();
    let live = root.path().join("player.txt");
    fs::write(&live, b"player").unwrap();
    assert_eq!(cache.collect(4, None).unwrap(), 0);
    let mut pins = CachePins::default();
    pins.objects.insert(hex(&Sha512::digest(b"aaaa")));
    assert_eq!(cache.collect(4, Some(&pins)).unwrap(), 4);
    assert!(!b.exists());
    assert!(a.exists());
    assert_eq!(fs::read(live).unwrap(), b"player");
}

#[tokio::test]
async fn verifies_all_archive_members_before_publishing_any_selected_member() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let token = CancellationToken::new();
    let cache = cache(root.path(), &server);
    let selected = BTreeSet::from(["config/client.txt".to_owned()]);
    for (case, members, server_bytes) in [
        (
            "bad-hash",
            vec![
                ("config/client.txt", &b"client"[..]),
                ("config/server.txt", &b"wrong!"[..]),
            ],
            &b"server"[..],
        ),
        (
            "extra-dir",
            vec![
                ("config/client.txt", &b"client"[..]),
                ("config/server.txt", &b"server"[..]),
                ("extra/", &b""[..]),
            ],
            &b"server"[..],
        ),
        (
            "duplicate",
            vec![
                ("config/client.txt", &b"client"[..]),
                ("CONFIG/client.txt", &b"client"[..]),
                ("config/server.txt", &b"server"[..]),
            ],
            &b"server"[..],
        ),
        (
            "size",
            vec![
                ("config/client.txt", &b"client"[..]),
                ("config/server.txt", &b"server"[..]),
            ],
            &b"short"[..],
        ),
        (
            "valid",
            vec![
                ("config/", &b""[..]),
                ("config/client.txt", &b"client"[..]),
                ("config/server.txt", &b"server"[..]),
            ],
            &b"server"[..],
        ),
    ] {
        let bytes = zip_bytes(members);
        let route = format!("/{case}");
        respond(
            &server,
            &route,
            ResponseTemplate::new(200).set_body_bytes(bytes.clone()),
            1,
        )
        .await;
        let mut manifest: Archive = serde_json::from_value(serde_json::json!({
            "downloads": [url(&route)],
            "size": bytes.len(),
            "hashes": file_hashes(&bytes),
            "entries": [
                member("config/client.txt", b"client", "client"),
                member("config/server.txt", server_bytes, "server")
            ],
        }))
        .unwrap();
        let result = overrides::acquire(&cache, &manifest, &selected, &token).await;
        if case == "valid" {
            let paths = result.unwrap();
            assert_eq!(paths.len(), 1);
            assert_eq!(fs::read(&paths["config/client.txt"]).unwrap(), b"client");
            assert!(
                !root
                    .path()
                    .join("cache/files")
                    .join(hex(&Sha512::digest(b"server")))
                    .exists()
            );
            manifest.downloads = vec![url("/no-transfer")];
            assert_eq!(
                overrides::acquire(&cache, &manifest, &selected, &token)
                    .await
                    .unwrap(),
                paths
            );
        } else {
            assert!(result.is_err(), "{case}");
            assert!(
                !root
                    .path()
                    .join("cache/files")
                    .join(hex(&Sha512::digest(b"client")))
                    .exists(),
                "{case}"
            );
        }
    }
}

fn zip_bytes(members: Vec<(&str, &[u8])>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in members {
        if name.ends_with('/') {
            zip.add_directory(name, SimpleFileOptions::default())
                .unwrap();
        } else {
            use std::io::Write as _;
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

fn member(path: &str, bytes: &[u8], side: &str) -> serde_json::Value {
    serde_json::json!({
        "path": path,
        "size": bytes.len(),
        "hashes": file_hashes(bytes),
        "side": side,
        "optional": false,
    })
}

fn file_hashes(bytes: &[u8]) -> serde_json::Value {
    serde_json::json!({ "sha512": hex(&Sha512::digest(bytes)) })
}

#[tokio::test]
async fn resumes_a_pinned_partial_at_the_original_redirect_target() {
    use wiremock::matchers::header;

    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let cache = cache(root.path(), &server);
    let token = CancellationToken::new();
    let urls = [url("/start")];
    let target = "https://edge.forgecdn.net/finish?fixture=1";
    let mut pins = CachePins::default();
    cache
        .pin_transfers(&urls, 8, &signed(b"abcdefgh"), &mut pins)
        .unwrap();
    let id = pins.transfers.first().unwrap();
    let transfers = root.path().join("cache/transfers");
    fs::create_dir_all(&transfers).unwrap();
    let part = transfers.join(format!("{id}.part"));
    fs::write(&part, b"abcd").unwrap();
    fs::write(
        transfers.join(format!("{id}.json")),
        serde_json::to_vec(&serde_json::json!({
            "etag": "\"stable\"",
            "source_hash": hex(&Sha256::digest(target)),
        }))
        .unwrap(),
    )
    .unwrap();
    let orphan = transfers.join(format!("{}.part", "0".repeat(64)));
    fs::write(&orphan, b"unused").unwrap();

    let lease = cache.hold(&token).await.unwrap();
    assert_eq!(cache.collect(6, Some(&pins)).unwrap(), 0);
    drop(lease);
    assert_eq!(cache.collect(6, Some(&pins)).unwrap(), 6);
    assert!(part.exists());
    assert!(!orphan.exists());

    Mock::given(path("/start"))
        .and(|request: &wiremock::Request| !request.headers.contains_key("range"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/finish"))
        .and(header("range", "bytes=4-"))
        .and(header("if-range", "\"stable\""))
        .respond_with(
            ResponseTemplate::new(206)
                .insert_header("etag", "\"stable\"")
                .insert_header("content-range", "bytes 4-7/8")
                .set_body_bytes(b"efgh"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let object = cache
        .acquire(&urls, 8, signed(b"abcdefgh"), &token)
        .await
        .unwrap();
    assert_eq!(fs::read(&object).unwrap(), b"abcdefgh");
    assert!(!part.exists());
    assert_eq!(
        cache
            .acquire(&urls, 8, hashes(b"abcdefgh"), &token)
            .await
            .unwrap(),
        object
    );
}

#[tokio::test]
async fn rejects_an_unapproved_mirror_before_any_request() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    respond(
        &server,
        "/valid",
        ResponseTemplate::new(200).set_body_bytes(b"pack"),
        0,
    )
    .await;
    respond(
        &server,
        "/invalid",
        ResponseTemplate::new(200).set_body_bytes(b"pack"),
        0,
    )
    .await;
    let cache = cache(root.path(), &server);
    assert!(
        cache
            .acquire(
                &[url("/valid"), "https://other.example/invalid".into()],
                4,
                signed(b"pack"),
                &CancellationToken::new(),
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn resumes_bytes_written_before_an_interrupted_response() {
    use std::time::Duration;

    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
    };

    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}/", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move {
        for (expected_range, response) in [
            (false, &b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nETag: \"stable\"\r\nConnection: close\r\n\r\nabcd"[..]),
            (true, &b"HTTP/1.1 206 Partial Content\r\nContent-Length: 4\r\nContent-Range: bytes 4-7/8\r\nETag: \"stable\"\r\nConnection: close\r\n\r\nefgh"[..]),
        ] {
            let (mut connection, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(connection.read_u8().await.unwrap());
            }
            let headers = String::from_utf8(request).unwrap().to_ascii_lowercase();
            assert_eq!(headers.contains("range: bytes=4-\r\n"), expected_range);
            assert_eq!(headers.contains("if-range: \"stable\"\r\n"), expected_range);
            connection.write_all(response).await.unwrap();
            connection.shutdown().await.unwrap();
        }
    });
    let endpoints = Endpoints::fixture(origin.parse().unwrap()).unwrap();
    let cache = Cache::new(root.path(), Downloader::new(endpoints).unwrap()).unwrap();
    let token = CancellationToken::new();
    let object = tokio::time::timeout(
        Duration::from_secs(5),
        cache.acquire(&[url("/interrupted")], 8, signed(b"abcdefgh"), &token),
    )
    .await
    .unwrap()
    .unwrap();
    worker.await.unwrap();
    assert_eq!(fs::read(&object).unwrap(), b"abcdefgh");
}
