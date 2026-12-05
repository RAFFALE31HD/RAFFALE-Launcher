#![cfg(feature = "s3")]

use std::{collections::BTreeMap, sync::Mutex};

use launcher_core::catalog::{Catalog, Digests};
use pack_cli::{
    bundle::{Bundle, BundleInfo, SignedPair, sha256},
    error::{Error, Result},
    publish::{
        Artifact, Request,
        s3::{self, Body, Condition, Object, Store, Write},
    },
    target::Target,
    workspace::Workspace,
};

const CATALOG: &str = "public/catalog.json";
const SIGNATURE: &str = "public/catalog.json.minisig";
const PAYLOAD: &str = "public/payloads/demo";

#[derive(Debug, Default)]
struct MockStore(Mutex<State>);

#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent one-shot fault injections.
struct State {
    objects: BTreeMap<String, Object>,
    writes: Vec<(String, &'static str, Option<String>)>,
    version: usize,
    interrupt_signature: bool,
    lose_catalog_response: bool,
    fail_next_read: bool,
    reject_catalog: bool,
    reject_signature: bool,
    lose_catalog_before_write: bool,
    commit_on_lease_read: Option<Vec<u8>>,
}

impl State {
    fn seed(&mut self, key: &str, bytes: Vec<u8>) {
        self.version += 1;
        self.objects.insert(
            key.into(),
            Object {
                bytes,
                etag: format!("\"{}\"", self.version),
            },
        );
    }

    fn public_writes(&self) -> Vec<(&str, &str, Option<&str>)> {
        self.writes
            .iter()
            .filter(|(key, _, _)| key.starts_with("public/"))
            .map(|(key, action, etag)| (key.as_str(), *action, etag.as_deref()))
            .collect()
    }
}

#[allow(clippy::unused_async_trait_impl)] // The in-memory store completes immediately.
impl Store for MockStore {
    async fn get(&self, key: &str, _limit: usize) -> Result<Option<Object>> {
        let mut state = self.0.lock().unwrap();
        if std::mem::take(&mut state.fail_next_read) {
            return Err(Error::new("Mock S3", "Interrupted origin read."));
        }
        if !key.starts_with("public/")
            && let Some(bytes) = state.commit_on_lease_read.take()
        {
            state.seed(CATALOG, bytes);
        }
        Ok(state.objects.get(key).cloned())
    }

    async fn matches(&self, key: &str, size: u64, expected_sha256: &[u8; 32]) -> Result<bool> {
        use sha2::{Digest as _, Sha256};
        Ok(self
            .0
            .lock()
            .unwrap()
            .objects
            .get(key)
            .is_some_and(|object| {
                object.bytes.len() as u64 == size
                    && Sha256::digest(&object.bytes).as_slice() == expected_sha256
            }))
    }

    async fn put(&self, key: &str, body: Body<'_>, condition: Condition<'_>) -> Result<Write> {
        let bytes = match body {
            Body::Control(bytes) | Body::Mutable(bytes) => bytes.to_vec(),
            Body::File { path, .. } => std::fs::read(path).unwrap(),
        };
        let mut state = self.0.lock().unwrap();
        let existing = state.objects.get(key);
        let matches = match condition {
            Condition::Absent => existing.is_none(),
            Condition::Match(etag) => existing.is_some_and(|existing| existing.etag == etag),
        };
        let etag = match condition {
            Condition::Absent => None,
            Condition::Match(etag) => Some(etag.to_owned()),
        };
        state.writes.push((key.into(), "put", etag));
        if !matches
            || key == CATALOG && std::mem::take(&mut state.reject_catalog)
            || key == SIGNATURE && std::mem::take(&mut state.reject_signature)
        {
            return Ok(Write::Rejected);
        }
        if key == CATALOG && std::mem::take(&mut state.lose_catalog_before_write) {
            return Err(Error::new("Mock S3", "Catalog write outcome unknown."));
        }
        state.seed(key, bytes);
        if key == SIGNATURE && std::mem::take(&mut state.interrupt_signature) {
            state.fail_next_read = true;
            return Err(Error::new("Mock S3", "Signature stored, response lost."));
        }
        if key == CATALOG && std::mem::take(&mut state.lose_catalog_response) {
            return Err(Error::new("Mock S3", "Catalog stored, response lost."));
        }
        Ok(Write::Applied)
    }

    async fn delete(&self, key: &str, etag: &str) -> Result<Write> {
        let mut state = self.0.lock().unwrap();
        state.writes.push((key.into(), "delete", Some(etag.into())));
        if state
            .objects
            .get(key)
            .is_some_and(|object| object.etag == etag)
        {
            state.objects.remove(key);
            Ok(Write::Applied)
        } else {
            Ok(Write::Rejected)
        }
    }
}

struct Fixture {
    _directory: tempfile::TempDir,
    bundle: Bundle,
    target: Target,
    baseline: SignedPair,
    candidate: SignedPair,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let root = directory.path().canonicalize().unwrap();
        #[cfg(not(unix))]
        let root = directory.path().to_path_buf();
        let origin = "https://catalog.launcher.raffale.fr/catalog.json"
            .parse::<url::Url>()
            .unwrap();
        let catalog = || Catalog {
            schema_version: 1,
            revision: 2,
            packs: Vec::new(),
        };
        Self {
            _directory: directory,
            bundle: Bundle {
                workspace: Workspace::open(&root).unwrap(),
                info: BundleInfo {
                    catalog_url: origin.to_string(),
                    pack_id: "demo".into(),
                    bootstrap: true,
                    staged_payloads: std::collections::BTreeSet::new(),
                },
                origin: origin.clone(),
                raw: b"new catalog".to_vec(),
                catalog: catalog(),
            },
            target: Target::S3 {
                bucket: "fixture".into(),
                region: "fixture".into(),
                prefix: "public".into(),
                catalog_url: origin,
            },
            baseline: SignedPair {
                raw: b"old catalog".to_vec(),
                signature: b"old signature".to_vec(),
                catalog: Catalog {
                    revision: 1,
                    ..catalog()
                },
            },
            candidate: SignedPair {
                raw: b"new catalog".to_vec(),
                signature: b"new signature".to_vec(),
                catalog: catalog(),
            },
        }
    }

    fn request<'a>(&'a self, with_baseline: bool, artifacts: &'a [Artifact]) -> Request<'a> {
        Request {
            bundle: &self.bundle,
            target: &self.target,
            baseline: with_baseline.then_some(&self.baseline),
            candidate: &self.candidate,
            artifacts,
            receipt_key: "fixture-review",
        }
    }
}

#[tokio::test]
async fn stages_by_conditional_create_and_compares_conflicts() {
    let store = MockStore::default();
    let fixture = Fixture::new();
    let contents = b"artifact";
    fixture.bundle.workspace.write(PAYLOAD, contents).unwrap();
    let artifacts = [Artifact {
        relative: "payloads/demo".into(),
        path: fixture.bundle.workspace.path(PAYLOAD).unwrap(),
        size: contents.len() as u64,
        hashes: Digests {
            sha1: None,
            sha256: Some(sha256(contents)),
            sha512: None,
        },
    }];
    let request = fixture.request(false, &artifacts);

    s3::stage_with(&store, &request).await.unwrap();
    s3::stage_with(&store, &request).await.unwrap();
    {
        let mut state = store.0.lock().unwrap();
        assert_eq!(
            state.public_writes(),
            [(PAYLOAD, "put", None), (PAYLOAD, "put", None)]
        );
        state.seed(PAYLOAD, b"conflict".to_vec());
    }
    assert!(s3::stage_with(&store, &request).await.is_err());
    assert_eq!(store.0.lock().unwrap().objects[PAYLOAD].bytes, b"conflict");
}

#[tokio::test]
async fn reconciles_signature_only_and_lost_catalog_response_in_write_order() {
    let store = MockStore::default();
    let fixture = Fixture::new();
    let request = fixture.request(false, &[]);
    store.0.lock().unwrap().interrupt_signature = true;

    assert!(s3::activate_with(&store, &request).await.is_err());
    let other = Fixture::new();
    assert!(
        s3::activate_with(&store, &other.request(false, &[]))
            .await
            .is_err()
    );
    store.0.lock().unwrap().lose_catalog_response = true;
    s3::activate_with(&store, &request).await.unwrap();
    {
        let state = store.0.lock().unwrap();
        assert_eq!(
            state.public_writes(),
            [(SIGNATURE, "put", None), (CATALOG, "put", None)]
        );
        assert_eq!(state.objects.len(), 3);
    }

    let before_retry = store.0.lock().unwrap().writes.len();
    s3::activate_with(&store, &request).await.unwrap();
    assert!(s3::abort_bootstrap_with(&store, &request).await.is_err());
    assert_eq!(store.0.lock().unwrap().writes.len(), before_retry);
    s3::complete_with(&store, &request).await.unwrap();
    assert_eq!(store.0.lock().unwrap().objects.len(), 2);
}

#[tokio::test]
async fn abort_deletes_only_the_observed_journaled_signature() {
    let store = MockStore::default();
    let fixture = Fixture::new();
    let request = fixture.request(false, &[]);
    store.0.lock().unwrap().interrupt_signature = true;
    assert!(s3::activate_with(&store, &request).await.is_err());
    let etag = store.0.lock().unwrap().objects[SIGNATURE].etag.clone();

    s3::abort_bootstrap_with(&store, &request).await.unwrap();
    let state = store.0.lock().unwrap();
    assert_eq!(
        state.public_writes(),
        [
            (SIGNATURE, "put", None),
            (SIGNATURE, "delete", Some(etag.as_str()))
        ]
    );
    assert_eq!(state.objects.len(), 0);
}

#[tokio::test]
async fn unexpected_signature_is_left_untouched() {
    let store = MockStore::default();
    let fixture = Fixture::new();
    let request = fixture.request(false, &[]);
    store.0.lock().unwrap().interrupt_signature = true;
    assert!(s3::activate_with(&store, &request).await.is_err());
    let before = {
        let mut state = store.0.lock().unwrap();
        state.seed(SIGNATURE, b"unexpected".to_vec());
        state.writes.len()
    };

    assert!(s3::abort_bootstrap_with(&store, &request).await.is_err());
    assert!(s3::activate_with(&store, &request).await.is_err());
    assert_eq!(store.0.lock().unwrap().writes.len(), before);
}

#[tokio::test]
async fn conditional_baseline_writes_restore_signature_after_an_explicit_rejection() {
    let store = MockStore::default();
    let fixture = Fixture::new();
    let request = fixture.request(true, &[]);
    let (catalog_tag, signature_tag) = {
        let mut state = store.0.lock().unwrap();
        state.seed(CATALOG, fixture.baseline.raw.clone());
        state.seed(SIGNATURE, fixture.baseline.signature.clone());
        state.reject_catalog = true;
        (
            state.objects[CATALOG].etag.clone(),
            state.objects[SIGNATURE].etag.clone(),
        )
    };

    assert!(s3::activate_with(&store, &request).await.is_err());
    let state = store.0.lock().unwrap();
    let writes = state.public_writes();
    assert_eq!(writes[0], (SIGNATURE, "put", Some(signature_tag.as_str())));
    assert_eq!(writes[1], (CATALOG, "put", Some(catalog_tag.as_str())));
    assert_eq!(writes[2].0, SIGNATURE);
    assert_eq!(writes[2].1, "put");
    assert!(writes[2].2.is_some());
    assert_eq!(state.objects[CATALOG].bytes, fixture.baseline.raw);
    assert_eq!(state.objects[SIGNATURE].bytes, fixture.baseline.signature);
}

#[tokio::test]
async fn abort_rechecks_origin_under_lease_if_activation_wins_the_preflight_race() {
    let store = MockStore::default();
    let fixture = Fixture::new();
    let request = fixture.request(false, &[]);
    store.0.lock().unwrap().interrupt_signature = true;
    assert!(s3::activate_with(&store, &request).await.is_err());
    let before = {
        let mut state = store.0.lock().unwrap();
        state.commit_on_lease_read = Some(fixture.candidate.raw.clone());
        state.writes.len()
    };

    assert!(s3::abort_bootstrap_with(&store, &request).await.is_err());
    let state = store.0.lock().unwrap();
    assert_eq!(state.writes.len(), before);
    assert_eq!(state.objects[CATALOG].bytes, fixture.candidate.raw);
    assert_eq!(state.objects[SIGNATURE].bytes, fixture.candidate.signature);
}

#[tokio::test]
async fn remote_catalog_intent_blocks_abort_even_with_an_older_local_receipt() {
    let store = MockStore::default();
    let fixture = Fixture::new();
    let request = fixture.request(false, &[]);
    store.0.lock().unwrap().interrupt_signature = true;
    assert!(s3::activate_with(&store, &request).await.is_err());
    let journal = std::fs::read_dir(fixture.bundle.workspace.root().join("control/s3"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .unwrap();
    let previous_receipt = std::fs::read(&journal).unwrap();

    store.0.lock().unwrap().lose_catalog_before_write = true;
    assert!(s3::activate_with(&store, &request).await.is_err());
    std::fs::write(journal, previous_receipt).unwrap();
    let before = store.0.lock().unwrap().writes.len();
    assert!(s3::abort_bootstrap_with(&store, &request).await.is_err());
    {
        let state = store.0.lock().unwrap();
        assert_eq!(state.writes.len(), before);
        assert!(state.objects.contains_key(SIGNATURE));
        assert!(!state.objects.contains_key(CATALOG));
    }
    s3::activate_with(&store, &request).await.unwrap();
}

#[tokio::test]
async fn another_target_spelling_cannot_take_an_abandoned_origin_lease() {
    let store = MockStore::default();
    let fixture = Fixture::new();
    let request = fixture.request(false, &[]);
    store.0.lock().unwrap().reject_signature = true;
    assert!(s3::activate_with(&store, &request).await.is_err());
    let before = {
        let state = store.0.lock().unwrap();
        assert_eq!(state.objects.len(), 1);
        assert!(!state.objects.contains_key(SIGNATURE));
        state.writes.len()
    };

    // Both configured targets reach the same physical bucket in this store.
    let mut other = Fixture::new();
    if let Target::S3 { bucket, .. } = &mut other.target {
        *bucket = "fixture-alias".into();
    }
    assert!(
        s3::activate_with(&store, &other.request(false, &[]))
            .await
            .is_err()
    );
    assert_eq!(store.0.lock().unwrap().writes.len(), before);
    s3::activate_with(&store, &request).await.unwrap();
}
