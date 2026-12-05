use std::{fs, process::Command};

use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

#[tokio::test]
async fn rejects_a_dead_source_and_revalidates_every_mirror() {
    let fixture = tempfile::tempdir().unwrap();
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/primary"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"same"))
        .mount(&mock)
        .await;
    let mirror = Mock::given(method("GET"))
        .and(path("/mirror"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"same"))
        .mount_as_scoped(&mock)
        .await;

    fs::write(
        fixture.path().join("pack.toml"),
        r#"
schema_version = 1
pack_id = "fixture"
release_version = "v1"
minecraft_version = "1.21.1"
loader = "fabric"
loader_version = "exact"
name = "Fixture"
description = "Public fixture"
[[files]]
destination = "mods/example.jar"
url = "https://cdn.modrinth.com/primary"
mirrors = ["https://cdn.modrinth.com/mirror"]
"#,
    )
    .unwrap();
    let keys = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    fs::write(fixture.path().join("fixture.pub"), keys.pk.to_base64()).unwrap();
    let run = |args: &'static [&'static str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pack-cli"));
        command
            .current_dir(fixture.path())
            .env("PACK_CLI_FIXTURE_HTTP", mock.uri())
            .args(["--test-public-key", "fixture.pub"])
            .args(args);
        tokio::task::spawn_blocking(move || command.output().unwrap())
    };
    let built = run(&[
        "build",
        "--input",
        "pack.toml",
        "--out",
        "bundle",
        "--origin",
        "https://catalog.launcher.raffale.fr/catalog.json",
        "--bootstrap",
    ])
    .await
    .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    drop(mirror);
    let dead = run(&["verify", "--bundle", "bundle", "--mode", "local"])
        .await
        .unwrap();
    assert!(!dead.status.success());
    assert!(String::from_utf8_lossy(&dead.stderr).contains("mods/example.jar"));
    Mock::given(method("GET"))
        .and(path("/mirror"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"diff"))
        .mount(&mock)
        .await;
    let mismatch = run(&["verify", "--bundle", "bundle", "--mode", "local"])
        .await
        .unwrap();
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("mods/example.jar"));
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("digest does not match"));
    assert!(!String::from_utf8_lossy(&mismatch.stderr).contains("https://"));
}
