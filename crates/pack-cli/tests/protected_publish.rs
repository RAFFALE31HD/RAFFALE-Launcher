use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use access_contract::{
    FileSide, GameRelease, LoaderKind, ProtectedFile, SignedCard, SignedVariant, digest,
};
use minisign::KeyPair;
use pack_cli::diff::{private_review_digest, write_private_review};
use pack_cli::publish::protected::{
    CoordinatedPublisher, PairedPublication, PublicationSide, activate_pair,
};
use pack_cli::{
    build::build_protected,
    error::Result,
    protected::{
        BuildProtectedRequest, ProtectedCandidate, RestrictedFileInput, RestrictedReleaseInput,
    },
};
use std::{
    cell::RefCell,
    future::{Future, ready},
};

const KEY: &str = include_str!("../../launcher-core/tests/fixtures/catalog/fixture.pub");
const PUBLIC_URL: &str = "https://catalog.launcher.raffale.fr/catalog.json";
const PUBLIC: &[u8] = include_bytes!("../../launcher-core/tests/fixtures/catalog/baseline.json");
const PRIVATE_PACK: &str = "protected-canary";
const PRIVATE_GROUP: &str = "secret-staff-canary";

struct Fixture {
    root: tempfile::TempDir,
    key: KeyPair,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let key = KeyPair::generate_unencrypted_keypair().unwrap();
        fs::create_dir(root.path().join("public-bundle")).unwrap();
        fs::create_dir(root.path().join("public-bundle/public")).unwrap();
        fs::write(
            root.path().join("public-bundle/public/catalog.json"),
            PUBLIC,
        )
        .unwrap();
        fs::write(
            root.path()
                .join("public-bundle/public/catalog.json.minisig"),
            minisign::sign(None, &key.sk, PUBLIC, None, None)
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        fs::write(root.path().join("payload"), b"protected file").unwrap();
        Self { root, key }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.path().join(relative)
    }

    fn file(&self, id: &str, destination: &str, groups: &[&str]) -> RestrictedFileInput {
        RestrictedFileInput {
            file: ProtectedFile {
                id: id.into(),
                destination: destination.into(),
                size: 14,
                sha512: digest(b"protected file"),
                side: FileSide::Both,
                optional: false,
            },
            groups: groups.iter().map(|group| (*group).to_string()).collect(),
            source: self.path("payload"),
        }
    }

    fn release(&self, version: &str) -> RestrictedReleaseInput {
        RestrictedReleaseInput {
            pack_id: PRIVATE_PACK.into(),
            version: version.into(),
            game: GameRelease {
                minecraft_version: "1.21".into(),
                loader: LoaderKind::Fabric,
                loader_version: "0.19".into(),
            },
            name: "Protected card canary".into(),
            description: "Test candidate".into(),
            cover: None,
            groups: BTreeSet::from([PRIVATE_GROUP.into(), "guest".into()]),
            files: vec![
                self.file("staff", "mods/staff-canary.jar", &[PRIVATE_GROUP]),
                self.file("additional", "mods/hidden-canary.jar", &["builder"]),
            ],
        }
    }

    fn build(
        &self,
        name: &str,
        baseline: Option<&Path>,
        retain: &[(&str, &str)],
        releases: Vec<RestrictedReleaseInput>,
    ) -> Result<ProtectedCandidate> {
        self.build_with_signer(name, baseline, retain, releases, &self.key)
    }

    fn build_with_signer(
        &self,
        name: &str,
        baseline: Option<&Path>,
        retain: &[(&str, &str)],
        releases: Vec<RestrictedReleaseInput>,
        signer: &KeyPair,
    ) -> Result<ProtectedCandidate> {
        build_protected(
            BuildProtectedRequest {
                output: &self.path(name),
                target_profile: "private-local",
                public_bundle: &self.path("public-bundle"),
                public_catalog_url: PUBLIC_URL,
                trusted_key: &self.key.pk.to_base64(),
                baseline,
                retain: retain
                    .iter()
                    .map(|(id, version)| ((*id).into(), (*version).into()))
                    .collect(),
                releases,
            },
            |bytes| {
                Ok(minisign::sign(
                    None,
                    &signer.sk,
                    bytes,
                    Some("synthetic publisher fixture"),
                    None,
                )
                .unwrap()
                .into_string())
            },
        )
    }

    fn read(&self, bundle: &str, relative: &str) -> Vec<u8> {
        fs::read(self.path(bundle).join(relative)).unwrap()
    }
}

#[test]
fn private_review_binds_the_public_approval_and_exact_signed_predecessor() {
    let fixture = Fixture::new();
    let first = fixture
        .build("first", None, &[], vec![fixture.release("1")])
        .unwrap();
    let second = fixture
        .build(
            "second",
            Some(&fixture.path("first")),
            &[],
            vec![fixture.release("2")],
        )
        .unwrap();
    let public = "a".repeat(64);
    let approval = private_review_digest(&second, Some(&first), &public).unwrap();
    assert_eq!(
        approval,
        private_review_digest(&second, Some(&first), &public).unwrap()
    );
    assert_ne!(
        approval,
        private_review_digest(&second, Some(&first), &"b".repeat(64)).unwrap()
    );
    assert!(private_review_digest(&second, None, &public).is_err());
    assert!(private_review_digest(&first, None, "missing").is_err());
    write_private_review(&second, Some(&first), &public).unwrap();
    let record = fixture.read("second", "control/private-review.json");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&record).unwrap()["approval"],
        approval
    );
    let private_diff = fixture.read("second", "control/private-comparison.txt");
    assert!(
        String::from_utf8(private_diff)
            .unwrap()
            .contains(PRIVATE_PACK)
    );
    assert!(
        !PUBLIC
            .windows(PRIVATE_PACK.len())
            .any(|text| text == PRIVATE_PACK.as_bytes())
    );
    assert!(
        second
            .inventory_keys()
            .iter()
            .all(|key| !key.starts_with("control/"))
    );
}

#[derive(Default)]
struct PublicationFixture {
    active: RefCell<(Option<String>, Option<String>)>,
    writes: RefCell<Vec<PublicationSide>>,
    fail_private: std::cell::Cell<bool>,
    fail_readback: std::cell::Cell<bool>,
}

impl CoordinatedPublisher for PublicationFixture {
    fn read_active(&self, side: PublicationSide) -> impl Future<Output = Result<Option<String>>> {
        let active = self.active.borrow();
        ready(Ok(match side {
            PublicationSide::Public => active.0.clone(),
            PublicationSide::Private => active.1.clone(),
        }))
    }

    fn verify_staged(&self, _: &PairedPublication<'_>) -> impl Future<Output = Result<()>> {
        ready(Ok(()))
    }

    fn activate(
        &self,
        side: PublicationSide,
        expected: Option<&str>,
        next: &str,
    ) -> impl Future<Output = Result<()>> {
        let mut active = self.active.borrow_mut();
        let pointer = match side {
            PublicationSide::Public => &mut active.0,
            PublicationSide::Private => &mut active.1,
        };
        assert_eq!(pointer.as_deref(), expected);
        self.writes.borrow_mut().push(side);
        ready(
            if side == PublicationSide::Private && self.fail_private.replace(false) {
                Err(pack_cli::error::Error::new(
                    "test",
                    "Private pointer unavailable.",
                ))
            } else {
                *pointer = Some(next.to_owned());
                Ok(())
            },
        )
    }

    fn verify_active(&self, _: &PairedPublication<'_>) -> impl Future<Output = Result<()>> {
        ready(if self.fail_readback.replace(false) {
            Err(pack_cli::error::Error::new(
                "test",
                "An active inventory did not verify.",
            ))
        } else {
            Ok(())
        })
    }
}

#[tokio::test]
async fn pair_requires_both_approvals_and_retries_after_partial_activation() {
    let fixture = Fixture::new();
    let private = fixture
        .build("private", None, &[], vec![fixture.release("1")])
        .unwrap();
    let public_review = "a".repeat(64);
    let private_review = private_review_digest(&private, None, &public_review).unwrap();
    let pair = PairedPublication {
        public_catalog: PUBLIC,
        previous_public_digest: None,
        expected_public_review: &public_review,
        private: &private,
        previous_private: None,
    };
    let target = PublicationFixture::default();
    assert!(
        activate_pair(&pair, &target, &public_review, "missing")
            .await
            .is_err()
    );
    assert!(
        activate_pair(&pair, &target, "missing", &private_review)
            .await
            .is_err()
    );
    assert!(target.writes.borrow().is_empty());
    let stale = PublicationFixture::default();
    stale.active.borrow_mut().1 = Some("stale-private-pointer".into());
    assert!(
        activate_pair(&pair, &stale, &public_review, &private_review)
            .await
            .is_err()
    );
    assert!(stale.writes.borrow().is_empty());
    target.fail_private.set(true);
    assert!(
        activate_pair(&pair, &target, &public_review, &private_review)
            .await
            .is_err()
    );
    assert_eq!(
        *target.writes.borrow(),
        [PublicationSide::Public, PublicationSide::Private]
    );
    target.fail_readback.set(true);
    assert!(
        activate_pair(&pair, &target, &public_review, &private_review)
            .await
            .is_err()
    );
    activate_pair(&pair, &target, &public_review, &private_review)
        .await
        .unwrap();
    assert_eq!(
        *target.writes.borrow(),
        [
            PublicationSide::Public,
            PublicationSide::Private,
            PublicationSide::Private
        ]
    );
}

#[test]
fn separation_and_exact_variant_coverage() {
    let fixture = Fixture::new();
    let candidate = fixture
        .build("private", None, &[], vec![fixture.release("1")])
        .unwrap();
    let key = fixture.key.pk.to_base64();
    let release = &candidate.index().releases[0];
    assert!(release.advertised);
    let expected = [
        vec![],
        vec!["additional"],
        vec!["staff"],
        vec!["additional", "staff"],
    ];
    let actual: BTreeSet<Vec<_>> = release
        .variants
        .iter()
        .map(|variant| variant.file_ids.iter().map(String::as_str).collect())
        .collect();
    assert_eq!(actual, expected.into_iter().collect());

    for variant in &release.variants {
        let binding_digest = variant.binding.binding_digest().unwrap();
        let document: SignedVariant = serde_json::from_slice(
            &fixture.read("private", &format!("variants/{binding_digest}.json")),
        )
        .unwrap();
        let card: SignedCard = serde_json::from_slice(
            &fixture.read("private", &format!("cards/{binding_digest}.json")),
        )
        .unwrap();
        assert_eq!(document.binding, variant.binding);
        let manifest = document.verify(&key).unwrap();
        let card = card.verify(&key).unwrap();
        assert_eq!(card.binding, variant.binding);
        assert_eq!(
            manifest
                .files
                .iter()
                .map(|file| file.id.clone())
                .collect::<BTreeSet<_>>(),
            variant.file_ids
        );
        assert!(!document.manifest.contains(PRIVATE_GROUP));
        assert!(!document.manifest.contains("objects/"));
        if !variant.file_ids.contains("additional") {
            assert!(!document.manifest.contains("hidden-canary"));
        }
    }
    let inventory = candidate.inventory_keys();
    assert!(inventory.contains(&format!("objects/{}", digest(b"protected file"))));
    assert!(
        inventory
            .iter()
            .all(|key| !key.contains("control/") && !key.contains("public/"))
    );
    let index_digest = candidate.index_digest();
    assert_eq!(
        digest(&fixture.read("private", &format!("indexes/{index_digest}.json"))),
        index_digest
    );
    assert!(inventory.contains(&format!("indexes/{index_digest}.json.minisig")));
    assert_eq!(fixture.read("public-bundle", "public/catalog.json"), PUBLIC);
    assert_eq!(
        fs::read_dir(fixture.path("public-bundle/public"))
            .unwrap()
            .count(),
        2
    );
    assert!(ProtectedCandidate::open(&fixture.path("private"), KEY).is_err());
}

#[test]
fn retained_binding_keeps_exact_signed_bytes_and_origin() {
    let fixture = Fixture::new();
    let first = fixture
        .build("first", None, &[], vec![fixture.release("1")])
        .unwrap();
    let second = fixture
        .build(
            "second",
            Some(&fixture.path("first")),
            &[(PRIVATE_PACK, "1")],
            vec![fixture.release("2")],
        )
        .unwrap();
    assert_eq!(second.index().revision, 2);
    assert_eq!(
        second.index().predecessor_digest.as_deref(),
        Some(first.index_digest())
    );
    let old = &second.index().releases[0];
    assert!(!old.advertised);
    assert!(second.index().releases[1].advertised);
    for (before, after) in first.index().releases[0].variants.iter().zip(&old.variants) {
        assert_eq!(before.binding, after.binding);
        assert_eq!(after.binding.origin_publication_revision, 1);
        let relative = format!("variants/{}.json", after.binding.binding_digest().unwrap());
        assert_eq!(
            fixture.read("first", &relative),
            fixture.read("second", &relative)
        );
    }

    let replacement = fixture
        .build(
            "replacement",
            Some(&fixture.path("first")),
            &[],
            vec![fixture.release("1")],
        )
        .unwrap_err();
    assert!(replacement.to_string().contains("immutable"));
    assert!(!fixture.path("replacement").exists());
}

#[test]
fn rejects_collision_bad_signer_and_modified_objects_without_public_leaks() {
    let fixture = Fixture::new();
    let mut colliding_id = fixture.release("1");
    colliding_id.pack_id = "fabric".into();
    let mut colliding_path = fixture.release("1");
    colliding_path.files[1].file.destination = "MODS/STAFF-CANARY.JAR".into();
    for (output, release) in [
        ("pack-collision", colliding_id),
        ("path-collision", colliding_path),
    ] {
        let err = fixture.build(output, None, &[], vec![release]).unwrap_err();
        assert!(!err.to_string().to_ascii_lowercase().contains("canary"));
        assert!(!fixture.path(output).exists());
    }

    let wrong = KeyPair::generate_unencrypted_keypair().unwrap();
    let err = fixture
        .build_with_signer(
            "wrong-signer",
            None,
            &[],
            vec![fixture.release("1")],
            &wrong,
        )
        .unwrap_err();
    assert!(!err.to_string().contains(PRIVATE_PACK));
    assert!(!fixture.path("wrong-signer").exists());

    let candidate = fixture
        .build("candidate", None, &[], vec![fixture.release("1")])
        .unwrap();
    let object = candidate
        .inventory_keys()
        .iter()
        .find(|key| key.starts_with("objects/"))
        .unwrap();
    fs::write(fixture.path("candidate").join(object), b"modified bytes").unwrap();
    assert!(
        ProtectedCandidate::open(&fixture.path("candidate"), &fixture.key.pk.to_base64()).is_err()
    );
}

#[test]
fn revalidation_rejects_a_trusted_index_with_missing_variant_coverage() {
    let fixture = Fixture::new();
    let candidate = fixture
        .build("candidate", None, &[], vec![fixture.release("1")])
        .unwrap();
    let mut index: access_contract::PrivateIndex = serde_json::from_slice(&fixture.read(
        "candidate",
        &format!("indexes/{}.json", candidate.index_digest()),
    ))
    .unwrap();
    index.releases[0].variants.pop();
    let raw = serde_json::to_vec(&index).unwrap();
    let index_digest = digest(&raw);
    let root = fixture.path("candidate");
    fs::write(root.join(format!("indexes/{index_digest}.json")), &raw).unwrap();
    fs::write(
        root.join(format!("indexes/{index_digest}.json.minisig")),
        minisign::sign(None, &fixture.key.sk, raw.as_slice(), None, None)
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    let receipt = root.join("control/candidate.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    value["indexDigest"] = index_digest.into();
    fs::write(receipt, serde_json::to_vec(&value).unwrap()).unwrap();
    let err = ProtectedCandidate::open(&root, &fixture.key.pk.to_base64()).unwrap_err();
    assert!(err.to_string().contains("coverage"));
}

#[test]
fn signed_private_cover_is_addressed_by_content_and_verified_on_open() {
    let fixture = Fixture::new();
    let cover = fixture.path("cover.png");
    fs::write(
        &cover,
        include_bytes!("../../launcher-core/tests/fixtures/catalog/cover.png"),
    )
    .unwrap();
    let mut release = fixture.release("1");
    release.cover = Some(cover);
    let candidate = fixture.build("private", None, &[], vec![release]).unwrap();
    let binding = &candidate.index().releases[0].variants[0].binding;
    let card_key = format!("cards/{}.json", binding.binding_digest().unwrap());
    let card: SignedCard = serde_json::from_slice(&fixture.read("private", &card_key)).unwrap();
    let descriptor = card.verify(&fixture.key.pk.to_base64()).unwrap();
    let cover_digest = descriptor.cover_digest.unwrap();
    let object_key = format!("objects/{cover_digest}");
    let object_path = candidate.artifact_path(&object_key).unwrap();
    assert_eq!(digest(&fs::read(&object_path).unwrap()), cover_digest);
    assert!(candidate.artifact_path("control/candidate.json").is_err());
    assert!(candidate.artifact_path("../payload").is_err());

    fs::write(object_path, b"wrong cover").unwrap();
    assert!(
        ProtectedCandidate::open(&fixture.path("private"), &fixture.key.pk.to_base64()).is_err()
    );
}

#[test]
fn candidate_checks_its_exact_predecessor_before_reuse() {
    let fixture = Fixture::new();
    let first = fixture
        .build("first", None, &[], vec![fixture.release("1")])
        .unwrap();
    let same_revision = fixture
        .build("other", None, &[], vec![fixture.release("different")])
        .unwrap();
    let second = fixture
        .build(
            "second",
            Some(&fixture.path("first")),
            &[(PRIVATE_PACK, "1")],
            vec![fixture.release("2")],
        )
        .unwrap();

    first.validate_transition(None).unwrap();
    second.validate_transition(Some(&first)).unwrap();
    assert!(second.validate_transition(Some(&same_revision)).is_err());
    assert!(second.validate_transition(None).is_err());
    assert!(second.matches_public_catalog(PUBLIC));
    assert!(!second.matches_public_catalog(b"different exact catalog bytes"));
}
