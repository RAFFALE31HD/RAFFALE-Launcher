//! Conditional publication against the S3 origin and a publisher-private lease.

use std::{
    fs::{File, OpenOptions},
    path::Path,
};

use aws_sdk_s3::{
    Client,
    config::{Region, retry::RetryConfig},
    operation::get_object::{GetObjectError, GetObjectOutput},
    primitives::ByteStream,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use launcher_core::install::archive::RelativePath;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest as _, Sha256, Sha512};
use tokio::io::{AsyncRead, AsyncReadExt as _};

use super::{Artifact, Request};
use crate::{
    bundle::{CATALOG_LIMIT, SIGNATURE_LIMIT, SignedPair, sha256},
    error::{Error, Result},
    target::Target,
    workspace::{Workspace, open_input},
};

// The serving distribution must exclude this bucket-root prefix.
const CONTROL: &str = "__raffale_control";
const RECORD_LIMIT: usize = 16 * 1024;
const REVALIDATE: &str = "no-cache";

#[derive(Clone, Debug)]
pub struct Object {
    pub bytes: Vec<u8>,
    pub etag: String,
}

#[derive(Clone, Copy, Debug)]
pub enum Condition<'a> {
    Absent,
    Match(&'a str),
}

#[derive(Clone, Copy, Debug)]
pub enum Body<'a> {
    Control(&'a [u8]),
    Mutable(&'a [u8]),
    File {
        path: &'a Path,
        size: u64,
        sha256: &'a [u8; 32],
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Write {
    Applied,
    Rejected,
}

/// An origin transport with atomic object preconditions and strongly consistent reads.
pub trait Store {
    fn get(&self, key: &str, limit: usize) -> impl Future<Output = Result<Option<Object>>> + Send;
    fn matches(
        &self,
        key: &str,
        size: u64,
        sha256: &[u8; 32],
    ) -> impl Future<Output = Result<bool>> + Send;
    fn put(
        &self,
        key: &str,
        body: Body<'_>,
        condition: Condition<'_>,
    ) -> impl Future<Output = Result<Write>> + Send;
    fn delete(&self, key: &str, etag: &str) -> impl Future<Output = Result<Write>> + Send;
}

pub async fn stage(request: &Request<'_>) -> Result<()> {
    stage_with(&AwsStore::new(request.target).await?, request).await
}

pub async fn activate(request: &Request<'_>) -> Result<()> {
    activate_with(&AwsStore::new(request.target).await?, request).await
}

pub async fn abort_bootstrap(request: &Request<'_>) -> Result<()> {
    abort_bootstrap_with(&AwsStore::new(request.target).await?, request).await
}

/// Complete an activation after the coordinator has verified public readback.
pub async fn complete(request: &Request<'_>) -> Result<()> {
    complete_with(&AwsStore::new(request.target).await?, request).await
}

pub async fn stage_with(store: &impl Store, request: &Request<'_>) -> Result<()> {
    let keys = Keys::new(request.target)?;
    let mut inventory = Vec::with_capacity(request.artifacts.len());
    for artifact in request.artifacts {
        let relative = RelativePath::new(&artifact.relative)
            .map_err(|_| error("An immutable object has an invalid publication path."))?;
        if !relative
            .as_str()
            .split_once('/')
            .is_some_and(|(directory, _)| matches!(directory, "packs" | "covers" | "payloads"))
        {
            return Err(error(
                "An immutable object is outside the publication inventory.",
            ));
        }
        let confined = request
            .bundle
            .workspace
            .path(&format!("public/{relative}"))?;
        if artifact.path != confined {
            return Err(error(
                "An immutable object's workspace path does not match its publication path.",
            ));
        }
        inventory.push((
            keys.public(relative.as_str()),
            artifact,
            inspect_artifact(artifact).await?,
        ));
    }
    for (key, artifact, hash) in &inventory {
        let result = store
            .put(
                key,
                Body::File {
                    path: &artifact.path,
                    size: artifact.size,
                    sha256: hash,
                },
                Condition::Absent,
            )
            .await;
        if !matches!(result, Ok(Write::Applied)) && !store.matches(key, artifact.size, hash).await?
        {
            return Err(error(
                "An immutable upload is missing or conflicts with the staged bytes. Verify the origin and retry staging.",
            ));
        }
    }
    Ok(())
}

pub async fn activate_with(store: &impl Store, request: &Request<'_>) -> Result<()> {
    let keys = Keys::new(request.target)?;
    if keys.observe(store).await?.matches(Some(request.candidate)) {
        return Ok(());
    }

    let journal = Journal::new(&request.bundle.workspace, &keys)?;
    let _guard = journal.lock()?;
    let observed = keys.observe(store).await?;
    if observed.matches(Some(request.candidate)) {
        return Ok(());
    }
    let mut attempt = journal.load_or_prepare(request, &observed)?;
    let Some(lease) = attempt.lease(store, &keys, &observed).await? else {
        if attempt.phase == Phase::Restoring && observed.matches(request.baseline) {
            journal.remove()?;
            return Err(restored());
        }
        return Err(reconcile());
    };

    let observed = keys.observe(store).await?;
    if observed.matches(Some(request.candidate)) {
        return Ok(());
    }
    match attempt.phase {
        Phase::Prepared | Phase::SignaturePending | Phase::CatalogPending => {
            activate_locked(
                store,
                request,
                &keys,
                &journal,
                &mut attempt,
                &lease,
                observed,
            )
            .await
        }
        Phase::Restoring => {
            restore_signature(store, request, &keys, &journal, &attempt, &lease).await?;
            Err(restored())
        }
        Phase::Aborting => Err(error(
            "Finish the interrupted bootstrap abort before activating.",
        )),
    }
}

async fn activate_locked(
    store: &impl Store,
    request: &Request<'_>,
    keys: &Keys,
    journal: &Journal<'_>,
    attempt: &mut Attempt,
    lease: &OwnedLease,
    mut observed: Pair,
) -> Result<()> {
    if lease.phase == LeasePhase::Aborting {
        return Err(error(
            "Finish the interrupted bootstrap abort before activating.",
        ));
    }
    if !observed.catalog_is_baseline(request.baseline, &attempt.before) {
        return Err(reconcile());
    }
    if attempt.phase == Phase::Prepared {
        if !observed.matches(request.baseline) || observed.tags() != attempt.before {
            return Err(reconcile());
        }
        attempt.phase = Phase::SignaturePending;
        journal.save(attempt)?;
    }
    if attempt.phase == Phase::SignaturePending
        && !observed.signature_matches(&request.candidate.signature)
    {
        if !observed.matches(request.baseline) || observed.tags() != attempt.before {
            return Err(reconcile());
        }
        let _outcome = store
            .put(
                &keys.signature,
                Body::Mutable(&request.candidate.signature),
                condition(attempt.before.signature.as_deref()),
            )
            .await;
        observed = keys.observe(store).await?;
        if !observed.catalog_is_baseline(request.baseline, &attempt.before)
            || !observed.signature_matches(&request.candidate.signature)
        {
            return Err(reconcile());
        }
    }
    let signature = observed.signature.as_ref().ok_or_else(reconcile)?;
    if signature.bytes != request.candidate.signature {
        return Err(reconcile());
    }

    let first_catalog_submission =
        attempt.phase == Phase::SignaturePending && lease.phase == LeasePhase::Ready;
    if attempt.phase == Phase::SignaturePending {
        attempt.phase = Phase::CatalogPending;
        attempt.signature_tag = Some(signature.etag.clone());
        journal.save(attempt)?;
    }
    if attempt.signature_tag.as_deref() != Some(signature.etag.as_str()) {
        return Err(reconcile());
    }
    // An abort needs independent origin evidence that catalog submission
    // never began, even if the local filesystem restores an older receipt.
    let lease = attempt
        .mark_lease(store, keys, lease, LeasePhase::CatalogSubmitted)
        .await?;
    let outcome = store
        .put(
            &keys.catalog,
            Body::Mutable(&request.candidate.raw),
            condition(attempt.before.catalog.as_deref()),
        )
        .await;
    observed = keys.observe(store).await?;
    if observed.matches(Some(request.candidate)) {
        attempt.committed = Some(observed.tags());
        journal.save(attempt)?;
        return Ok(());
    }
    if first_catalog_submission
        && matches!(outcome, Ok(Write::Rejected))
        && observed.catalog_is_baseline(request.baseline, &attempt.before)
        && observed.signature_is_candidate(request.candidate, attempt)
        && request.baseline.is_some()
    {
        attempt.phase = Phase::Restoring;
        journal.save(attempt)?;
        restore_signature(store, request, keys, journal, attempt, &lease).await?;
        return Err(restored());
    }
    Err(reconcile())
}

async fn restore_signature(
    store: &impl Store,
    request: &Request<'_>,
    keys: &Keys,
    journal: &Journal<'_>,
    attempt: &Attempt,
    lease: &OwnedLease,
) -> Result<()> {
    if lease.phase != LeasePhase::CatalogSubmitted {
        return Err(reconcile());
    }
    let baseline = request.baseline.ok_or_else(reconcile)?;
    let observed = keys.observe(store).await?;
    if !observed.catalog_is_baseline(Some(baseline), &attempt.before) {
        return Err(reconcile());
    }
    if !observed.matches(Some(baseline)) {
        if !observed.signature_is_candidate(request.candidate, attempt) {
            return Err(reconcile());
        }
        let tag = attempt.signature_tag.as_deref().ok_or_else(reconcile)?;
        let _outcome = store
            .put(
                &keys.signature,
                Body::Mutable(&baseline.signature),
                Condition::Match(tag),
            )
            .await;
        let restored = keys.observe(store).await?;
        if !restored.matches(Some(baseline))
            || !restored.catalog_is_baseline(Some(baseline), &attempt.before)
        {
            return Err(reconcile());
        }
    }
    release(store, keys, &lease.object).await?;
    journal.remove()
}

pub async fn abort_bootstrap_with(store: &impl Store, request: &Request<'_>) -> Result<()> {
    if request.baseline.is_some() {
        return Err(error("Only a bootstrap attempt can be aborted."));
    }
    let keys = Keys::new(request.target)?;
    reject_committed(&keys.observe(store).await?, request.candidate)?;

    let journal = Journal::new(&request.bundle.workspace, &keys)?;
    let _guard = journal.lock()?;
    let mut attempt = journal.load(request)?.ok_or_else(reconcile)?;
    if !matches!(attempt.phase, Phase::SignaturePending | Phase::Aborting) {
        return Err(error(
            "The catalog may have been submitted. Reconcile activation or publish a higher signed revision.",
        ));
    }
    let lease = attempt.observed_lease(store, &keys).await?;
    let observed = keys.observe(store).await?;
    reject_committed(&observed, request.candidate)?;
    let Some(lease) = lease else {
        return if attempt.phase == Phase::Aborting && observed.matches(None) {
            journal.remove()
        } else {
            Err(reconcile())
        };
    };
    if lease.phase == LeasePhase::CatalogSubmitted {
        return Err(error(
            "The catalog may have been submitted. Reconcile activation or publish a higher signed revision.",
        ));
    }
    if observed.catalog.is_some() {
        return Err(reconcile());
    }
    let lease = if let Some(signature) = observed.signature.as_ref() {
        if signature.bytes != request.candidate.signature
            || attempt
                .signature_tag
                .as_ref()
                .is_some_and(|tag| *tag != signature.etag)
        {
            return Err(reconcile());
        }
        attempt.phase = Phase::Aborting;
        attempt.signature_tag = Some(signature.etag.clone());
        journal.save(&attempt)?;
        let lease = attempt
            .mark_lease(store, &keys, &lease, LeasePhase::Aborting)
            .await?;
        let current = keys.observe(store).await?;
        reject_committed(&current, request.candidate)?;
        if current.catalog.is_some() || !current.signature_is_candidate(request.candidate, &attempt)
        {
            return Err(reconcile());
        }
        let outcome = store.delete(&keys.signature, &signature.etag).await;
        if !keys.observe(store).await?.matches(None) {
            outcome?;
            return Err(reconcile());
        }
        lease
    } else if attempt.phase == Phase::Aborting && lease.phase == LeasePhase::Aborting {
        lease
    } else {
        return Err(reconcile());
    };
    release(store, &keys, &lease.object).await?;
    journal.remove()
}

pub async fn complete_with(store: &impl Store, request: &Request<'_>) -> Result<()> {
    let keys = Keys::new(request.target)?;
    let journal = Journal::new(&request.bundle.workspace, &keys)?;
    let _guard = journal.lock()?;
    let observed = keys.observe(store).await?;
    if !observed.matches(Some(request.candidate)) {
        return Err(reconcile());
    }
    let Some(mut attempt) = journal.load(request)? else {
        return Ok(());
    };
    let current = observed.tags();
    if attempt
        .committed
        .as_ref()
        .is_some_and(|recorded| *recorded != current)
    {
        return Err(reconcile());
    }
    if let Some(lease) = attempt.observed_lease(store, &keys).await? {
        if lease.phase != LeasePhase::CatalogSubmitted {
            return Err(reconcile());
        }
        attempt.committed = Some(current);
        journal.save(&attempt)?;
        release(store, &keys, &lease.object).await?;
    }
    journal.remove()
}

fn reject_committed(observed: &Pair, candidate: &SignedPair) -> Result<()> {
    if observed.matches(Some(candidate)) {
        return Err(error(
            "The candidate is already committed. Verify the active release or publish a higher signed revision.",
        ));
    }
    Ok(())
}

async fn release(store: &impl Store, keys: &Keys, lease: &Object) -> Result<()> {
    let current = store.get(&keys.lease, RECORD_LIMIT).await?;
    let Some(current) = current else {
        return Ok(());
    };
    if current.etag != lease.etag || current.bytes != lease.bytes {
        return Err(reconcile());
    }
    let _outcome = store.delete(&keys.lease, &lease.etag).await;
    if store.get(&keys.lease, RECORD_LIMIT).await?.is_some() {
        return Err(error(
            "The lease could not be released conditionally. Reconcile the recorded attempt before retrying.",
        ));
    }
    Ok(())
}

struct Keys {
    prefix: String,
    catalog: String,
    signature: String,
    lease: String,
    local: String,
}

impl Keys {
    fn new(target: &Target) -> Result<Self> {
        let Target::S3 { bucket, prefix, .. } = target else {
            return Err(error("Use an S3 publication target."));
        };
        if (!prefix.is_empty() && RelativePath::new(prefix).is_err())
            || prefix.split('/').next() == Some(CONTROL)
        {
            return Err(error(
                "The publication prefix overlaps the S3 control namespace or is invalid.",
            ));
        }
        let identity = sha256(format!("{bucket}/{prefix}").as_bytes());
        // The bucket already namespaces the lease. Alternate spellings of the
        // same bucket must still address the same lease object.
        let lease_id = sha256(prefix.as_bytes());
        let prefix = if prefix.is_empty() {
            String::new()
        } else {
            format!("{prefix}/")
        };
        Ok(Self {
            catalog: format!("{prefix}catalog.json"),
            signature: format!("{prefix}catalog.json.minisig"),
            lease: format!("{CONTROL}/leases/{lease_id}"),
            local: format!("control/s3/{identity}"),
            prefix,
        })
    }

    fn public(&self, relative: &str) -> String {
        format!("{}{relative}", self.prefix)
    }

    async fn observe(&self, store: &impl Store) -> Result<Pair> {
        Ok(Pair {
            catalog: store.get(&self.catalog, CATALOG_LIMIT).await?,
            signature: store.get(&self.signature, SIGNATURE_LIMIT).await?,
        })
    }
}

struct Pair {
    catalog: Option<Object>,
    signature: Option<Object>,
}

impl Pair {
    fn matches(&self, expected: Option<&SignedPair>) -> bool {
        match expected {
            Some(pair) => {
                self.catalog
                    .as_ref()
                    .is_some_and(|catalog| catalog.bytes == pair.raw)
                    && self.signature_matches(&pair.signature)
            }
            None => self.catalog.is_none() && self.signature.is_none(),
        }
    }

    fn catalog_is_baseline(&self, baseline: Option<&SignedPair>, before: &Tags) -> bool {
        match (baseline, &self.catalog) {
            (Some(baseline), Some(catalog)) => {
                catalog.bytes == baseline.raw
                    && Some(catalog.etag.as_str()) == before.catalog.as_deref()
            }
            (None, None) => before.catalog.is_none(),
            _ => false,
        }
    }

    fn signature_matches(&self, expected: &[u8]) -> bool {
        self.signature
            .as_ref()
            .is_some_and(|signature| signature.bytes == expected)
    }

    fn signature_is_candidate(&self, candidate: &SignedPair, attempt: &Attempt) -> bool {
        self.signature.as_ref().is_some_and(|signature| {
            signature.bytes == candidate.signature
                && Some(signature.etag.as_str()) == attempt.signature_tag.as_deref()
        })
    }

    fn tags(&self) -> Tags {
        Tags {
            catalog: self.catalog.as_ref().map(|object| object.etag.clone()),
            signature: self.signature.as_ref().map(|object| object.etag.clone()),
        }
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Tags {
    catalog: Option<String>,
    signature: Option<String>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Prepared,
    SignaturePending,
    CatalogPending,
    Restoring,
    Aborting,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    lease: Lease,
    before: Tags,
    phase: Phase,
    signature_tag: Option<String>,
    committed: Option<Tags>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Lease {
    version: u32,
    owner: String,
    binding: String,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum LeasePhase {
    Ready,
    CatalogSubmitted,
    Aborting,
}

struct OwnedLease {
    object: Object,
    phase: LeasePhase,
}

impl Attempt {
    async fn observed_lease(&self, store: &impl Store, keys: &Keys) -> Result<Option<OwnedLease>> {
        let Some(object) = store.get(&keys.lease, RECORD_LIMIT).await? else {
            return Ok(None);
        };
        let (lease, phase): (Lease, LeasePhase) =
            serde_json::from_slice(&object.bytes).map_err(|_| reconcile())?;
        if lease != self.lease {
            return Err(error(
                "An unreconciled S3 lease is owned by another attempt. Resume it from its original publisher workspace.",
            ));
        }
        Ok(Some(OwnedLease { object, phase }))
    }

    async fn lease(
        &self,
        store: &impl Store,
        keys: &Keys,
        observed: &Pair,
    ) -> Result<Option<OwnedLease>> {
        let lease = self.observed_lease(store, keys).await?;
        if lease.is_some() || self.phase != Phase::Prepared {
            return Ok(lease);
        }
        if observed.tags() != self.before {
            return Err(reconcile());
        }
        let _outcome = store
            .put(
                &keys.lease,
                Body::Control(&encode(&(&self.lease, LeasePhase::Ready))?),
                Condition::Absent,
            )
            .await;
        self.observed_lease(store, keys).await
    }

    async fn mark_lease(
        &self,
        store: &impl Store,
        keys: &Keys,
        lease: &OwnedLease,
        phase: LeasePhase,
    ) -> Result<OwnedLease> {
        if lease.phase != phase {
            if lease.phase != LeasePhase::Ready {
                return Err(reconcile());
            }
            let _outcome = store
                .put(
                    &keys.lease,
                    Body::Control(&encode(&(&self.lease, phase))?),
                    Condition::Match(&lease.object.etag),
                )
                .await;
        }
        self.observed_lease(store, keys)
            .await?
            .filter(|observed| observed.phase == phase)
            .ok_or_else(reconcile)
    }
}

struct Journal<'a> {
    workspace: &'a Workspace,
    record: String,
    lock_path: String,
}

impl<'a> Journal<'a> {
    fn new(workspace: &'a Workspace, keys: &Keys) -> Result<Self> {
        let record = format!("{}.json", keys.local);
        workspace.path(&record)?;
        Ok(Self {
            workspace,
            record,
            lock_path: format!("{}.lock", keys.local),
        })
    }

    fn lock(&self) -> Result<File> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.workspace.prepare_path(&self.lock_path)?)
            .map_err(|_| error("Could not open the local S3 attempt lock."))?;
        file.try_lock().map_err(|_| {
            error(
                "Another invocation is using this workspace's S3 attempt. Retry after it finishes.",
            )
        })?;
        Ok(file)
    }

    fn load(&self, request: &Request<'_>) -> Result<Option<Attempt>> {
        let bytes = self.workspace.optional_read(&self.record, RECORD_LIMIT)?;
        let Some(bytes) = bytes else { return Ok(None) };
        let attempt: Attempt = serde_json::from_slice(&bytes).map_err(|_| reconcile())?;
        if attempt.lease.version != 1 || attempt.lease.binding != binding(request)? {
            return Err(error(
                "The recorded S3 attempt belongs to another signed pair or target. Reconcile it before publishing.",
            ));
        }
        Ok(Some(attempt))
    }

    fn load_or_prepare(&self, request: &Request<'_>, observed: &Pair) -> Result<Attempt> {
        if let Some(attempt) = self.load(request)? {
            return Ok(attempt);
        }
        if !observed.matches(request.baseline) {
            return Err(reconcile());
        }
        let path = self.workspace.prepare_path(&self.record)?;
        let parent = path.parent().ok_or_else(reconcile)?;
        let nonce = tempfile::Builder::new()
            .rand_bytes(24)
            .tempfile_in(parent)
            .map_err(|_| error("Could not generate the publisher lease owner."))?;
        let owner = nonce
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(reconcile)?;
        let attempt = Attempt {
            lease: Lease {
                version: 1,
                owner: owner.into(),
                binding: binding(request)?,
            },
            before: observed.tags(),
            phase: Phase::Prepared,
            signature_tag: None,
            committed: None,
        };
        self.save(&attempt)?;
        Ok(attempt)
    }

    fn save(&self, attempt: &Attempt) -> Result<()> {
        self.workspace.write(&self.record, &encode(attempt)?)
    }

    fn remove(&self) -> Result<()> {
        match std::fs::remove_file(self.workspace.path(&self.record)?) {
            Ok(()) => Ok(()),
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(error("Could not clear the reconciled S3 attempt record.")),
        }
    }
}

fn binding(request: &Request<'_>) -> Result<String> {
    let fingerprints = |pair: &SignedPair| (sha256(&pair.raw), sha256(&pair.signature));
    Ok(sha256(&encode(&(
        request.target.identity(),
        request.receipt_key,
        request.baseline.map(fingerprints),
        fingerprints(request.candidate),
    ))?))
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| error("Could not encode the private S3 attempt."))
}

fn condition(etag: Option<&str>) -> Condition<'_> {
    etag.map_or(Condition::Absent, Condition::Match)
}

fn error(message: &'static str) -> Error {
    Error::new("S3 publication", message)
}

fn reconcile() -> Error {
    error(
        "The S3 origin or lease differs from the expected attempt. Reconcile the recorded pair before retrying.",
    )
}

fn restored() -> Error {
    error(
        "S3 rejected the catalog write. The previous signed pair was restored. Review the origin and retry.",
    )
}

pub(super) struct AwsStore {
    client: Client,
    bucket: String,
}

impl AwsStore {
    /// Verify that protected objects will stay private and acquire immutable version IDs.
    pub(super) async fn require_private_versioned_bucket(&self) -> Result<()> {
        let deny = || error("The private bucket needs public access blocks and versioning.");
        let access = self
            .client
            .get_public_access_block()
            .bucket(&self.bucket)
            .send()
            .await
            .map_err(|_| deny())?;
        let access = access
            .public_access_block_configuration()
            .ok_or_else(deny)?;
        if ![
            access.block_public_acls(),
            access.ignore_public_acls(),
            access.block_public_policy(),
            access.restrict_public_buckets(),
        ]
        .iter()
        .all(|flag| *flag == Some(true))
        {
            return Err(deny());
        }
        let versioning = self
            .client
            .get_bucket_versioning()
            .bucket(&self.bucket)
            .send()
            .await
            .map_err(|_| deny())?;
        if versioning.status() != Some(&aws_sdk_s3::types::BucketVersioningStatus::Enabled) {
            return Err(deny());
        }
        Ok(())
    }

    pub(super) async fn new(target: &Target) -> Result<Self> {
        let Target::S3 { bucket, region, .. } = target else {
            return Err(error("Use an S3 publication target."));
        };
        Ok(Self::bucket(bucket, region).await)
    }

    pub(super) async fn bucket(bucket: &str, region: &str) -> Self {
        let config = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .region(Region::new(region.to_owned()))
            // The adapter reconciles ambiguous writes itself.
            .retry_config(RetryConfig::standard().with_max_attempts(1))
            .load()
            .await;
        let mut service_config = aws_sdk_s3::config::Builder::from(&config);
        // Endpoint overrides would change the write destination independently
        // of the target reviewed by the publisher.
        service_config.set_endpoint_url(None);
        Self {
            client: Client::from_conf(service_config.build()),
            bucket: bucket.to_owned(),
        }
    }

    async fn object(&self, key: &str) -> Result<Option<GetObjectOutput>> {
        match self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
        {
            Ok(object) => Ok(Some(object)),
            Err(failure)
                if failure
                    .as_service_error()
                    .is_some_and(GetObjectError::is_no_such_key) =>
            {
                Ok(None)
            }
            Err(_) => Err(error(
                "Could not read the S3 origin. Check credentials and permissions.",
            )),
        }
    }
}

pub(super) fn catalog_key(target: &Target) -> Result<String> {
    Ok(Keys::new(target)?.catalog)
}

impl Store for AwsStore {
    async fn get(&self, key: &str, limit: usize) -> Result<Option<Object>> {
        let Some(object) = self.object(key).await? else {
            return Ok(None);
        };
        let etag = object
            .e_tag()
            .filter(|value| strong_etag(value))
            .ok_or_else(reconcile)?
            .to_owned();
        let mut bytes = Vec::new();
        object
            .body
            .into_async_read()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| error("Could not read the S3 origin response."))?;
        if bytes.len() > limit {
            return Err(error("An S3 origin object exceeds its byte limit."));
        }
        Ok(Some(Object { bytes, etag }))
    }

    async fn matches(&self, key: &str, size: u64, expected_sha256: &[u8; 32]) -> Result<bool> {
        let Some(object) = self.object(key).await? else {
            return Ok(false);
        };
        let Some(hashes) = hash_stream(object.body.into_async_read(), size).await? else {
            return Ok(false);
        };
        Ok(&hashes.sha256 == expected_sha256)
    }

    async fn put(&self, key: &str, body: Body<'_>, condition: Condition<'_>) -> Result<Write> {
        let mut operation = self.client.put_object().bucket(&self.bucket).key(key);
        operation = match condition {
            Condition::Absent => operation.if_none_match("*"),
            Condition::Match(tag) => operation.if_match(tag),
        };
        match body {
            Body::Control(bytes) => operation = operation.body(ByteStream::from(bytes.to_vec())),
            Body::Mutable(bytes) => {
                operation = operation
                    .cache_control(REVALIDATE)
                    .body(ByteStream::from(bytes.to_vec()));
            }
            Body::File { path, size, sha256 } => {
                let length = i64::try_from(size)
                    .map_err(|_| error("The staged object exceeds the S3 write size."))?;
                let stream = ByteStream::from_path(path)
                    .await
                    .map_err(|_| error("Could not open the staged S3 object."))?;
                operation = operation
                    .content_length(length)
                    .checksum_sha256(STANDARD.encode(sha256))
                    .body(stream);
            }
        }
        match operation.send().await {
            Ok(_) => Ok(Write::Applied),
            Err(failure)
                if failure
                    .raw_response()
                    .is_some_and(|response| matches!(response.status().as_u16(), 409 | 412)) =>
            {
                Ok(Write::Rejected)
            }
            Err(_) => Err(error(
                "The conditional S3 write did not return success. Reconcile the origin before retrying.",
            )),
        }
    }

    async fn delete(&self, key: &str, etag: &str) -> Result<Write> {
        match self
            .client
            .delete_object()
            .bucket(&self.bucket)
            .key(key)
            .if_match(etag)
            .send()
            .await
        {
            Ok(_) => Ok(Write::Applied),
            Err(failure)
                if failure
                    .raw_response()
                    .is_some_and(|response| matches!(response.status().as_u16(), 409 | 412)) =>
            {
                Ok(Write::Rejected)
            }
            Err(_) => Err(error(
                "S3 did not confirm the conditional delete. Check conditional delete support and permissions.",
            )),
        }
    }
}

fn strong_etag(value: &str) -> bool {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .is_some_and(|tag| {
            tag.len() <= 256
                && tag
                    .bytes()
                    .all(|byte| byte == b'!' || (b'#'..=b'~').contains(&byte))
        })
}

struct Hashes {
    sha1: [u8; 20],
    sha256: [u8; 32],
    sha512: [u8; 64],
}

async fn hash_stream(mut input: impl AsyncRead + Unpin, size: u64) -> Result<Option<Hashes>> {
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut sha512 = Sha512::new();
    let mut total = 0u64;
    let mut buffer = vec![0; 32 * 1024];
    loop {
        let read = input
            .read(&mut buffer)
            .await
            .map_err(|_| error("Could not read immutable object bytes."))?;
        if read == 0 {
            break;
        }
        let Some(count) = total
            .checked_add(read as u64)
            .filter(|count| *count <= size)
        else {
            return Ok(None);
        };
        total = count;
        sha1.update(&buffer[..read]);
        sha256.update(&buffer[..read]);
        sha512.update(&buffer[..read]);
    }
    Ok((total == size).then(|| Hashes {
        sha1: sha1.finalize().into(),
        sha256: sha256.finalize().into(),
        sha512: sha512.finalize().into(),
    }))
}

async fn inspect_artifact(artifact: &Artifact) -> Result<[u8; 32]> {
    let file = tokio::fs::File::from_std(open_input(&artifact.path)?);
    let hashes = hash_stream(file, artifact.size)
        .await?
        .ok_or_else(|| error("The staged S3 object does not match its declared size."))?;
    let entries = [
        (artifact.hashes.sha1.as_deref(), hashes.sha1.as_slice()),
        (artifact.hashes.sha256.as_deref(), hashes.sha256.as_slice()),
        (artifact.hashes.sha512.as_deref(), hashes.sha512.as_slice()),
    ];
    if entries.iter().all(|(expected, _)| expected.is_none())
        || entries.into_iter().any(|(expected, actual)| {
            expected.is_some_and(|expected| !matches_hex(expected, actual))
        })
    {
        return Err(error(
            "The staged S3 object does not match its declared digests.",
        ));
    }
    Ok(hashes.sha256)
}

fn matches_hex(expected: &str, actual: &[u8]) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";

    let (pairs, remainder) = expected.as_bytes().as_chunks::<2>();
    remainder.is_empty()
        && pairs.len() == actual.len()
        && pairs.iter().zip(actual).all(|(pair, byte)| {
            let encoded = [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]];
            pair.eq_ignore_ascii_case(&encoded)
        })
}
