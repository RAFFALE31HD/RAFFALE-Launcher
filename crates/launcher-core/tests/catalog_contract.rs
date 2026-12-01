use launcher_core::{catalog::decode_catalog, error::ErrorCode};
use serde_json::json;

const BASELINE: &str = include_str!("fixtures/catalog/baseline.json");
const SOURCE: &str = "https://catalog.launcher.raffale.fr/catalog.json";

#[test]
fn canonical_catalog_matches_the_public_schema() {
    let schema =
        serde_json::from_str(include_str!("../../../schemas/catalog.schema.json")).unwrap();
    let validator = jsonschema::draft202012::new(&schema).unwrap();
    assert!(validator.is_valid(&serde_json::from_str(BASELINE).unwrap()));
    let result = decode_catalog(BASELINE.as_bytes(), &SOURCE.parse().unwrap()).unwrap();
    assert_eq!(result.packs.len(), 3);
}

#[test]
fn rejects_duplicate_keys_and_unsafe_pack_identities() {
    let source = SOURCE.parse().unwrap();
    let duplicate = BASELINE.replacen("\"revision\": 1", "\"revision\": 1, \"revision\": 2", 1);
    assert_eq!(
        decode_catalog(duplicate.as_bytes(), &source)
            .unwrap_err()
            .code,
        ErrorCode::CatalogInvalid
    );
    let mut doc: serde_json::Value = serde_json::from_str(BASELINE).unwrap();
    doc["packs"][0]["id"] = json!("nul");
    assert_eq!(
        decode_catalog(&serde_json::to_vec(&doc).unwrap(), &source)
            .unwrap_err()
            .code,
        ErrorCode::CatalogInvalid
    );
    let restricted = include_bytes!("fixtures/catalog/restricted.json");
    assert_eq!(
        decode_catalog(restricted, &source).unwrap_err().code,
        ErrorCode::CatalogRestrictedContent
    );
}
