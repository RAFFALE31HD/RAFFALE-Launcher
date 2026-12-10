//! Staging and activation under the signed publication contract.

use std::{collections::BTreeMap, path::PathBuf};

use launcher_core::catalog::{Digests, FileHashes, ManagedFile};
use url::Url;

use crate::{
    bundle::{Bundle, CATALOG_LIMIT, SIGNATURE_LIMIT, SignedPair, public_path},
    diff::review_digest,
    error::{Error, Result},
    target::Target,
    transfer::Transfer,
    trust,
    verify::{Mode, verify},
};

pub mod github;
pub mod protected;
#[cfg(feature = "s3")]
pub(crate) mod protected_s3;
mod receipt;
#[cfg(feature = "s3")]
pub mod s3;

#[derive(Debug, Clone, Copy, Eq, PartialEq, clap::ValueEnum)]
pub enum Phase {
    Stage,
    Activate,
    AbortBootstrap,
}

#[derive(Debug)]
pub struct Artifact {
    pub relative: String,
    pub path: PathBuf,
    pub size: u64,
    pub hashes: Digests,
}

#[derive(Debug)]
pub struct Request<'a> {
    pub bundle: &'a Bundle,
    pub target: &'a Target,
    pub baseline: Option<&'a SignedPair>,
    pub candidate: &'a SignedPair,
    pub artifacts: &'a [Artifact],
    pub receipt_key: &'a str,
}

pub fn reject_fixture_key(using_test_key: bool) -> Result<()> {
    if using_test_key {
        return Err(Error::new(
            "Publish",
            "Real hosted publishing cannot use --test-public-key. Configure the catalog key at build time.",
        ));
    }
    Ok(())
}

pub async fn publish(
    bundle: &Bundle,
    target: &Target,
    phase: Phase,
    reviewed: Option<&str>,
) -> Result<()> {
    if !matches!(target, Target::S3 { .. }) && phase == Phase::AbortBootstrap {
        return Err(Error::new(
            "Publish",
            "Only an S3 bootstrap can be aborted.",
        ));
    }
    if target.catalog_url() != &bundle.origin {
        return Err(Error::new(
            "Publish",
            "The target catalog URL differs from the candidate's publication URL.",
        ));
    }
    let source = trust::source(&bundle.origin, None)?
        .ok_or_else(|| Error::new("Trust", "Configure a catalog public key before publishing."))?;
    let baseline = bundle.baseline(&source)?;
    bundle.validate_transition(baseline.as_ref())?;
    let candidate = bundle.signed(&source)?;
    let signed_baseline = baseline
        .as_ref()
        .map(|pair| (pair.raw.as_slice(), pair.signature.as_slice()));
    let expected = review_digest(&candidate.raw, signed_baseline, target);
    if phase == Phase::Activate && reviewed != Some(expected.as_str()) {
        return Err(Error::new(
            "Publish",
            "Activation needs the exact reviewed digest. Run a target-aware diff.",
        ));
    }
    if phase != Phase::Activate && reviewed.is_some() {
        return Err(Error::new(
            "Publish",
            "Supply the review digest only for activation.",
        ));
    }
    if phase == Phase::AbortBootstrap && baseline.is_some() {
        return Err(Error::new(
            "Publish",
            "The selected bundle is not a bootstrap.",
        ));
    }
    let artifacts = collect_inventory(bundle)?;
    let key = receipt::key(&expected, target);
    let request = Request {
        bundle,
        target,
        baseline: baseline.as_ref(),
        candidate: &candidate,
        artifacts: &artifacts,
        receipt_key: &key,
    };
    let transfer = Transfer::new()?;
    match phase {
        Phase::Stage => {
            verify(bundle, Mode::Local, Some(&source), &transfer).await?;
            match target {
                Target::GitHub { .. } => github::stage(&request).await,
                #[cfg(feature = "s3")]
                Target::S3 { .. } => s3::stage(&request).await,
                #[cfg(not(feature = "s3"))]
                Target::S3 { .. } => Err(s3_disabled()),
            }?;
        }
        Phase::Activate => {
            verify(bundle, Mode::Hosted, Some(&source), &transfer).await?;
            match target {
                Target::GitHub { .. } => github::activate(&request).await,
                #[cfg(feature = "s3")]
                Target::S3 { .. } => s3::activate(&request).await,
                #[cfg(not(feature = "s3"))]
                Target::S3 { .. } => Err(s3_disabled()),
            }?;
            confirm_served_pair(&transfer, &bundle.origin, &candidate).await?;
            verify(bundle, Mode::Hosted, Some(&source), &transfer).await?;
            #[cfg(feature = "s3")]
            if matches!(target, Target::S3 { .. }) {
                s3::complete(&request).await?;
            }
        }
        Phase::AbortBootstrap => {
            #[cfg(feature = "s3")]
            s3::abort_bootstrap(&request).await?;
            #[cfg(not(feature = "s3"))]
            return Err(s3_disabled());
        }
    }
    Ok(())
}

#[cfg(not(feature = "s3"))]
fn s3_disabled() -> Error {
    Error::new(
        "Publish",
        "S3 support is unavailable. Build pack-cli with the s3 feature.",
    )
}

async fn confirm_served_pair(
    transfer: &Transfer,
    origin: &Url,
    candidate: &SignedPair,
) -> Result<()> {
    let signature_url = origin
        .join("catalog.json.minisig")
        .map_err(|_| Error::new("Publish", "Invalid catalog signature URL."))?;
    for _ in 0..2 {
        let body = transfer.object(origin, CATALOG_LIMIT).await;
        let signature = transfer.object(&signature_url, SIGNATURE_LIMIT).await;
        if body.is_ok_and(|body| body == candidate.raw)
            && signature.is_ok_and(|signature| signature == candidate.signature)
        {
            return Ok(());
        }
    }
    Err(Error::new(
        "Publish",
        "Public readback is pending. Deploy the candidate and retry activation.",
    ))
}

fn collect_inventory(bundle: &Bundle) -> Result<Vec<Artifact>> {
    let mut inventory = BTreeMap::new();
    let card = bundle.pack()?;
    let manifest = bundle.manifest()?;
    let metadata = |url: &str, digest: &str, limit: usize| -> Result<Artifact> {
        let path = public_path(&bundle.origin, url)
            .ok_or_else(|| Error::new("Publish", "Invalid immutable publication path."))?;
        let bytes = bundle.workspace.read(&path, limit)?;
        let hash = crate::bundle::sha256(&bytes);
        if hash != digest {
            return Err(Error::new(
                "Publish",
                "A declared publication object has a different digest.",
            ));
        }
        Ok(Artifact {
            relative: path.trim_start_matches("public/").to_owned(),
            path: bundle.workspace.path(&path)?,
            size: bytes.len() as u64,
            hashes: Digests {
                sha1: None,
                sha256: Some(hash),
                sha512: None,
            },
        })
    };
    let entry = metadata(
        &card.manifest.url,
        &card.manifest.sha256,
        crate::bundle::MANIFEST_LIMIT,
    )?;
    inventory.insert(entry.relative.clone(), entry);
    if let Some(cover) = &card.image {
        let entry = metadata(&cover.url, &cover.sha256, crate::bundle::COVER_LIMIT)?;
        inventory.insert(entry.relative.clone(), entry);
    }
    let files = manifest.files.iter().chain(
        manifest
            .overrides
            .iter()
            .flat_map(|overrides| &overrides.files),
    );
    for ManagedFile {
        downloads,
        hashes,
        size,
        ..
    } in files
    {
        add_payloads(
            bundle,
            &mut inventory,
            downloads.as_deref().unwrap_or_default(),
            hashes.as_ref(),
            *size,
        )?;
    }
    if let Some(overrides) = &manifest.overrides {
        for archive in &overrides.archives {
            add_payloads(
                bundle,
                &mut inventory,
                &archive.downloads,
                archive.hashes.as_ref(),
                archive.size,
            )?;
        }
    }
    Ok(inventory.into_values().collect())
}

fn add_payloads(
    bundle: &Bundle,
    inventory: &mut BTreeMap<String, Artifact>,
    urls: &[String],
    hashes: Option<&FileHashes>,
    size: u64,
) -> Result<()> {
    let Some(FileHashes::Digests(hashes)) = hashes else {
        return Err(Error::new(
            "Publish",
            "A declared payload is missing its integrity information.",
        ));
    };
    let Some(digest) = &hashes.sha512 else {
        return Ok(());
    };
    if !bundle.info.staged_payloads.contains(digest) {
        return Ok(());
    }
    let relative = format!("payloads/{digest}");
    let expected = bundle
        .origin
        .join(&relative)
        .map_err(|_| Error::new("Publish", "Invalid payload URL binding."))?;
    if urls.iter().any(|url| url == expected.as_str()) {
        let artifact = Artifact {
            path: bundle.workspace.path(&format!("public/{relative}"))?,
            relative: relative.clone(),
            size,
            hashes: Digests {
                sha1: hashes.sha1.clone(),
                sha256: hashes.sha256.clone(),
                sha512: hashes.sha512.clone(),
            },
        };
        if let Some(previous) = inventory.get(&relative)
            && (previous.size != size
                || !crate::verify::matches_digests(&previous.hashes, &artifact.hashes)
                || !crate::verify::matches_digests(&artifact.hashes, &previous.hashes))
        {
            return Err(Error::new(
                "Publish",
                "Inconsistent integrity information for a staged payload.",
            ));
        }
        inventory.insert(relative, artifact);
    }
    Ok(())
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use launcher_core::catalog::decode_catalog;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    #[tokio::test]
    async fn activation_stays_pending_until_the_exact_served_pair_matches() {
        let origin = Url::parse("https://catalog.launcher.raffale.fr/catalog.json").unwrap();
        let raw = br#"{"schemaVersion":1,"revision":2,"packs":[]}"#.to_vec();
        let candidate = SignedPair {
            catalog: decode_catalog(&raw, &origin).unwrap(),
            raw,
            signature: b"candidate signature verified at the trust boundary".to_vec(),
        };
        let server = MockServer::start().await;
        let transport = Transfer::for_fixture(Url::parse(&server.uri()).unwrap()).unwrap();
        Mock::given(method("GET"))
            .and(path("/catalog.json"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(candidate.raw.clone()))
            .mount(&server)
            .await;
        let old_signature = Mock::given(method("GET"))
            .and(path("/catalog.json.minisig"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"old signature"))
            .mount_as_scoped(&server)
            .await;

        let error = confirm_served_pair(&transport, &origin, &candidate)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("Public readback is pending"));
        drop(old_signature);
        Mock::given(method("GET"))
            .and(path("/catalog.json.minisig"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(candidate.signature.clone()))
            .mount(&server)
            .await;
        confirm_served_pair(&transport, &origin, &candidate)
            .await
            .unwrap();
    }
}
