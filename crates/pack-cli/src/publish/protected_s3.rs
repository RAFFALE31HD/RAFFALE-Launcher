//! Hosted paired publication with private S3 objects and a `DynamoDB` pointer.

use std::path::Path;

use aws_sdk_dynamodb::{Client, config::Region, types::AttributeValue};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncReadExt;

use super::{
    Phase,
    protected::{CoordinatedPublisher, PairedPublication, PublicationSide, activate_pair},
    publish,
    s3::{AwsStore, Body, Condition, Store as _, catalog_key},
};
use crate::{
    bundle::{Bundle, CATALOG_LIMIT, sha256},
    diff::{private_review_digest, review_digest},
    error::Result,
    protected::{ProtectedCandidate, private_error},
    target::Target,
    transfer::Transfer,
    trust,
    verify::{Mode, verify},
    workspace::read_input,
};

const ACTIVE_KEY: &str = "publication#active";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    bucket: String,
    region: String,
    table: String,
}

impl Config {
    fn load(path: &Path) -> Result<Self> {
        let raw = read_input(path, 16 * 1024)?;
        let config: Self = toml::from_str(std::str::from_utf8(&raw).map_err(|_| failed())?)
            .map_err(|_| failed())?;
        if !config.bucket.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-')
        }) || !config
            .region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            || config.bucket.is_empty()
            || config.region.is_empty()
            || config.table.is_empty()
            || !config.valid_table()
        {
            return Err(failed());
        }
        Ok(config)
    }

    fn identity(&self) -> String {
        format!("aws:{}:{}:{}", self.region, self.bucket, self.table)
    }

    fn valid_table(&self) -> bool {
        let Some(tail) = self
            .table
            .strip_prefix(&format!("arn:aws:dynamodb:{}:", self.region))
        else {
            return false;
        };
        let Some((account, table)) = tail.split_once(":table/") else {
            return false;
        };
        account.len() == 12
            && account.bytes().all(|byte| byte.is_ascii_digit())
            && !table.is_empty()
            && table
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    }
}

pub(crate) struct PublishProtected<'a> {
    pub public_bundle: &'a Path,
    pub private_candidate: &'a Path,
    pub private_baseline: Option<&'a Path>,
    pub config: &'a Path,
    pub public_target: &'a Target,
    pub phase: Phase,
    pub approved_public: Option<&'a str>,
    pub approved_private: Option<&'a str>,
}

pub(crate) async fn publish_protected(request: PublishProtected<'_>) -> Result<()> {
    let Target::S3 { bucket, .. } = request.public_target else {
        return Err(private_error(
            "Coordinated hosted publishing requires a public S3 target.",
        ));
    };
    let config = Config::load(request.config)?;
    if config.bucket == *bucket {
        return Err(private_error(
            "The public and private origins must use separate buckets.",
        ));
    }
    let public = Bundle::open(request.public_bundle)?;
    if request.public_target.catalog_url() != &public.origin {
        return Err(failed());
    }
    let key = trust::public_key(None)?.ok_or_else(failed)?;
    let source = trust::source(&public.origin, None)?.ok_or_else(failed)?;
    let candidate = public.signed(&source)?;
    let baseline = public.baseline(&source)?;
    public.validate_transition(baseline.as_ref())?;
    let identity = request
        .private_baseline
        .map(|path| ProtectedCandidate::open(path, &key))
        .transpose()?;
    let private = ProtectedCandidate::open(request.private_candidate, &key)?;
    private.validate_transition(identity.as_ref())?;
    if !private.matches_public_catalog(&candidate.raw)
        || private.target_profile() != config.identity()
    {
        return Err(private_error(
            "The protected candidate does not match the reviewed target and public catalog.",
        ));
    }
    let review = review_digest(
        &candidate.raw,
        baseline
            .as_ref()
            .map(|pair| (pair.raw.as_slice(), pair.signature.as_slice())),
        request.public_target,
    );
    let baseline_digest = baseline.as_ref().map(|pair| sha256(&pair.raw));
    let pair = PairedPublication {
        public_catalog: &candidate.raw,
        previous_public_digest: baseline_digest.as_deref(),
        expected_public_review: &review,
        private: &private,
        previous_private: identity.as_ref(),
    };
    validate_approvals(&request, &pair)?;
    let cloud = aws_config::defaults(aws_config::BehaviorVersion::latest())
        .region(Region::new(config.region.clone()))
        .load()
        .await;
    let mut dynamodb = aws_sdk_dynamodb::config::Builder::from(&cloud);
    dynamodb.set_endpoint_url(None);
    let target = Hosted {
        public: &public,
        public_target: request.public_target,
        public_store: AwsStore::new(request.public_target).await?,
        private_store: AwsStore::bucket(&config.bucket, &config.region).await,
        dynamodb: Client::from_conf(dynamodb.build()),
        table: config.table,
        private_revision: private.index().revision,
        previous_private_revision: identity.as_ref().map(|baseline| baseline.index().revision),
        public_review: &review,
        key: &key,
    };
    target
        .private_store
        .require_private_versioned_bucket()
        .await
        .map_err(|_| failed())?;
    match request.phase {
        Phase::Stage if request.approved_public.is_none() && request.approved_private.is_none() => {
            publish(&public, request.public_target, Phase::Stage, None).await?;
            target.private_inventory(&private, true).await
        }
        Phase::Activate => {
            let (Some(public), Some(private)) = (request.approved_public, request.approved_private)
            else {
                return Err(private_error("Both approval digests are required."));
            };
            activate_pair(&pair, &target, public, private).await
        }
        _ => Err(private_error(
            "The coordinated publication phase or approval arguments are invalid.",
        )),
    }
}

fn validate_approvals(request: &PublishProtected<'_>, pair: &PairedPublication<'_>) -> Result<()> {
    match request.phase {
        Phase::Stage if request.approved_public.is_none() && request.approved_private.is_none() => {
            Ok(())
        }
        Phase::Activate => {
            let expected = private_review_digest(
                pair.private,
                pair.previous_private,
                pair.expected_public_review,
            )?;
            if request.approved_public == Some(pair.expected_public_review)
                && request.approved_private == Some(expected.as_str())
            {
                Ok(())
            } else {
                Err(private_error(
                    "Both approvals must match the staged candidates.",
                ))
            }
        }
        _ => Err(private_error(
            "The coordinated publication phase or approval arguments are invalid.",
        )),
    }
}

struct Hosted<'a> {
    public: &'a Bundle,
    public_target: &'a Target,
    public_store: AwsStore,
    private_store: AwsStore,
    dynamodb: Client,
    table: String,
    private_revision: u64,
    previous_private_revision: Option<u64>,
    public_review: &'a str,
    key: &'a str,
}

impl Hosted<'_> {
    async fn private_inventory(&self, candidate: &ProtectedCandidate, write: bool) -> Result<()> {
        let verified = ProtectedCandidate::open(candidate.workspace.root(), self.key)?;
        if verified.index_digest() != candidate.index_digest()
            || verified.inventory_keys() != candidate.inventory_keys()
        {
            return Err(failed());
        }
        for key in candidate.inventory_keys() {
            let local = candidate.artifact_path(key)?;
            let file = crate::workspace::open_input(&local)?;
            let size = file.metadata().map_err(|_| failed())?.len();
            let mut file = tokio::fs::File::from_std(file);
            let mut digest = Sha256::new();
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let read = file.read(&mut buffer).await.map_err(|_| failed())?;
                if read == 0 {
                    break;
                }
                digest.update(&buffer[..read]);
            }
            let checksum: [u8; 32] = digest.finalize().into();
            if write
                && !self
                    .private_store
                    .matches(key, size, &checksum)
                    .await
                    .map_err(|_| failed())?
            {
                self.private_store
                    .put(
                        key,
                        Body::File {
                            path: &local,
                            size,
                            sha256: &checksum,
                        },
                        Condition::Absent,
                    )
                    .await
                    .map_err(|_| failed())?;
            }
            if !self
                .private_store
                .matches(key, size, &checksum)
                .await
                .map_err(|_| failed())?
            {
                return Err(failed());
            }
        }
        Ok(())
    }
}

impl CoordinatedPublisher for Hosted<'_> {
    async fn read_active(&self, side: PublicationSide) -> Result<Option<String>> {
        match side {
            PublicationSide::Public => Ok(self
                .public_store
                .get(&catalog_key(self.public_target)?, CATALOG_LIMIT)
                .await?
                .map(|object| sha256(&object.bytes))),
            PublicationSide::Private => {
                let result = self
                    .dynamodb
                    .get_item()
                    .table_name(&self.table)
                    .key("pk", AttributeValue::S(ACTIVE_KEY.into()))
                    .consistent_read(true)
                    .send()
                    .await
                    .map_err(|_| failed())?;
                result
                    .item()
                    .map(|row| {
                        row.get("digest")
                            .and_then(|value| value.as_s().ok())
                            .cloned()
                            .ok_or_else(failed)
                    })
                    .transpose()
            }
        }
    }

    async fn verify_staged(&self, pair: &PairedPublication<'_>) -> Result<()> {
        let source = trust::source(&self.public.origin, None)?.ok_or_else(failed)?;
        verify(self.public, Mode::Hosted, Some(&source), &Transfer::new()?).await?;
        self.private_inventory(pair.private, false).await
    }

    async fn activate(
        &self,
        side: PublicationSide,
        expected: Option<&str>,
        next: &str,
    ) -> Result<()> {
        match side {
            PublicationSide::Public => {
                publish(
                    self.public,
                    self.public_target,
                    Phase::Activate,
                    Some(self.public_review),
                )
                .await
            }
            PublicationSide::Private => {
                let write = self
                    .dynamodb
                    .put_item()
                    .table_name(&self.table)
                    .item("pk", AttributeValue::S(ACTIVE_KEY.into()))
                    .item(
                        "revision",
                        AttributeValue::N(self.private_revision.to_string()),
                    )
                    .item("digest", AttributeValue::S(next.into()));
                let write = if let Some(expected) = expected {
                    let prior_revision = self.previous_private_revision.ok_or_else(failed)?;
                    write
                        .condition_expression("digest = :prior AND #revision = :prior_revision")
                        .expression_attribute_names("#revision", "revision")
                        .expression_attribute_values(":prior", AttributeValue::S(expected.into()))
                        .expression_attribute_values(
                            ":prior_revision",
                            AttributeValue::N(prior_revision.to_string()),
                        )
                } else {
                    write.condition_expression("attribute_not_exists(pk)")
                };
                write.send().await.map_err(|_| failed())?;
                Ok(())
            }
        }
    }

    async fn verify_active(&self, pair: &PairedPublication<'_>) -> Result<()> {
        let source = trust::source(&self.public.origin, None)?.ok_or_else(failed)?;
        let candidate = self.public.signed(&source)?;
        super::confirm_served_pair(&Transfer::new()?, &self.public.origin, &candidate).await?;
        self.private_inventory(pair.private, false).await
    }
}

fn failed() -> crate::error::Error {
    private_error("The protected publication could not be verified.")
}
