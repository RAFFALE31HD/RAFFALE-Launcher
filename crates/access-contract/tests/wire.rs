use access_contract::{
    ContractError, FileSide, ProtectedFile, ReleaseBinding, SessionRequest, TargetKind,
    decode_files, decode_manifest, digest, verify_signed_bytes,
};

const PUBLIC_CATALOG: &[u8] =
    include_bytes!("../../launcher-core/tests/fixtures/catalog/baseline.json");
const PUBLIC_SIGNATURE: &str =
    include_str!("../../launcher-core/tests/fixtures/catalog/baseline.json.minisig");
const FIXTURE_KEY: &str = include_str!("../../launcher-core/tests/fixtures/catalog/fixture.pub");

#[test]
fn session_exchange_body_contains_only_the_expected_uuid() {
    let uuid = "0123456789abcdef0123456789abcdef";
    let request = SessionRequest { uuid: uuid.into() };
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        serde_json::json!({"uuid": uuid})
    );
    for obsolete in ["challengeId", "verifier", "profileName", "accessToken"] {
        let mut body = serde_json::json!({"uuid": uuid});
        body[obsolete] = "unsupported".into();
        assert!(serde_json::from_value::<SessionRequest>(body).is_err());
    }
}

fn file(id: &str, destination: &str) -> ProtectedFile {
    ProtectedFile {
        id: id.into(),
        destination: destination.into(),
        size: 1,
        sha512: "a".repeat(128),
        side: FileSide::Both,
        optional: false,
    }
}

#[test]
fn verifies_exact_signed_bytes_and_digest() {
    let expected = digest(PUBLIC_CATALOG);
    verify_signed_bytes(
        PUBLIC_CATALOG,
        PUBLIC_SIGNATURE,
        FIXTURE_KEY.trim(),
        &expected,
    )
    .unwrap();
    assert_eq!(
        verify_signed_bytes(
            b"changed",
            PUBLIC_SIGNATURE,
            FIXTURE_KEY.trim(),
            &digest(b"changed")
        ),
        Err(ContractError::InvalidSignature)
    );
    assert_eq!(
        verify_signed_bytes(
            PUBLIC_CATALOG,
            PUBLIC_SIGNATURE,
            FIXTURE_KEY.trim(),
            &digest(b"other")
        ),
        Err(ContractError::InvalidDigest)
    );
}

#[test]
fn validates_exact_supplement_binding() {
    let mut binding = ReleaseBinding {
        kind: TargetKind::Supplement,
        pack_id: "fixture-pack".into(),
        version: "1.0".into(),
        signed_manifest_digest: "a".repeat(128),
        origin_publication_revision: 1,
        public_manifest_digest: Some("b".repeat(64)),
    };
    binding.validate().unwrap();
    let baseline = binding.binding_digest().unwrap();
    binding.public_manifest_digest = Some("c".repeat(64));
    assert_ne!(binding.binding_digest().unwrap(), baseline);
    binding.public_manifest_digest = None;
    assert_eq!(binding.validate(), Err(ContractError::InvalidBinding));
}

#[test]
fn portable_collisions_and_reserved_paths_are_rejected() {
    for files in [
        vec![
            file("one", "mods/Extras.jar"),
            file("two", "MODS/extras.jar"),
        ],
        vec![
            file("one", "config/extras"),
            file("two", "config/extras/a.toml"),
        ],
        vec![file("one", "mods/custom/extra.jar")],
        vec![file("one", "config/../extra.toml")],
        vec![file("one", "mods/CON.jar")],
        vec![file("one", "mods/a.jar"), file("one", "mods/b.jar")],
    ] {
        assert!(decode_files(&serde_json::to_vec(&files).unwrap()).is_err());
    }
    let files = vec![file("one", "mods/sample.jar")];
    assert_eq!(
        decode_files(&serde_json::to_vec(&files).unwrap()).unwrap(),
        files
    );
}

#[test]
fn private_metadata_is_not_part_of_the_player_wire_shape() {
    let path = "mods/sample.jar";
    for (name, value) in [
        ("objectKey", "fixture-hidden-path"),
        ("group", "fixture-staff"),
        ("url", "https://private.example.invalid/fixture"),
    ] {
        let mut body = serde_json::to_value(file("one", path)).unwrap();
        body.as_object_mut()
            .unwrap()
            .insert(name.into(), value.into());
        let error = decode_files(&serde_json::to_vec(&vec![body]).unwrap()).unwrap_err();
        assert_eq!(error, ContractError::InvalidDocument);
        assert!(!format!("{error:?}").contains(value));
    }
}

#[test]
fn protected_document_matches_the_signed_selector_and_base_digest() {
    let base = "b".repeat(64);
    let body = serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 1,
        "packId": "fixture-pack",
        "version": "1.0",
        "kind": "supplement",
        "publicManifestDigest": base,
        "files": [file("one", "mods/sample.jar")],
    }))
    .unwrap();
    let mut binding = ReleaseBinding {
        kind: TargetKind::Supplement,
        pack_id: "fixture-pack".into(),
        version: "1.0".into(),
        signed_manifest_digest: digest(&body),
        origin_publication_revision: 1,
        public_manifest_digest: Some(base),
    };
    assert_eq!(decode_manifest(&body, &binding).unwrap().files.len(), 1);
    binding.public_manifest_digest = Some("c".repeat(64));
    assert_eq!(
        decode_manifest(&body, &binding),
        Err(ContractError::InvalidBinding)
    );
}
