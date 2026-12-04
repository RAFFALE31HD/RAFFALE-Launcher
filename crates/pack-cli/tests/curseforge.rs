#![cfg(debug_assertions)]

use pack_cli::{
    providers::curseforge::{API_KEY_ENV, resolve, resolve_with_key},
    transfer::Transfer,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest as _, Sha512};
use wiremock::{
    Mock, MockServer, Request, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

const PROJECT: u64 = 123;
const TARGET: &str = "1.21.1";
const LOADER: &str = "fabric";
const KEY: &str = "curseforge-api-key-canary";
const PAYLOAD: &[u8] = b"fixture mod";
const FILE_PATH: &str = "/v1/mods/123/files/42";
const CDN_PATH: &str = "/files/fixture.jar";
const DOWNLOAD: &str = "https://edge.forgecdn.net/files/fixture.jar";

fn transfer(server: &MockServer) -> Transfer {
    Transfer::for_fixture(server.uri().parse().unwrap()).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut value, byte| {
        write!(value, "{byte:02x}").unwrap();
        value
    })
}

fn file(id: u64, date: &str) -> Value {
    json!({
        "id": id,
        "modId": PROJECT,
        "isAvailable": true,
        "fileStatus": 4,
        "fileDate": date,
        "fileLength": PAYLOAD.len(),
        "gameVersions": [TARGET, "Fabric"],
        "downloadUrl": DOWNLOAD,
        "hashes": [{ "algo": 1, "value": hex(&Sha1::digest(PAYLOAD)).to_ascii_uppercase() }]
    })
}

fn pinned_file() -> Value {
    let mut pinned = file(42, "2026-01-01T00:00:00Z");
    pinned["hashes"].as_array_mut().unwrap().push(json!({
        "algo": 2,
        "value": hex(&md5::Md5::digest(PAYLOAD)).to_ascii_uppercase()
    }));
    pinned
}

async fn metadata(server: &MockServer, route: &str, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(route))
        .and(header("x-api-key", KEY))
        .respond_with(response)
        .expect(1)
        .mount(server)
        .await;
}

async fn project(server: &MockServer, allowed: Option<bool>) {
    let mut project = json!({"id": PROJECT});
    if let Some(allowed) = allowed {
        project["allowModDistribution"] = json!(allowed);
    }
    metadata(
        server,
        "/v1/mods/123",
        ResponseTemplate::new(200).set_body_json(json!({"data": project})),
    )
    .await;
}

async fn exact_file(server: &MockServer, file: Value) {
    metadata(
        server,
        FILE_PATH,
        ResponseTemplate::new(200).set_body_json(json!({"data": file})),
    )
    .await;
}

async fn page(server: &MockServer, index: usize, files: Vec<Value>, total: usize) {
    Mock::given(method("GET"))
        .and(path("/v1/mods/123/files"))
        .and(header("x-api-key", KEY))
        .and(query_param("gameVersion", TARGET))
        .and(query_param("modLoaderType", "4"))
        .and(query_param("index", index.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": files,
            "pagination": {"index": index, "pageSize": 50, "resultCount": files.len(), "totalCount": total}
        })))
        .expect(1)
        .mount(server)
        .await;
}

async fn payload(server: &MockServer, route: &str, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(route))
        .and(|request: &Request| !request.headers.contains_key("x-api-key"))
        .respond_with(response)
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn pages_all_candidates_and_verifies_newest_exact_file_and_payload() {
    let server = MockServer::start().await;
    project(&server, Some(true)).await;
    let older = file(90, "2026-01-01T01:45:00+02:00");
    let mut incompatible = file(91, "2026-01-02T00:00:00Z");
    incompatible["gameVersions"] = json!([TARGET, "Forge"]);
    let mut processing = file(92, "2026-01-03T00:00:00Z");
    processing["fileStatus"] = json!(1);
    page(&server, 0, vec![older, incompatible], 4).await;
    page(&server, 2, vec![pinned_file(), processing], 4).await;
    exact_file(&server, pinned_file()).await;
    payload(
        &server,
        CDN_PATH,
        ResponseTemplate::new(302)
            .insert_header("location", "https://mediafilez.forgecdn.net/next"),
    )
    .await;
    payload(
        &server,
        "/next",
        ResponseTemplate::new(200).set_body_bytes(PAYLOAD),
    )
    .await;

    let result = resolve_with_key(
        &transfer(&server),
        PROJECT,
        TARGET,
        LOADER,
        None,
        None,
        &KEY.into(),
    )
    .await
    .unwrap();
    assert_eq!(result.project, PROJECT);
    assert_eq!(result.version, "42");
    assert_eq!(result.file, "42");
    assert_eq!(result.url.as_str(), DOWNLOAD);
    assert_eq!(result.size, PAYLOAD.len() as u64);
    assert_eq!(result.hashes.sha1.unwrap(), hex(&Sha1::digest(PAYLOAD)));
    assert_eq!(result.hashes.sha512.unwrap(), hex(&Sha512::digest(PAYLOAD)));
}

#[tokio::test]
async fn file_and_version_pins_resolve_only_the_requested_file() {
    for (version_pin, file_pin) in [
        (Some("42"), None),
        (None, Some("42")),
        (Some("42"), Some("42")),
    ] {
        let server = MockServer::start().await;
        project(&server, Some(true)).await;
        exact_file(&server, pinned_file()).await;
        payload(
            &server,
            CDN_PATH,
            ResponseTemplate::new(200).set_body_bytes(PAYLOAD),
        )
        .await;

        let found = resolve_with_key(
            &transfer(&server),
            PROJECT,
            TARGET,
            LOADER,
            version_pin,
            file_pin,
            &KEY.into(),
        )
        .await
        .unwrap();
        assert_eq!(found.file, "42");
    }
}

#[tokio::test]
async fn conflicting_pins_are_rejected_before_network_requests() {
    let server = MockServer::start().await;
    let error = resolve_with_key(
        &transfer(&server),
        PROJECT,
        TARGET,
        LOADER,
        Some("42"),
        Some("43"),
        &KEY.into(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("pin"));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn distribution_must_be_explicitly_allowed() {
    for allowed in [None, Some(false)] {
        let server = MockServer::start().await;
        project(&server, allowed).await;
        let error = resolve_with_key(
            &transfer(&server),
            PROJECT,
            TARGET,
            LOADER,
            None,
            Some("42"),
            &KEY.into(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("distribution"));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn metadata_access_failures_and_redirects_keep_credentials_private() {
    for response in [
        ResponseTemplate::new(403).set_body_string(KEY),
        ResponseTemplate::new(302).insert_header("location", "https://edge.forgecdn.net/redirect"),
    ] {
        let server = MockServer::start().await;
        metadata(&server, "/v1/mods/123", response).await;
        let error = resolve_with_key(
            &transfer(&server),
            PROJECT,
            TARGET,
            LOADER,
            None,
            Some("42"),
            &KEY.into(),
        )
        .await
        .unwrap_err();
        assert!(!format!("{error} {error:?}").contains(KEY));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn rejects_withheld_urls_private_urls_and_incompatible_exact_files() {
    for (field, value, diagnostic) in [
        ("downloadUrl", Value::Null, "download URL"),
        (
            "downloadUrl",
            json!("https://api.curseforge.com/private?token=secret-canary"),
            "download URL",
        ),
        (
            "downloadUrl",
            json!("https://edge.forgecdn.net/files/fixture.jar?token=secret-canary"),
            "download URL",
        ),
        ("modId", json!(124), "identity"),
        ("id", json!(43), "identity"),
        ("isAvailable", json!(false), "compatible"),
        ("gameVersions", json!([TARGET, "Forge"]), "compatible"),
        ("gameVersions", json!(["1.20.1", "Fabric"]), "compatible"),
    ] {
        let server = MockServer::start().await;
        project(&server, Some(true)).await;
        let mut selected = pinned_file();
        selected[field] = value;
        exact_file(&server, selected).await;
        let error = resolve_with_key(
            &transfer(&server),
            PROJECT,
            TARGET,
            LOADER,
            None,
            Some("42"),
            &KEY.into(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains(diagnostic));
        assert!(!format!("{error} {error:?}").contains("secret-canary"));
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }
}

#[tokio::test]
async fn exact_file_metadata_is_rechecked_after_listing() {
    let server = MockServer::start().await;
    project(&server, Some(true)).await;
    page(&server, 0, vec![pinned_file()], 1).await;
    let mut selected = pinned_file();
    selected["gameVersions"] = json!([TARGET, "Forge"]);
    exact_file(&server, selected).await;
    let error = resolve_with_key(
        &transfer(&server),
        PROJECT,
        TARGET,
        LOADER,
        None,
        None,
        &KEY.into(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("compatible"));
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn rejects_size_and_advertised_digest_mismatches() {
    for (field, value, diagnostic) in [
        (
            "hashes",
            json!([{ "algo": 1, "value": "0".repeat(40) }]),
            "SHA-1",
        ),
        (
            "hashes",
            json!([{ "algo": 2, "value": "0".repeat(32) }]),
            "MD5",
        ),
        ("fileLength", json!(PAYLOAD.len() + 1), "size"),
    ] {
        let server = MockServer::start().await;
        project(&server, Some(true)).await;
        let mut selected = pinned_file();
        selected[field] = value;
        exact_file(&server, selected).await;
        payload(
            &server,
            CDN_PATH,
            ResponseTemplate::new(200).set_body_bytes(PAYLOAD),
        )
        .await;
        let error = resolve_with_key(
            &transfer(&server),
            PROJECT,
            TARGET,
            LOADER,
            None,
            Some("42"),
            &KEY.into(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains(diagnostic));
    }
}

#[tokio::test]
async fn rejects_mismatched_listed_digests_even_when_exact_metadata_matches() {
    for (algo, length, diagnostic) in [(1, 40, "SHA-1"), (2, 32, "MD5")] {
        let server = MockServer::start().await;
        project(&server, Some(true)).await;
        let mut listed = pinned_file();
        listed["hashes"] = json!([{ "algo": algo, "value": "0".repeat(length) }]);
        page(&server, 0, vec![listed], 1).await;
        exact_file(&server, pinned_file()).await;
        payload(
            &server,
            CDN_PATH,
            ResponseTemplate::new(200).set_body_bytes(PAYLOAD),
        )
        .await;

        let error = resolve_with_key(
            &transfer(&server),
            PROJECT,
            TARGET,
            LOADER,
            None,
            None,
            &KEY.into(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains(diagnostic));
    }
}

#[tokio::test]
#[ignore = "launched with a controlled environment by environment_api_key"]
async fn environment_child() {
    let origin = std::env::var("PACK_CLI_CURSEFORGE_FIXTURE_ORIGIN").unwrap();
    let transfer = Transfer::for_fixture(origin.parse().unwrap()).unwrap();
    let result = resolve(&transfer, PROJECT, TARGET, LOADER, None, Some("42")).await;
    if std::env::var_os(API_KEY_ENV).is_some_and(|key| key == KEY) {
        assert_eq!(result.unwrap().file, "42");
    } else {
        assert!(result.unwrap_err().to_string().contains(API_KEY_ENV));
    }
}

#[tokio::test]
async fn environment_api_key() {
    let server = MockServer::start().await;
    project(&server, Some(true)).await;
    exact_file(&server, pinned_file()).await;
    payload(
        &server,
        CDN_PATH,
        ResponseTemplate::new(200).set_body_bytes(PAYLOAD),
    )
    .await;

    for key in [None, Some(" "), Some(KEY)] {
        let mut child = tokio::process::Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "environment_child", "--ignored"])
            .env("PACK_CLI_CURSEFORGE_FIXTURE_ORIGIN", server.uri())
            .env_remove(API_KEY_ENV);
        if let Some(key) = key {
            child.env(API_KEY_ENV, key);
        }
        let output = child.output().await.unwrap();
        assert!(output.status.success(), "environment fixture failed");
        for stream in [&output.stdout, &output.stderr] {
            assert!(!String::from_utf8_lossy(stream).contains(KEY));
        }
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn empty_explicit_key_fails_before_network_requests() {
    let server = MockServer::start().await;
    let key = SecretString::from("");
    assert!(
        resolve_with_key(
            &transfer(&server),
            PROJECT,
            TARGET,
            LOADER,
            None,
            None,
            &key,
        )
        .await
        .is_err()
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_locked_curseforge_file_still_needs_current_distribution_permission() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    std::fs::write(
        root.join("pack.toml"),
        r#"
schema_version = 1
pack_id = "curseforge-fixture"
release_version = "v1"
minecraft_version = "1.21.1"
loader = "fabric"
loader_version = "0.16.10"
name = "Fixture"
description = "Distribution permission fixture"
[[files]]
destination = "mods/fixture.jar"
curseforge = 123
file_pin = "42"
"#,
    )
    .unwrap();
    let keys = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    std::fs::write(root.join("fixture.pub"), keys.pk.to_base64()).unwrap();
    let run = |server: &MockServer, output: &str| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_pack-cli"));
        command
            .current_dir(&root)
            .env(API_KEY_ENV, KEY)
            .env("PACK_CLI_FIXTURE_HTTP", server.uri())
            .args([
                "--test-public-key",
                "fixture.pub",
                "build",
                "--input",
                "pack.toml",
                "--out",
                output,
                "--origin",
                "https://catalog.launcher.raffale.fr/catalog.json",
                "--bootstrap",
            ]);
        tokio::task::spawn_blocking(move || command.output().unwrap())
    };

    let authorized = MockServer::start().await;
    project(&authorized, Some(true)).await;
    exact_file(&authorized, pinned_file()).await;
    Mock::given(method("GET"))
        .and(path(CDN_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(PAYLOAD))
        .mount(&authorized)
        .await;
    let built = run(&authorized, "first").await.unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );

    let withdrawn = MockServer::start().await;
    project(&withdrawn, Some(false)).await;
    let rejected = run(&withdrawn, "rebuild").await.unwrap();
    assert!(!rejected.status.success());
    let diagnostic = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        diagnostic.contains("mods/fixture.jar") && diagnostic.contains("distribution permission")
    );
    assert!(!diagnostic.contains(KEY));
    assert!(!root.join("rebuild").exists());
}
