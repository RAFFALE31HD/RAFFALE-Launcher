use std::{fs, path::Path, process::Command};

use launcher_core::catalog::CatalogSource;

const ORIGIN: &str = "https://catalog.launcher.raffale.fr/fixture/catalog.json";
const V1: &str = include_str!("fixtures/public/v1.toml");
const V2: &str = include_str!("fixtures/public/v2.toml");

#[test]
fn builds_verifies_diffs_and_signs_two_release_bundles() {
    let fixture = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_pack-cli"))
            .current_dir(fixture.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    for (name, bytes) in [
        ("v1.toml", V1),
        ("v2.toml", V2),
        ("local.jar", "Original content"),
        ("changed.jar", "Replacement content"),
        ("optional.jar", "Optional content"),
        ("new.txt", "Additional content"),
    ] {
        fs::write(fixture.path().join(name), bytes).unwrap();
    }
    fs::write(
        fixture.path().join("cover.png"),
        include_bytes!("../../launcher-core/tests/fixtures/catalog/cover.png"),
    )
    .unwrap();
    let keys =
        minisign::KeyPair::generate_encrypted_keypair(Some("fixture passphrase".into())).unwrap();
    fs::write(fixture.path().join("public.pub"), keys.pk.to_base64()).unwrap();
    fs::write(
        fixture.path().join("private.key"),
        keys.sk.to_box(None).unwrap().into_string(),
    )
    .unwrap();
    let base_build = ["build", "--input", "v1.toml", "--origin", ORIGIN];
    run(&[base_build.as_slice(), &["--out", "v1", "--bootstrap"]].concat());
    run(&[base_build.as_slice(), &["--out", "same", "--bootstrap"]].concat());
    let catalog_path = Path::new("public/catalog.json");
    let catalog = fs::read(fixture.path().join("v1").join(catalog_path)).unwrap();
    assert_eq!(
        catalog,
        fs::read(fixture.path().join("same").join(catalog_path)).unwrap()
    );
    run(&["verify", "--bundle", "v1", "--mode", "local"]);
    for bundle in ["v1", "v2"] {
        if bundle == "v2" {
            run(&[
                "--test-public-key",
                "public.pub",
                "build",
                "--input",
                "v2.toml",
                "--out",
                "v2",
                "--origin",
                ORIGIN,
                "--baseline",
                "v1",
            ]);
            run(&["verify", "--bundle", "v2", "--mode", "local"]);
            let diff = run(&["diff", "--from", "v1", "--to", "v2"]);
            for path in ["mods/local.jar", "mods/optional.jar", "config/new.txt"] {
                assert!(diff.contains(path), "{diff}");
            }
        }
        sign_release(fixture.path(), &keys, bundle);
    }
    run(&[
        "--test-public-key",
        "public.pub",
        "build",
        "--input",
        "v2.toml",
        "--out",
        "no-op",
        "--origin",
        ORIGIN,
        "--baseline",
        "v2",
    ]);
    assert_eq!(
        fs::read(fixture.path().join("v2").join(catalog_path)).unwrap(),
        fs::read(fixture.path().join("no-op").join(catalog_path)).unwrap()
    );
}

fn sign_release(fixture: &Path, keys: &minisign::KeyPair, bundle: &str) {
    let result = Command::new(env!("CARGO_BIN_EXE_pack-cli"))
        .current_dir(fixture)
        .env("PACK_CLI_SIGNING_PASSPHRASE", "fixture passphrase")
        .args([
            "--test-public-key",
            "public.pub",
            "sign",
            "--bundle",
            bundle,
            "--key-file",
            "private.key",
            "--non-interactive",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let root = fixture.join(bundle).join("public");
    let body = fs::read(root.join("catalog.json")).unwrap();
    let signature = fs::read(root.join("catalog.json.minisig")).unwrap();
    let catalog = CatalogSource::new(ORIGIN, &keys.pk.to_base64())
        .unwrap()
        .verify_catalog(&body, &signature)
        .unwrap();
    assert_eq!(catalog.packs[0].current_version, bundle);
    assert_eq!(catalog.revision, if bundle == "v1" { 1 } else { 2 });
    assert_eq!(catalog.packs[0].image.is_some(), bundle == "v1");
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn locks_twenty_provider_releases_and_rebuilds_the_manifest_without_resolving_again() {
    use pack_cli::{bundle::Bundle, verify::local_digests};
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    let fixture = tempfile::tempdir().unwrap();
    let fixture_path = fixture.path().canonicalize().unwrap();
    let server = MockServer::start().await;
    let bytes = b"Fixture mod payload";
    let (size, hashes) = local_digests(bytes.as_slice(), 500).unwrap();
    let body = include_str!("fixtures/providers/modrinth-20.toml");
    fs::write(fixture_path.join("pack.toml"), body).unwrap();
    let keys = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    fs::write(fixture_path.join("fixture.pub"), keys.pk.to_base64()).unwrap();
    Mock::given(method("GET"))
        .and(path("/provider.jar"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
        .mount(&server)
        .await;
    for index in 1..=20 {
        let project = format!("Mod{index:05}");
        Mock::given(method("GET"))
            .and(path(format!("/v2/project/{project}/version")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "id": format!("Ver{index:05}"), "project_id": project,
                "version_number": "fixture", "date_published": "2026-01-01T00:00:00Z",
                "version_type": "release", "status": "listed",
                "game_versions": ["1.21.1"], "loaders": ["fabric"],
                "files": [{"filename":"provider.jar", "primary":true,
                    "url":"https://cdn.modrinth.com/provider.jar","size":size,
                    "hashes":{"sha512": hashes.sha512, "sha1": hashes.sha1}}],
                "dependencies":[]
            }])))
            .expect(2)
            .mount(&server)
            .await;
    }
    let run = |output: &'static str, refresh: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pack-cli"));
        command
            .current_dir(&fixture_path)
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
                ORIGIN,
                "--bootstrap",
            ]);
        if refresh {
            command.arg("--refresh-resolution");
        }
        tokio::task::spawn_blocking(move || command.output().unwrap())
    };
    for (output, refresh) in [("a", false), ("b", false), ("c", true)] {
        let result = run(output, refresh).await.unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let bundle = Bundle::open(&fixture_path.join(output)).unwrap();
        assert_eq!(bundle.manifest().unwrap().files.len(), 20);
        assert_eq!(
            bundle.raw,
            fs::read(fixture_path.join("a/public/catalog.json")).unwrap()
        );
    }
    fs::write(
        fixture_path.join("pack.toml"),
        body.replace("Controlled", "Edited"),
    )
    .unwrap();
    let rejected = run("d", false).await.unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("--refresh-resolution"));
    assert!(!fixture_path.join("d").exists());
}
