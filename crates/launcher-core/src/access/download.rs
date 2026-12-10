//! Pinned, resumable downloads to account-scoped, verified cache files.

use std::{fmt, path::PathBuf, time::Duration};

use access_contract::{DeliveryGrant, ProtectedFile, ReleaseBinding};
use reqwest::{Client, StatusCode, header};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;
use url::Url;

use super::{
    AccessScope, DecisionBody, DecisionRequest,
    catalog::{CatalogAccess, VerifiedRestrictedPack, VerifiedSupplement},
    endpoints,
};
use crate::{
    error::{AccessError, ErrorCode},
    install::{
        archive::RelativePath,
        download::Downloader,
        model::{Digest, HashAlgorithm},
        storage::Storage,
    },
};

static TRANSFER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;

pub struct ProtectedDownloader {
    origin: Url,
    client: Client,
}

impl fmt::Debug for ProtectedDownloader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectedDownloader")
            .finish_non_exhaustive()
    }
}

pub struct StagedProtectedFile {
    pub(crate) path: PathBuf,
    pub(crate) decision: DecisionRequest,
    pub(crate) binding_digest: String,
}

impl fmt::Debug for StagedProtectedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StagedProtectedFile")
            .finish_non_exhaustive()
    }
}

impl ProtectedDownloader {
    pub fn new(origin: &str) -> Result<Self, AccessError> {
        Self::build(origin, false)
    }

    pub fn local_fixture(origin: &str) -> Result<Self, AccessError> {
        Self::build(origin, true)
    }

    fn build(configured: &str, fixture: bool) -> Result<Self, AccessError> {
        let origin = endpoints::origin(configured, fixture)?;
        let client = Client::builder()
            .https_only(!fixture)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| AccessError::ServiceUnavailable)?;
        Ok(Self { origin, client })
    }

    pub(crate) async fn stage(
        &self,
        access: &CatalogAccess,
        release: &VerifiedRestrictedPack,
        storage: &Storage,
        file: &ProtectedFile,
        cancel: &CancellationToken,
    ) -> Result<StagedProtectedFile, AccessError> {
        self.stage_file(
            access,
            (
                &release.selector.scope,
                &release.signed.binding,
                &release.decision,
            ),
            storage,
            file,
            cancel,
        )
        .await
    }

    pub(crate) async fn stage_supplement(
        &self,
        access: &CatalogAccess,
        supplement: &VerifiedSupplement,
        storage: &Storage,
        file: &ProtectedFile,
        cancel: &CancellationToken,
    ) -> Result<StagedProtectedFile, AccessError> {
        if !supplement.manifest().files.contains(file) {
            return Err(AccessError::ResourceUnavailable);
        }
        self.stage_file(
            access,
            (
                supplement.scope(),
                supplement.binding(),
                &supplement.decision,
            ),
            storage,
            file,
            cancel,
        )
        .await
    }

    async fn stage_file(
        &self,
        access: &CatalogAccess,
        (scope, binding, decision): (&AccessScope, &ReleaseBinding, &DecisionRequest),
        storage: &Storage,
        file: &ProtectedFile,
        cancel: &CancellationToken,
    ) -> Result<StagedProtectedFile, AccessError> {
        if file.size > MAX_FILE_BYTES {
            return Err(ErrorCode::InstallMetadataInvalid.into());
        }
        access
            .service
            .in_scope(scope, cancel, async {
                let _guard = TRANSFER.lock().await;
                let digest = binding
                    .binding_digest()
                    .map_err(|_| AccessError::ServiceUnavailable)?;
                let DecisionBody {
                    request,
                    revisions,
                    value,
                } = access
                    .service
                    .request_delivery(scope, decision, digest.clone(), file.id.clone(), cancel)
                    .await?;
                let grant = self.grant_url(&value, &file.sha512);
                access
                    .service
                    .with_decisions(scope, |decisions| {
                        if grant.is_err() {
                            decisions.invalidate(&request)?;
                            return Err(AccessError::OriginInvalid);
                        }
                        decisions.accept(&request, revisions)
                    })
                    .await??;
                let (url, identity) = grant?;
                let record = format!("restricted-cache/{}/{}", scope.owner(), file.sha512);
                let cache = cache_path(storage, &record)?;
                let part = cache_path(storage, &format!("{record}.{identity}.part"))?;
                let hashes = [Digest::new(HashAlgorithm::Sha512, &file.sha512)
                    .map_err(|_| AccessError::ServiceUnavailable)?];
                let present = Downloader::verify_payload(&cache, file.size, &hashes, cancel)
                    .await
                    .map_err(|_| disk_error())?;
                if !present {
                    if !Downloader::verify_payload(&part, file.size, &hashes, cancel)
                        .await
                        .map_err(|_| disk_error())?
                    {
                        if access.service.clock.unix_seconds() >= value.expires_at {
                            return Err(AccessError::ServiceUnavailable);
                        }
                        tokio::select! {
                            biased;
                            () = decision.retired.cancelled() => return Err(AccessError::ViewChanged),
                            () = request.retired.cancelled() => return Err(AccessError::ViewChanged),
                            result = self.transfer(&url, &part, file.size) => result?,
                        }
                    }
                    if !Downloader::verify_payload(&part, file.size, &hashes, cancel)
                        .await
                        .map_err(|_| disk_error())?
                    {
                        let _ = tokio::fs::remove_file(&part).await;
                        return Err(AccessError::ServiceUnavailable);
                    }
                }
                access
                    .service
                    .with_decisions(scope, |decisions| {
                        if !decisions.is_current(decision) || !decisions.is_current(&request) {
                            return Err(AccessError::ViewChanged);
                        }
                        if !present {
                            std::fs::rename(&part, &cache).map_err(|_| disk_error())?;
                        }
                        Ok(StagedProtectedFile {
                            path: cache,
                            decision: request,
                            binding_digest: digest,
                        })
                    })
                    .await?
            })
            .await
    }

    fn grant_url(&self, grant: &DeliveryGrant, sha512: &str) -> Result<(Url, String), AccessError> {
        let url = Url::parse(&grant.url).map_err(|_| AccessError::OriginInvalid)?;
        if url.origin() != self.origin.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || !url.path().ends_with(&format!("/objects/{sha512}"))
        {
            return Err(AccessError::OriginInvalid);
        }
        let mut version_ids = url
            .query_pairs()
            .filter_map(|(key, version)| (key == "versionId").then_some(version));
        let version = version_ids
            .next()
            .filter(|value| !value.is_empty() && value != "null")
            .ok_or(AccessError::OriginInvalid)?;
        if version_ids.next().is_some() {
            return Err(AccessError::OriginInvalid);
        }
        // Signatures and grant expiry change on renewal. The pinned object version does not.
        let identity = crate::modpacks::release::digest(
            format!(
                "{}
{}
{version}",
                url.origin().ascii_serialization(),
                url.path()
            )
            .as_bytes(),
        );
        Ok((url, identity))
    }

    async fn transfer(
        &self,
        url: &Url,
        part: &std::path::Path,
        size: u64,
    ) -> Result<(), AccessError> {
        let mut offset = match tokio::fs::metadata(part).await {
            Ok(file) if file.len() < size => file.len(),
            Ok(_) => {
                tokio::fs::remove_file(part)
                    .await
                    .map_err(|_| disk_error())?;
                0
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            Err(_) => return Err(disk_error()),
        };
        let mut request = self.client.get(url.clone());
        if offset > 0 {
            request = request.header(header::RANGE, format!("bytes={offset}-"));
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| AccessError::ServiceUnavailable)?;
        if response.status() == StatusCode::OK {
            offset = 0;
        } else if offset == 0
            || response.status() != StatusCode::PARTIAL_CONTENT
            || response
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                != Some(format!("bytes {offset}-{}/{size}", size - 1).as_str())
        {
            return Err(AccessError::ServiceUnavailable);
        }
        let mut output = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(offset == 0)
            .append(offset > 0)
            .open(part)
            .await
            .map_err(|_| disk_error())?;
        let mut remaining = size - offset;
        while let Some(bytes) = response
            .chunk()
            .await
            .map_err(|_| AccessError::ServiceUnavailable)?
        {
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or(AccessError::ServiceUnavailable)?;
            output.write_all(&bytes).await.map_err(|_| disk_error())?;
        }
        if remaining != 0 {
            return Err(AccessError::ServiceUnavailable);
        }
        output.sync_all().await.map_err(|_| disk_error())
    }
}

fn cache_path(storage: &Storage, relative: &str) -> Result<PathBuf, AccessError> {
    let path = RelativePath::new(relative).map_err(|_| disk_error())?;
    storage.prepare(&path).map_err(|_| disk_error())
}

fn disk_error() -> AccessError {
    ErrorCode::InstallDataUnavailable.into()
}

#[cfg(test)]
mod tests {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, path},
    };

    use super::*;

    #[test]
    fn renewal_reuses_only_the_same_immutable_object_version() {
        let downloader = ProtectedDownloader::new("https://private.example.invalid").unwrap();
        let digest = "a".repeat(128);
        let grant = |query| DeliveryGrant {
            file_id: "fixture".into(),
            url: format!("https://private.example.invalid/objects/{digest}?{query}"),
            expires_at: 1,
        };
        let identity = |query| {
            downloader
                .grant_url(&grant(query), &digest)
                .map(|(_, id)| id)
        };
        assert_eq!(
            identity("versionId=first&signature=one").unwrap(),
            identity("signature=two&versionId=first").unwrap()
        );
        assert_ne!(
            identity("versionId=first").unwrap(),
            identity("versionId=second").unwrap()
        );
        assert!(identity("signature=only").is_err());
        assert!(identity("versionId=first&versionId=second").is_err());
        assert!(
            downloader
                .grant_url(&grant("versionId=first"), &"b".repeat(128))
                .is_err()
        );
    }

    #[tokio::test]
    async fn resumes_the_expected_range_and_rejects_an_unexpected_range() {
        let remote = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let part = directory.path().join("download.part");
        let downloader = ProtectedDownloader::local_fixture(&remote.uri()).unwrap();
        let bad = Mock::given(path("/object"))
            .and(header("range", "bytes=3-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 2-5/6")
                    .set_body_bytes(b"def"),
            )
            .expect(1)
            .mount_as_scoped(&remote)
            .await;
        let url = Url::parse(&format!("{}/object?grant=fixture", remote.uri())).unwrap();
        tokio::fs::write(&part, b"abc").await.unwrap();
        assert_eq!(
            downloader.transfer(&url, &part, 6).await,
            Err(AccessError::ServiceUnavailable)
        );
        assert_eq!(tokio::fs::read(&part).await.unwrap(), b"abc");
        drop(bad);

        Mock::given(path("/object"))
            .and(header("range", "bytes=3-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 3-5/6")
                    .set_body_bytes(b"def"),
            )
            .expect(1)
            .mount(&remote)
            .await;
        downloader.transfer(&url, &part, 6).await.unwrap();
        assert_eq!(tokio::fs::read(&part).await.unwrap(), b"abcdef");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}
