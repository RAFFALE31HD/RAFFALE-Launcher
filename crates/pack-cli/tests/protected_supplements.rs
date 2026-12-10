use std::{collections::BTreeSet, fs, path::Path};

use access_contract::{FileSide, ProtectedFile, SignedVariant, TargetKind, digest};
use minisign::KeyPair;
use pack_cli::{
    bundle::{CATALOG_FILE, SIGNATURE_FILE, sha256},
    error::Result,
    protected::{
        BuildProtectedRequest, ProtectedCandidate, RestrictedFileInput, SupplementReleaseInput,
        build_protected_with_supplements,
    },
};
use serde_json::{Value, json};

const CATALOG_URL: &str = "https://catalog.launcher.raffale.fr/catalog.json";
const BASE_CATALOG: &str = include_str!("../../launcher-core/tests/fixtures/catalog/baseline.json");
const BASE_MANIFEST: &str =
    include_str!("../../launcher-core/tests/fixtures/catalog/fabric-1.json");
const PAYLOAD: &[u8] = b"private supplement fixture";

struct Fixture {
    root: tempfile::TempDir,
    key: KeyPair,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            root: tempfile::tempdir().unwrap(),
            key: KeyPair::generate_unencrypted_keypair().unwrap(),
        };
        fs::write(fixture.root.path().join("payload"), PAYLOAD).unwrap();
        fixture
    }

    fn sign(&self, bytes: &[u8]) -> String {
        minisign::sign(None, &self.key.sk, bytes, Some("supplement fixture"), None)
            .unwrap()
            .into_string()
    }

    fn publish_public(&self, version: &str, revision: u64) -> String {
        let bundle = self.root.path().join("public-bundle");
        let mut manifest: Value = serde_json::from_str(BASE_MANIFEST).unwrap();
        manifest["version"] = json!(version);
        let mut direct = manifest["files"][0].clone();
        direct["path"] = json!("config/override.toml");
        let mut member = direct.clone();
        member.as_object_mut().unwrap().remove("downloads");
        member["path"] = json!("config/archived/settings.toml");
        manifest["overrides"] = json!({
            "files": [direct],
            "archives": [{
                "downloads": ["https://cdn.modrinth.com/data/fixture"],
                "hashes": manifest["files"][0]["hashes"],
                "size": 1,
                "entries": [member],
            }],
        });

        let raw = serde_json::to_vec_pretty(&manifest).unwrap();
        let hash = sha256(&raw);
        let mut catalog: Value = serde_json::from_str(BASE_CATALOG).unwrap();
        catalog["revision"] = json!(revision);
        catalog["packs"][0]["currentVersion"] = json!(version);
        catalog["packs"][0]["manifest"] = json!({
            "url": format!("https://catalog.launcher.raffale.fr/packs/fabric/{version}.json"),
            "sha256": hash,
        });
        let catalog = serde_json::to_vec(&catalog).unwrap();

        fs::create_dir_all(bundle.join("public/packs/fabric")).unwrap();
        fs::write(
            bundle.join(format!("public/packs/fabric/{version}.json")),
            raw,
        )
        .unwrap();
        fs::write(bundle.join(CATALOG_FILE), &catalog).unwrap();
        fs::write(bundle.join(SIGNATURE_FILE), self.sign(&catalog)).unwrap();
        hash
    }

    fn file(&self, id: &str, destination: &str, group: &str) -> RestrictedFileInput {
        RestrictedFileInput {
            file: ProtectedFile {
                id: id.into(),
                destination: destination.into(),
                size: PAYLOAD.len().try_into().unwrap(),
                sha512: digest(PAYLOAD),
                side: FileSide::Client,
                optional: true,
            },
            groups: BTreeSet::from([group.to_owned()]),
            source: self.root.path().join("payload"),
        }
    }

    fn supplement(&self, version: &str, hash: &str) -> SupplementReleaseInput {
        SupplementReleaseInput {
            pack_id: "fabric".into(),
            version: version.into(),
            public_manifest_digest: hash.into(),
            files: vec![
                self.file("staff", "mods/staff.jar", "staff"),
                self.file("builder", "config/builder.toml", "builder"),
            ],
        }
    }

    fn build(
        &self,
        name: &str,
        baseline: Option<&Path>,
        retain: BTreeSet<(String, String)>,
        supplements: Vec<SupplementReleaseInput>,
    ) -> Result<ProtectedCandidate> {
        build_protected_with_supplements(
            BuildProtectedRequest {
                output: &self.root.path().join(name),
                target_profile: "local-private",
                public_bundle: &self.root.path().join("public-bundle"),
                public_catalog_url: CATALOG_URL,
                trusted_key: &self.key.pk.to_base64(),
                baseline,
                retain,
                releases: Vec::new(),
            },
            supplements,
            |bytes| Ok(self.sign(bytes)),
        )
    }
}

#[test]
fn only_nonempty_entitlements_have_signed_supplement_variants() {
    let fixture = Fixture::new();
    let hash = fixture.publish_public("1", 1);
    let candidate = fixture
        .build(
            "first",
            None,
            BTreeSet::new(),
            vec![fixture.supplement("1", &hash)],
        )
        .unwrap();
    let [release] = candidate.index().releases.as_slice() else {
        panic!("expected one supplement");
    };
    assert_eq!(release.kind, TargetKind::Supplement);
    assert_eq!(
        release.public_manifest_digest.as_deref(),
        Some(hash.as_str())
    );
    assert!(release.advertised);
    assert!(release.groups.is_empty());
    assert_eq!(
        release
            .variants
            .iter()
            .map(|variant| variant
                .file_ids
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([vec!["builder"], vec!["staff"], vec!["builder", "staff"]]),
    );
    let trusted_key = fixture.key.pk.to_base64();
    for variant in &release.variants {
        let key = format!(
            "variants/{}.json",
            variant.binding.binding_digest().unwrap()
        );
        let raw = fs::read(candidate.artifact_path(&key).unwrap()).unwrap();
        let signed: SignedVariant = serde_json::from_slice(&raw).unwrap();
        let manifest = signed.verify(&trusted_key).unwrap();
        assert_eq!(signed.binding, variant.binding);
        assert_eq!(
            manifest.public_manifest_digest.as_deref(),
            Some(hash.as_str())
        );
        assert_eq!(manifest.game, None);
        assert!(
            manifest
                .files
                .iter()
                .all(|file| file.side == FileSide::Client && file.optional)
        );
        assert_eq!(
            manifest
                .files
                .iter()
                .map(|file| &file.id)
                .collect::<BTreeSet<_>>(),
            variant.file_ids.iter().collect::<BTreeSet<_>>(),
        );
    }
    assert!(
        candidate
            .inventory_keys()
            .iter()
            .all(|key| !key.starts_with("cards/"))
    );
}

#[test]
fn retention_preserves_signed_bytes_and_original_binding() {
    let fixture = Fixture::new();
    let first_digest = fixture.publish_public("1", 1);
    let first = fixture
        .build(
            "first",
            None,
            BTreeSet::new(),
            vec![fixture.supplement("1", &first_digest)],
        )
        .unwrap();
    let second_digest = fixture.publish_public("2", 2);
    let second = fixture
        .build(
            "second",
            Some(&fixture.root.path().join("first")),
            BTreeSet::from([("fabric".into(), "1".into())]),
            vec![fixture.supplement("2", &second_digest)],
        )
        .unwrap();

    second.validate_transition(Some(&first)).unwrap();
    let [retained, current] = second.index().releases.as_slice() else {
        panic!("expected retained and current supplements");
    };
    assert!(!retained.advertised);
    assert!(current.advertised);
    assert_eq!(
        retained.public_manifest_digest.as_deref(),
        Some(first_digest.as_str())
    );
    assert_eq!(
        current.public_manifest_digest.as_deref(),
        Some(second_digest.as_str())
    );
    assert!(
        current
            .variants
            .iter()
            .all(|variant| variant.binding.origin_publication_revision == 2)
    );
    let original = &first.index().releases[0];
    assert_eq!(retained.variants.len(), original.variants.len());
    for (old, carried) in original.variants.iter().zip(&retained.variants) {
        assert_eq!(carried.binding, old.binding);
        assert_eq!(carried.binding.origin_publication_revision, 1);
        let key = format!(
            "variants/{}.json",
            carried.binding.binding_digest().unwrap()
        );
        assert_eq!(
            fs::read(second.artifact_path(&key).unwrap()).unwrap(),
            fs::read(first.artifact_path(&key).unwrap()).unwrap(),
        );
    }
}

#[test]
fn rejects_unverified_public_digest_and_wrong_public_selector() {
    let fixture = Fixture::new();
    let hash = fixture.publish_public("1", 1);
    let mut wrong_pack = fixture.supplement("1", &hash);
    wrong_pack.pack_id = "unknown".into();
    for release in [
        fixture.supplement("1", &"f".repeat(hash.len())),
        fixture.supplement("2", &hash),
        wrong_pack,
    ] {
        assert!(
            fixture
                .build("rejected", None, BTreeSet::new(), vec![release])
                .is_err()
        );
    }
    let path = fixture
        .root
        .path()
        .join("public-bundle/public/packs/fabric/1.json");
    let mut bytes = fs::read(&path).unwrap();
    bytes.push(b'\n');
    fs::write(&path, bytes).unwrap();
    assert!(
        fixture
            .build(
                "rejected",
                None,
                BTreeSet::new(),
                vec![fixture.supplement("1", &hash)]
            )
            .is_err()
    );
    assert!(!fixture.root.path().join("rejected").exists());
}

#[test]
fn rejects_conflicts_with_every_public_destination_and_other_private_files() {
    let fixture = Fixture::new();
    let hash = fixture.publish_public("1", 1);
    for destination in [
        "MODS/Required.jar",
        "mods/server.jar",
        "shaderpacks/choice.zip",
        "config/Override.toml/subfile",
        "CONFIG/archived",
        "config/archived/SETTINGS.toml",
        "config/builder.toml/nested",
    ] {
        let mut release = fixture.supplement("1", &hash);
        release.files[0].file.destination = destination.into();
        assert!(
            fixture
                .build("collision", None, BTreeSet::new(), vec![release])
                .is_err(),
            "{destination}"
        );
        assert!(!fixture.root.path().join("collision").exists());
    }
}
