use std::fmt::Write as _;

use launcher_core::{
    catalog::{
        CatalogSource, Loader, decode_catalog, decode_manifest, normalize_cover,
        production_catalog_key, valid_catalog_url, valid_destination, valid_pack_id,
        valid_payload_url, valid_version, validate_manifest_binding,
    },
    error::ErrorCode,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

const SOURCE: &str = "https://catalog.launcher.raffale.fr/catalog.json";
const KEY: &str = include_str!("fixtures/catalog/fixture.pub");
const CATALOG: &[u8] = include_bytes!("fixtures/catalog/baseline.json");
const SIGNATURE: &[u8] = include_bytes!("fixtures/catalog/baseline.json.minisig");
const MANIFEST: &[u8] = include_bytes!("fixtures/catalog/fabric-1.json");

#[test]
fn verifies_exact_catalog_bytes_before_decoding() {
    let source = CatalogSource::new(SOURCE, KEY).unwrap();
    let catalog = source.verify_catalog(CATALOG, SIGNATURE).unwrap();
    assert_eq!(catalog.packs[0].id, "fabric");

    let reformatted =
        serde_json::to_vec(&serde_json::from_slice::<Value>(CATALOG).unwrap()).unwrap();
    assert!(decode_catalog(&reformatted, source.url()).is_ok());
    assert_eq!(
        source
            .verify_catalog(&reformatted, SIGNATURE)
            .unwrap_err()
            .code,
        ErrorCode::CatalogSignatureInvalid
    );
    let other_key = include_str!("fixtures/catalog/different.pub");
    assert_eq!(
        CatalogSource::new(SOURCE, other_key)
            .unwrap()
            .verify_catalog(CATALOG, SIGNATURE)
            .unwrap_err()
            .code,
        ErrorCode::CatalogSignatureInvalid
    );
}

#[test]
fn exposes_the_build_time_catalog_key_without_a_fixture_fallback() {
    let configured = option_env!("RAFFALE_CATALOG_PUBLIC_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty());
    assert_eq!(production_catalog_key(), configured);
}

#[test]
fn binds_exact_manifest_bytes_and_all_catalog_identity_fields() {
    let catalog = decode_catalog(CATALOG, &Url::parse(SOURCE).unwrap()).unwrap();
    let pack = &catalog.packs[0];
    assert_eq!(
        validate_manifest_binding(MANIFEST, pack).unwrap().pack_id,
        pack.id
    );

    let mut altered = MANIFEST.to_vec();
    altered.push(b' ');
    assert!(decode_manifest(&altered).is_ok());
    assert_eq!(
        validate_manifest_binding(&altered, pack).unwrap_err().code,
        ErrorCode::ManifestHashMismatch
    );

    let mut wrong_id = pack.clone();
    wrong_id.id = "other-pack".into();
    let mut wrong_release = pack.clone();
    wrong_release.current_version = "other-release".into();
    let mut wrong_game = pack.clone();
    wrong_game.minecraft_version = "other-game".into();
    let mut wrong_loader = pack.clone();
    wrong_loader.loader = Loader::Forge;
    for entry in [wrong_id, wrong_release, wrong_game, wrong_loader] {
        assert_eq!(
            validate_manifest_binding(MANIFEST, &entry)
                .unwrap_err()
                .code,
            ErrorCode::ManifestIdentityMismatch
        );
    }

    let mut doc: Value = serde_json::from_slice(MANIFEST).unwrap();
    doc["files"][0]["downloads"] = json!(["https://cdn.modrinth.com.example/mod.jar"]);
    let raw = serde_json::to_vec(&doc).unwrap();
    let mut entry = pack.clone();
    entry.manifest.sha256.clear();
    for byte in Sha256::digest(&raw) {
        write!(entry.manifest.sha256, "{byte:02x}").unwrap();
    }
    assert_eq!(
        validate_manifest_binding(&raw, &entry).unwrap_err().code,
        ErrorCode::ManifestDisallowedOrigin
    );
}

#[test]
fn applies_publication_url_policies() {
    assert!(valid_catalog_url(&Url::parse(SOURCE).unwrap()));
    for raw in [
        "https://catalog.launcher.raffale.fr/channel/catalog.json",
        "https://catalog.launcher.raffale.fr:443/catalog.json",
    ] {
        assert!(valid_catalog_url(&Url::parse(raw).unwrap()), "{raw}");
    }
    for raw in [
        "https://catalog.launcher.raffale.fr/catalog.json?revision=1",
        "https://catalog.launcher.raffale.fr/other.json",
        "https://cdn.modrinth.com/catalog.json",
    ] {
        let url = Url::parse(raw).unwrap();
        assert!(!valid_catalog_url(&url), "{raw}");
        assert_eq!(
            decode_catalog(CATALOG, &url).unwrap_err().code,
            ErrorCode::CatalogInvalid
        );
    }
    for raw in [
        "https://catalog.launcher.raffale.fr/mod.jar",
        "https://cdn.modrinth.com:443/mod.jar?download=1",
        "https://edge.forgecdn.net/mod.jar",
        "https://mediafilez.forgecdn.net/mod.jar",
    ] {
        assert!(valid_payload_url(raw), "{raw}");
    }
    for raw in [
        "http://cdn.modrinth.com/mod.jar",
        "https://cdn.modrinth.com:444/mod.jar",
        "https://cdn.modrinth.com.example/mod.jar",
        "https://example.org/mod.jar",
        "https://user@cdn.modrinth.com/mod.jar",
        "https://cdn.modrinth.com/mod.jar#fragment",
        "/mod.jar",
    ] {
        assert!(!valid_payload_url(raw), "{raw}");
    }
}

#[test]
fn applies_portable_authoring_rules_to_ids_versions_and_destinations() {
    assert!(valid_pack_id("pack-2"));
    for id in ["Pack", "pack--2", "nul", "com1", "../pack"] {
        assert!(!valid_pack_id(id), "{id}");
    }
    assert!(valid_version("1.21-RC_1"));
    for version in ["", ".hidden", "1/2", "1+2"] {
        assert!(!valid_version(version), "{version}");
    }
    assert!(valid_destination("Mods/Example.jar"));
    for path in [
        "mods",
        "Mods/Custom/example.jar",
        "Options.txt",
        "config/../example",
        "config/CON.txt",
        "/config/example",
    ] {
        assert!(!valid_destination(path), "{path}");
    }
}

#[test]
fn accepts_only_bounded_png_covers() {
    let cover = include_bytes!("fixtures/catalog/cover.png");
    let normalized = normalize_cover(cover).unwrap();
    assert!(normalize_cover(&normalized).is_some());
    assert!(normalize_cover(b"not a PNG").is_none());

    let mut oversized = cover.to_vec();
    oversized.resize(2 * 1024 * 1024 + 1, 0);
    assert!(normalize_cover(&oversized).is_none());
}
