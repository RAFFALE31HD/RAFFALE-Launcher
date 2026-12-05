#![cfg(debug_assertions)]

use std::{fmt::Write as _, fs, path::Path};

use pack_cli::{
    authoring::PackDescription,
    build::{BuildRequest, build},
    providers::modrinth::resolve,
    transfer::Transfer,
};
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha512};
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, header_exists, method, path, query_param},
};

const PROJECT: &str = "Project1";
const MINECRAFT: &str = "1.21.1";
const LOADER: &str = "fabric";
const DATE: &str = "2025-01-02T03:04:05Z";
const SHA1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const FIXTURE: &str = include_str!("fixtures/providers/modrinth-20.toml");

fn file(name: &str, primary: bool) -> Value {
    json!({
        "filename": name,
        "primary": primary,
        "url": "https://cdn.modrinth.com/data/fixture/mod.jar",
        "size": 42,
        "hashes": {"sha1": SHA1, "sha512": "b".repeat(128)}
    })
}

fn version(project: &str, id: &str, date: &str) -> Value {
    json!({
        "id": id,
        "project_id": project,
        "version_number": "1.0.0",
        "date_published": date,
        "version_type": "release",
        "status": "listed",
        "game_versions": [MINECRAFT],
        "loaders": [LOADER],
        "files": [file("mod.jar", true)],
        "dependencies": []
    })
}

fn versions(project: &str, body: &[Value]) -> Mock {
    Mock::given(method("GET"))
        .and(path(format!("/v2/project/{project}/version")))
        .and(query_param("game_versions", r#"["1.21.1"]"#))
        .and(query_param("loaders", r#"["fabric"]"#))
        .and(header(
            "user-agent",
            concat!("RAFFALE-pack-cli/", env!("CARGO_PKG_VERSION")),
        ))
        .and(|request: &wiremock::Request| !request.headers.contains_key("authorization"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
}

fn transfer(server: &MockServer) -> Transfer {
    Transfer::for_fixture(Url::parse(&server.uri()).unwrap()).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(result, "{byte:02x}").unwrap();
    }
    result
}

fn downloadable_version(id: &str, date: &str, path: &str, payload: &[u8]) -> Value {
    let mut release = version("Mod00001", id, date);
    release["files"][0] = json!({
        "filename": "mod.jar",
        "primary": true,
        "url": format!("https://cdn.modrinth.com{path}"),
        "size": payload.len(),
        "hashes": {
            "sha1": hex(&Sha1::digest(payload)),
            "sha512": hex(&Sha512::digest(payload)),
        },
    });
    release
}

#[tokio::test]
async fn rebuild_uses_verified_locked_payload_and_refresh_rechecks_required_dependencies() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("pack.toml");
    let first_two_sections = FIXTURE.split("[[files]]").take(2).collect::<Vec<_>>();
    fs::write(&input, first_two_sections.join("[[files]]")).unwrap();
    let origin = Url::parse("https://catalog.launcher.raffale.fr/catalog.json").unwrap();
    let server = MockServer::start().await;
    let transfer = transfer(&server);
    let first = directory.path().join("first");
    let rebuilt = directory.path().join("rebuilt");
    let refreshed = directory.path().join("refreshed");
    let request = |output, refresh_resolution| BuildRequest {
        input: &input,
        output,
        origin: &origin,
        baseline: None,
        trust: None,
        mrpack: None,
        refresh_resolution,
    };
    let old = downloadable_version("VersionA", DATE, "/old.jar", b"first fixture file");
    let mut new = downloadable_version(
        "VersionB",
        "2025-02-01T00:00:00Z",
        "/new.jar",
        b"updated fixture file",
    );
    versions("Mod00001", std::slice::from_ref(&old))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/old.jar"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"first fixture file"))
        .expect(2)
        .mount(&server)
        .await;
    build(request(&first, false), &transfer).await.unwrap();
    build(request(&rebuilt, false), &transfer).await.unwrap();
    let manifest = "public/packs/modrinth-fixture/v1.json";
    let first_manifest = fs::read(first.join(manifest)).unwrap();
    assert_eq!(first_manifest, fs::read(rebuilt.join(manifest)).unwrap());
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
    server.verify().await;
    server.reset().await;

    new["dependencies"] = json!([{"dependency_type": "required", "project_id": "Missing1"}]);
    versions("Mod00001", &[old.clone(), new.clone()])
        .expect(1)
        .mount(&server)
        .await;
    let error = build(request(&refreshed, true), &transfer)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("missing from the authored pack"),
        "{error}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    assert!(!refreshed.exists());
    server.verify().await;
    server.reset().await;

    new["dependencies"] = json!([]);
    versions("Mod00001", &[old, new])
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/new.jar"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"updated fixture file"))
        .expect(1)
        .mount(&server)
        .await;
    build(request(&refreshed, true), &transfer).await.unwrap();
    assert_ne!(first_manifest, fs::read(refreshed.join(manifest)).unwrap());
}

#[tokio::test]
async fn resolves_twenty_authored_projects_and_rechecks_provider_filters() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/providers/modrinth-20.toml");
    let (pack, _) = PackDescription::load(&fixture).unwrap();
    assert_eq!(pack.files.len(), 20);
    let server = MockServer::start().await;
    let transfer = transfer(&server);
    for (index, entry) in pack.files.iter().enumerate() {
        let project = entry.modrinth.as_deref().unwrap();
        let exact_id = format!("Ver{:05}", index + 1);
        let mut other_game = version(project, "OtherGame", "2026-01-01T00:00:00Z");
        other_game["game_versions"] = json!(["1.21.4"]);
        let mut other_loader = version(project, "OtherLdr", "2026-01-01T00:00:00Z");
        other_loader["loaders"] = json!(["quilt"]);
        let mut draft = version(project, "Draft123", "2026-01-01T00:00:00Z");
        draft["status"] = json!("draft");
        let mut beta = version(project, "Beta1234", "2026-01-01T00:00:00Z");
        beta["version_type"] = json!("beta");
        versions(
            project,
            &[
                other_game,
                other_loader,
                draft,
                beta,
                version("OtherPrj", "WrongPrj", "2026-01-01T00:00:00Z"),
                version(project, &exact_id, DATE),
            ],
        )
        .expect(1)
        .mount(&server)
        .await;
        let selection = resolve(
            &transfer,
            project,
            &pack.minecraft_version,
            LOADER,
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(selection.project, project);
        assert_eq!(selection.version, exact_id);
        assert_eq!(selection.file, "mod.jar");
        assert_eq!(selection.url.host_str(), Some("cdn.modrinth.com"));
        assert_eq!(selection.size, 42);
        assert_eq!(selection.hashes.sha1.as_deref(), Some(SHA1));
        assert_eq!(selection.hashes.sha512.unwrap(), "b".repeat(128));
        assert!(selection.hashes.sha256.is_none());
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 20);
}

#[tokio::test]
async fn orders_publication_instants_and_replays_an_exact_selection_after_refresh() {
    let server = MockServer::start().await;
    let transfer = transfer(&server);
    let a = version(PROJECT, "VersionA", "2025-01-02T03:04:05.100Z");
    let b = version(PROJECT, "VersionB", "2025-01-02T03:04:05.1Z");
    let older = version(PROJECT, "VersionZ", DATE);
    versions(PROJECT, &[b.clone(), older.clone(), a.clone()])
        .expect(1)
        .mount(&server)
        .await;
    let locked = resolve(&transfer, PROJECT, MINECRAFT, LOADER, None, None)
        .await
        .unwrap();
    assert_eq!(locked.version, "VersionB");

    server.reset().await;
    versions(
        PROJECT,
        &[
            a,
            older,
            version(PROJECT, "VersionC", "2025-01-02T03:04:05.2Z"),
            b,
        ],
    )
    .expect(2)
    .mount(&server)
    .await;
    let rebuilt = resolve(
        &transfer,
        PROJECT,
        MINECRAFT,
        LOADER,
        Some(&locked.version),
        Some(&locked.file),
    )
    .await
    .unwrap();
    let refreshed = resolve(&transfer, PROJECT, MINECRAFT, LOADER, None, None)
        .await
        .unwrap();
    assert_eq!(rebuilt.version, locked.version);
    assert_eq!(rebuilt.file, locked.file);
    assert_eq!(rebuilt.url, locked.url);
    assert_eq!(refreshed.version, "VersionC");
}

#[tokio::test]
async fn selects_the_primary_or_pinned_file_and_rejects_ambiguous_pins() {
    let server = MockServer::start().await;
    let transfer = transfer(&server);
    let mut selected = version(PROJECT, "VersionA", DATE);
    selected["files"] = json!([file("extra+build.jar", false), file("mod.jar", true)]);
    let mut ambiguous = version(PROJECT, "VersionB", "2025-01-01T00:00:00Z");
    ambiguous["files"] = json!([file("first.jar", false), file("second.jar", false)]);
    versions(PROJECT, &[ambiguous, selected])
        .expect(5)
        .mount(&server)
        .await;
    assert_eq!(
        resolve(&transfer, PROJECT, MINECRAFT, LOADER, None, None)
            .await
            .unwrap()
            .file,
        "mod.jar"
    );
    assert_eq!(
        resolve(
            &transfer,
            PROJECT,
            MINECRAFT,
            LOADER,
            Some("VersionA"),
            Some("extra+build.jar")
        )
        .await
        .unwrap()
        .file,
        "extra+build.jar"
    );
    for (version_pin, file_pin, diagnostic) in [
        (Some("VersionB"), None, "primary"),
        (Some("1.0.0"), None, "ambiguous"),
        (Some("VersionA"), Some("missing.jar"), "file pin"),
    ] {
        let error = resolve(&transfer, PROJECT, MINECRAFT, LOADER, version_pin, file_pin)
            .await
            .unwrap_err();
        assert!(error.to_string().contains(diagnostic), "{error}");
    }
}

#[tokio::test]
async fn an_incompatible_exact_id_cannot_match_another_versions_number() {
    let server = MockServer::start().await;
    let transfer = transfer(&server);
    let mut wrong_game = version(PROJECT, "VersionA", DATE);
    wrong_game["game_versions"] = json!(["1.21.4"]);
    let mut other = version(PROJECT, "VersionB", DATE);
    other["version_number"] = json!("VersionA");
    versions(PROJECT, &[wrong_game, other])
        .expect(1)
        .mount(&server)
        .await;
    let error = resolve(
        &transfer,
        PROJECT,
        MINECRAFT,
        LOADER,
        Some("VersionA"),
        None,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("No eligible"));
}

#[tokio::test]
async fn canonicalizes_slugs_and_reports_required_dependencies_without_fetching_payloads() {
    let server = MockServer::start().await;
    let transfer = transfer(&server);
    let slug = "fixture-mod";
    Mock::given(method("GET"))
        .and(path("/v2/project/fixture-mod"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": PROJECT, "slug": slug})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/version/DepVers1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "DepVers1", "project_id": "DepProj2"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let mut selected = version(PROJECT, "VersionA", DATE);
    selected["dependencies"] = json!([
        {"dependency_type": "required", "project_id": "DepProj1"},
        {"dependency_type": "required", "version_id": "DepVers1"},
        {"dependency_type": "required", "project_id": "DepProj1"},
        {"dependency_type": "optional", "project_id": "Optional"}
    ]);
    versions(slug, &[selected]).expect(1).mount(&server).await;
    let selection = resolve(&transfer, slug, MINECRAFT, LOADER, None, None)
        .await
        .unwrap();
    assert_eq!(selection.project, PROJECT);
    assert_eq!(selection.required_dependencies, ["DepProj1", "DepProj2"]);
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn rejects_unidentifiable_dependencies_and_invalid_file_metadata() {
    let server = MockServer::start().await;
    let transfer = transfer(&server);
    for (pointer, value, diagnostic) in [
        (
            "/dependencies",
            json!([{"dependency_type": "required", "file_name": "external.jar"}]),
            "dependency",
        ),
        (
            "/files/0/url",
            json!("https://cdn.modrinth.com.example/mod.jar?secret-marker"),
            "URL",
        ),
        (
            "/files/0/url",
            json!("https://cdn.modrinth.com/mod.jar?signature=secret-marker"),
            "URL",
        ),
        ("/files/0/hashes/sha512", json!("bad"), "digest"),
    ] {
        server.reset().await;
        let mut invalid = version(PROJECT, "VersionA", DATE);
        *invalid.pointer_mut(pointer).unwrap() = value;
        versions(PROJECT, &[invalid]).expect(1).mount(&server).await;
        let error = resolve(&transfer, PROJECT, MINECRAFT, LOADER, None, None)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(diagnostic), "{error}");
        assert!(!error.contains("secret-marker"));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn rejects_unsafe_project_locator_before_any_request() {
    let server = MockServer::start().await;
    let transfer = transfer(&server);
    Mock::given(header_exists("user-agent"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    assert!(
        resolve(&transfer, "../project", MINECRAFT, LOADER, None, None)
            .await
            .is_err()
    );
}
