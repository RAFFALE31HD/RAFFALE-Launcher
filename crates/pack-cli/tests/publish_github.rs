use std::{
    collections::{BTreeMap, BTreeSet},
    future::{Future, ready},
    sync::Mutex,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use launcher_core::catalog::{Digests, decode_catalog};
use pack_cli::{
    bundle::{Bundle, BundleInfo, SignedPair, sha256},
    error::{Error, Result},
    publish::{
        Artifact, Request,
        github::{Transport, activate_with, stage_with},
    },
    target::Target,
    workspace::Workspace,
};
use serde_json::{Value, json};
use url::Url;

const INITIAL: &str = "1111111111111111111111111111111111111111";
const FOREIGN: &str = "2222222222222222222222222222222222222222";
const STAGED: &str = "3333333333333333333333333333333333333333";
const ACTIVE: &str = "4444444444444444444444444444444444444444";
const CATALOG: &str = "site/catalog.json";
const SIGNATURE: &str = "site/catalog.json.minisig";
const MANIFEST: &str = "site/packs/example/2.json";
const ARTIFACT: &[u8] = b"immutable bytes\x00\xff";

struct Fixture {
    _temp: tempfile::TempDir,
    bundle: Bundle,
    target: Target,
    baseline: SignedPair,
    candidate: SignedPair,
    artifacts: Vec<Artifact>,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace = Workspace::open(temp.path()).unwrap();
        let origin = Url::parse("https://catalog.launcher.raffale.fr/catalog.json").unwrap();
        let pair = |revision| {
            let raw = serde_json::to_vec(&json!({
                "schemaVersion": 1, "revision": revision, "packs": [],
            }))
            .unwrap();
            SignedPair {
                catalog: decode_catalog(&raw, &origin).unwrap(),
                signature: format!("signature for {revision}\n").into_bytes(),
                raw,
            }
        };
        let baseline = pair(1);
        let candidate = pair(2);
        workspace
            .write("public/packs/example/2.json", ARTIFACT)
            .unwrap();
        let artifacts = vec![Artifact {
            relative: "packs/example/2.json".into(),
            path: workspace.path("public/packs/example/2.json").unwrap(),
            size: ARTIFACT.len().try_into().unwrap(),
            hashes: Digests {
                sha1: None,
                sha256: Some(sha256(ARTIFACT)),
                sha512: None,
            },
        }];
        let target = Target::GitHub {
            owner: "raffale".into(),
            repository: "releases".into(),
            branch: "pages/main".into(),
            directory: "site".into(),
            catalog_url: origin.clone(),
        };
        let bundle = Bundle {
            workspace,
            info: BundleInfo {
                catalog_url: origin.to_string(),
                pack_id: "example".into(),
                bootstrap: false,
                staged_payloads: BTreeSet::new(),
            },
            origin,
            raw: candidate.raw.clone(),
            catalog: candidate.catalog.clone(),
        };
        Self {
            _temp: temp,
            bundle,
            target,
            baseline,
            candidate,
            artifacts,
        }
    }

    fn request(&self, bootstrap: bool) -> Request<'_> {
        Request {
            bundle: &self.bundle,
            target: &self.target,
            baseline: (!bootstrap).then_some(&self.baseline),
            candidate: &self.candidate,
            artifacts: &self.artifacts,
            receipt_key: "test",
        }
    }
}

struct Repo {
    oid: &'static str,
    parent: Option<&'static str>,
    message: String,
    files: BTreeMap<String, Vec<u8>>,
    served: BTreeMap<String, Vec<u8>>,
    writes: Vec<Value>,
    mutation: Mutation,
    skip_head_read: bool,
}

#[derive(PartialEq, Eq)]
enum Mutation {
    Normal,
    LoseResponse,
    LoseResponseAndHead,
    Race,
}

struct Mock(Mutex<Repo>);

impl Mock {
    fn new(pair: Option<&SignedPair>) -> Self {
        let mut files = BTreeMap::new();
        if let Some(pair) = pair {
            files.insert(CATALOG.into(), pair.raw.clone());
            files.insert(SIGNATURE.into(), pair.signature.clone());
        }
        Self(Mutex::new(Repo {
            oid: INITIAL,
            parent: None,
            message: String::new(),
            served: files.clone(),
            files,
            writes: vec![],
            mutation: Mutation::Normal,
            skip_head_read: false,
        }))
    }

    fn deploy(&self, expected: &str) -> bool {
        let mut repo = self.0.lock().unwrap();
        if repo.oid != expected {
            return false;
        }
        repo.served = repo.files.clone();
        true
    }
    fn graphql_response(&self, body: &Value) -> Result<Value> {
        let variables = &body["variables"];
        let query = body["query"].as_str().unwrap();
        let mut repo = self.0.lock().unwrap();
        if query.contains("createCommitOnBranch") {
            let input = &variables["input"];
            assert_eq!(
                input["branch"]["repositoryNameWithOwner"],
                "raffale/releases"
            );
            assert_eq!(input["branch"]["refName"], "refs/heads/pages/main");
            repo.writes.push(input.clone());
            if repo.mutation == Mutation::Race {
                repo.oid = FOREIGN;
                return Ok(json!({"errors":[{"message":"stale"}]}));
            }
            assert_eq!(input["expectedHeadOid"], repo.oid);
            let additions = input["fileChanges"]["additions"].as_array().unwrap();
            for entry in additions {
                repo.files.insert(
                    entry["path"].as_str().unwrap().into(),
                    STANDARD
                        .decode(entry["contents"].as_str().unwrap())
                        .unwrap(),
                );
            }
            repo.parent = Some(repo.oid);
            repo.oid = if additions.iter().any(|entry| entry["path"] == CATALOG) {
                ACTIVE
            } else {
                STAGED
            };
            repo.message = input["message"]["headline"].as_str().unwrap().into();
            repo.skip_head_read = repo.mutation == Mutation::LoseResponseAndHead;
            if matches!(
                repo.mutation,
                Mutation::LoseResponse | Mutation::LoseResponseAndHead
            ) {
                return Err(Error::new("Fixture", "Transport response lost."));
            }
            return Ok(json!({"data":{"createCommitOnBranch":{"commit":{"oid":repo.oid}}}}));
        }

        assert_eq!(variables["owner"], "raffale");
        assert_eq!(variables["repo"], "releases");
        assert_eq!(variables["ref"], "refs/heads/pages/main");
        if std::mem::take(&mut repo.skip_head_read) {
            return Err(Error::new("Fixture", "GitHub is temporarily unavailable."));
        }
        let parents: Vec<_> = repo.parent.iter().map(|oid| json!({"oid":oid})).collect();
        Ok(json!({"data":{"repository":{"ref":{"target":{
            "oid":repo.oid, "message":repo.message,
            "tree":{"oid":tree_id(repo.oid, "")},
            "parents":{"totalCount":parents.len(),"nodes":parents},
        }}}}}))
    }

    fn get_response(&self, segments: &[&str], raw: bool) -> Vec<u8> {
        assert_eq!(&segments[..4], &["repos", "raffale", "releases", "git"]);
        let repo = self.0.lock().unwrap();
        if raw {
            assert_eq!(segments[4], "blobs");
            return repo
                .files
                .values()
                .find(|bytes| object_id(bytes) == segments[5])
                .unwrap()
                .clone();
        }
        assert_eq!(segments[4], "trees");
        let mut tree = BTreeMap::new();
        for (path, bytes) in &repo.files {
            let mut prefix = String::new();
            let mut parts = path.split('/').peekable();
            while let Some(part) = parts.next() {
                if tree_id(repo.oid, &prefix) == segments[5] {
                    let entry = if parts.peek().is_some() {
                        let subdir = format!("{prefix}{part}/");
                        json!({"path":part,"type":"tree","mode":"040000","sha":tree_id(repo.oid, &subdir)})
                    } else {
                        json!({"path":part,"type":"blob","mode":"100644","sha":object_id(bytes)})
                    };
                    tree.insert(part, entry);
                }
                prefix.push_str(part);
                prefix.push('/');
            }
        }
        serde_json::to_vec(&json!({"sha":segments[5],"tree":tree.into_values().collect::<Vec<_>>(),"truncated":false})).unwrap()
    }
}

fn object_id(value: &[u8]) -> String {
    sha256(value)[..40].into()
}

fn tree_id(commit: &str, directory: &str) -> String {
    object_id(format!("{commit}:{directory}").as_bytes())
}

impl Transport for Mock {
    fn graphql(&self, body: Value) -> impl Future<Output = Result<Value>> + Send {
        ready(self.graphql_response(&body))
    }

    fn get(
        &self,
        segments: &[&str],
        limit: usize,
        raw: bool,
    ) -> impl Future<Output = Result<Vec<u8>>> + Send {
        let bytes = self.get_response(segments, raw);
        ready(if bytes.len() <= limit {
            Ok(bytes)
        } else {
            Err(Error::new("Fixture", "Response exceeds the expected size."))
        })
    }
}

#[tokio::test]
async fn sends_one_exact_head_commit_for_each_phase_and_keeps_serving_separate() {
    let fixture = Fixture::new();
    let github = Mock::new(Some(&fixture.baseline));
    let request = fixture.request(false);
    let staged = stage_with(&request, &github).await.unwrap();
    assert_eq!(staged, STAGED);
    assert!(
        fixture
            .bundle
            .workspace
            .read("control/github-test.json", 8192)
            .is_ok()
    );
    {
        let repo = github.0.lock().unwrap();
        assert_eq!(repo.files[CATALOG], fixture.baseline.raw);
        assert_eq!(repo.files[SIGNATURE], fixture.baseline.signature);
        assert!(!repo.served.contains_key(MANIFEST));
    }
    assert!(github.deploy(&staged));

    let active = activate_with(&request, &github).await.unwrap();
    assert_eq!(active, ACTIVE);
    let repo = github.0.lock().unwrap();
    assert_eq!(repo.served[CATALOG], fixture.baseline.raw);
    assert_eq!(repo.served[SIGNATURE], fixture.baseline.signature);
    assert_eq!(repo.files[CATALOG], fixture.candidate.raw);
    assert_eq!(repo.files[SIGNATURE], fixture.candidate.signature);
    let [stage, activate] = repo.writes.as_slice() else {
        panic!("expected exactly two commits")
    };
    assert_eq!(stage["expectedHeadOid"], INITIAL);
    assert_eq!(
        stage["fileChanges"]["additions"],
        json!([{"path":MANIFEST, "contents":STANDARD.encode(ARTIFACT)}])
    );
    assert_eq!(activate["expectedHeadOid"], STAGED);
    assert_eq!(
        activate["fileChanges"]["additions"],
        json!([
            {"path":CATALOG,"contents":STANDARD.encode(&fixture.candidate.raw)},
            {"path":SIGNATURE,"contents":STANDARD.encode(&fixture.candidate.signature)},
        ])
    );
    drop(repo);
    assert!(github.deploy(&active));
    assert_eq!(
        github.0.lock().unwrap().served[CATALOG],
        fixture.candidate.raw
    );
}

#[tokio::test]
async fn lost_responses_are_reconciled_and_retries_make_no_duplicate_commits() {
    let fixture = Fixture::new();
    let github = Mock::new(Some(&fixture.baseline));
    github.0.lock().unwrap().mutation = Mutation::LoseResponse;
    let request = fixture.request(false);
    assert_eq!(stage_with(&request, &github).await.unwrap(), STAGED);
    assert_eq!(stage_with(&request, &github).await.unwrap(), STAGED);
    assert_eq!(activate_with(&request, &github).await.unwrap(), ACTIVE);
    assert_eq!(activate_with(&request, &github).await.unwrap(), ACTIVE);
    assert_eq!(github.0.lock().unwrap().writes.len(), 2);
}

#[tokio::test]
async fn persisted_stage_intent_and_head_recover_when_the_followup_read_also_fails() {
    let fixture = Fixture::new();
    let github = Mock::new(Some(&fixture.baseline));
    let request = fixture.request(false);
    github.0.lock().unwrap().mutation = Mutation::LoseResponseAndHead;
    assert!(stage_with(&request, &github).await.is_err());
    assert!(activate_with(&request, &github).await.is_err());
    assert_eq!(stage_with(&request, &github).await.unwrap(), STAGED);
    assert!(activate_with(&request, &github).await.is_err());
    assert_eq!(activate_with(&request, &github).await.unwrap(), ACTIVE);
    assert_eq!(github.0.lock().unwrap().writes.len(), 2);
}

#[tokio::test]
async fn a_persisted_activation_cannot_be_replayed_after_a_branch_rewind() {
    let fixture = Fixture::new();
    let github = Mock::new(Some(&fixture.baseline));
    let request = fixture.request(false);
    stage_with(&request, &github).await.unwrap();
    activate_with(&request, &github).await.unwrap();
    {
        let mut repo = github.0.lock().unwrap();
        repo.oid = STAGED;
        repo.files
            .insert(CATALOG.into(), fixture.baseline.raw.clone());
        repo.files
            .insert(SIGNATURE.into(), fixture.baseline.signature.clone());
    }
    assert!(activate_with(&request, &github).await.is_err());
    assert_eq!(github.0.lock().unwrap().writes.len(), 2);
}

#[tokio::test]
async fn superseded_stage_is_rejected_even_with_matching_tree_and_pair() {
    let fixture = Fixture::new();
    let github = Mock::new(Some(&fixture.baseline));
    let request = fixture.request(false);
    let staged = stage_with(&request, &github).await.unwrap();
    github.0.lock().unwrap().oid = FOREIGN;
    assert!(!github.deploy(&staged));
    assert!(activate_with(&request, &github).await.is_err());
    assert!(stage_with(&request, &github).await.is_err());
    assert_eq!(github.0.lock().unwrap().writes.len(), 1);
}

#[tokio::test]
async fn racing_branch_update_rejects_the_pinned_stage_write_and_disallows_blind_retry() {
    let fixture = Fixture::new();
    let github = Mock::new(Some(&fixture.baseline));
    github.0.lock().unwrap().mutation = Mutation::Race;
    let request = fixture.request(false);
    assert!(stage_with(&request, &github).await.is_err());
    assert!(stage_with(&request, &github).await.is_err());
    let repo = github.0.lock().unwrap();
    assert_eq!(repo.writes.len(), 1);
    assert_eq!(repo.writes[0]["expectedHeadOid"], INITIAL);
    assert!(!repo.files.contains_key(MANIFEST));
}

#[tokio::test]
async fn bootstrap_requires_both_objects_to_be_absent() {
    let fixture = Fixture::new();
    let github = Mock::new(None);
    let request = fixture.request(true);
    github
        .0
        .lock()
        .unwrap()
        .files
        .insert(SIGNATURE.into(), fixture.candidate.signature.clone());
    assert!(stage_with(&request, &github).await.is_err());
    assert_eq!(
        github.0.lock().unwrap().writes,
        [] as [serde_json::Value; 0]
    );
    github.0.lock().unwrap().files.clear();
    assert_eq!(stage_with(&request, &github).await.unwrap(), STAGED);
    assert_eq!(activate_with(&request, &github).await.unwrap(), ACTIVE);
}

#[tokio::test]
async fn baseline_signature_must_match_exactly() {
    let fixture = Fixture::new();
    let github = Mock::new(Some(&fixture.baseline));
    github
        .0
        .lock()
        .unwrap()
        .files
        .get_mut(SIGNATURE)
        .unwrap()
        .push(b'\n');
    assert!(stage_with(&fixture.request(false), &github).await.is_err());
    assert_eq!(
        github.0.lock().unwrap().writes,
        [] as [serde_json::Value; 0]
    );
}

#[tokio::test]
async fn existing_immutable_path_requires_exact_bytes_and_needs_no_stage_commit() {
    let fixture = Fixture::new();
    let github = Mock::new(Some(&fixture.baseline));
    let request = fixture.request(false);
    github
        .0
        .lock()
        .unwrap()
        .files
        .insert(MANIFEST.into(), vec![0; ARTIFACT.len()]);
    assert!(stage_with(&request, &github).await.is_err());
    assert_eq!(
        github.0.lock().unwrap().writes,
        [] as [serde_json::Value; 0]
    );
    github
        .0
        .lock()
        .unwrap()
        .files
        .insert(MANIFEST.into(), ARTIFACT.to_vec());
    assert_eq!(stage_with(&request, &github).await.unwrap(), INITIAL);
    assert_eq!(
        github.0.lock().unwrap().writes,
        [] as [serde_json::Value; 0]
    );
    assert_eq!(activate_with(&request, &github).await.unwrap(), ACTIVE);
    assert_eq!(
        github.0.lock().unwrap().writes[0]["expectedHeadOid"],
        INITIAL
    );
}
