use launcher_core::{catalog::decode_manifest, error::ErrorCode};
use serde_json::{Value, json};

const BASE: &[u8] = include_bytes!("fixtures/catalog/fabric-1.json");

#[test]
fn validates_the_publisher_schema_and_semantic_rules() {
    let schema =
        serde_json::from_str(include_str!("../../../schemas/manifest.schema.json")).unwrap();
    let validator = jsonschema::draft202012::new(&schema).unwrap();
    let original: Value = serde_json::from_slice(BASE).unwrap();
    assert!(validator.is_valid(&original));
    assert!(decode_manifest(BASE).is_ok());
    for (field, value, code) in [
        ("path", json!("mods"), ErrorCode::ManifestUnsafePath),
        (
            "path",
            json!("mods/../outside.jar"),
            ErrorCode::ManifestUnsafePath,
        ),
        ("path", json!("mods/CON.jar"), ErrorCode::ManifestUnsafePath),
        (
            "path",
            json!("MODS/Server.jar"),
            ErrorCode::ManifestUnsafePath,
        ),
        (
            "hashes",
            json!({"sha1":"a".repeat(40)}),
            ErrorCode::ManifestHashInvalid,
        ),
        (
            "downloads",
            json!(["https://cdn.modrinth.com.example/mod"]),
            ErrorCode::ManifestDisallowedOrigin,
        ),
        (
            "access",
            json!("restricted"),
            ErrorCode::ManifestRestrictedContent,
        ),
    ] {
        let mut manifest = original.clone();
        manifest["files"][0][field] = value;
        assert_eq!(
            decode_manifest(&serde_json::to_vec(&manifest).unwrap())
                .unwrap_err()
                .code,
            code
        );
    }
    for device in ["mods/COM1 .jar", "mods/CONIN$.jar"] {
        let mut manifest = original.clone();
        manifest["files"][0]["path"] = json!(device);
        assert_eq!(
            decode_manifest(&serde_json::to_vec(&manifest).unwrap())
                .unwrap_err()
                .code,
            ErrorCode::ManifestUnsafePath
        );
    }
    let mut original = original;
    original["files"][0]
        .as_object_mut()
        .unwrap()
        .remove("hashes");
    assert_eq!(
        decode_manifest(&serde_json::to_vec(&original).unwrap())
            .unwrap_err()
            .code,
        ErrorCode::ManifestHashMissing
    );
}

#[test]
fn applies_the_same_rules_across_direct_and_archive_inventory() {
    let mut manifest: Value = serde_json::from_slice(BASE).unwrap();
    let strong = json!({"sha1":"a".repeat(40),"sha256":"b".repeat(64)});
    manifest["overrides"] = json!({
        "archives": [{
            "downloads":["https://catalog.launcher.raffale.fr/files/override.zip"],
            "size":16, "hashes":strong, "entries":[{
                "path":"config/prefs.toml","size":4,"hashes":strong,
                "side":"both","optional":false,"forceOverwrite":true
            }]
        }]
    });
    manifest["recommendedMemoryMiB"] = json!(2048);
    let parsed = decode_manifest(&serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert_eq!(parsed.recommended_memory_mi_b, Some(2048));
    for (field, value, code) in [
        (
            "path",
            json!("mods/required.jar"),
            ErrorCode::ManifestUnsafePath,
        ),
        ("path", json!("mods/custom"), ErrorCode::ManifestUnsafePath),
        (
            "access",
            json!("restricted"),
            ErrorCode::ManifestRestrictedContent,
        ),
        ("defaultEnabled", json!(true), ErrorCode::ManifestInvalid),
    ] {
        let mut bad = manifest.clone();
        if field == "path" {
            bad["overrides"]["archives"][0]["entries"][0]["forceOverwrite"] = json!(false);
        }
        bad["overrides"]["archives"][0]["entries"][0][field] = value;
        assert_eq!(
            decode_manifest(&serde_json::to_vec(&bad).unwrap())
                .unwrap_err()
                .code,
            code
        );
    }
}
