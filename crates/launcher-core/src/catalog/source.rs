use std::{sync::Arc, time::Duration};

use minisign_verify::{PublicKey, Signature};
use reqwest::{Client, StatusCode, header};
use tokio::sync::Semaphore;
use url::Url;

use super::{
    endpoints::{CATALOG_URL, clean_https, valid_catalog_url},
    manifest::{MANIFEST_LIMIT, Manifest, decode_manifest},
    publication::{Catalog, PackEntry, decode_catalog},
};
use crate::error::{CatalogIssue, ErrorCode};
pub(super) use crate::modpacks::release::{Publication, digest};

const CATALOG_LIMIT: usize = 1024 * 1024;
const SIGNATURE_LIMIT: usize = 4 * 1024;

#[derive(Clone)]
pub struct CatalogSource {
    url: Url,
    key: Arc<PublicKey>,
    pub(super) key_fingerprint: String,
    client: Client,
    slots: Arc<Semaphore>,
    fixture: Option<Url>,
}

impl std::fmt::Debug for CatalogSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CatalogSource")
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub(super) enum Refresh {
    Unchanged,
    Published(Publication),
}

impl CatalogSource {
    // JSON string escapes can expand each byte to six bytes. The remaining space
    // covers the bounded release identifiers and JSON field names.
    pub(crate) const RELEASE_EVIDENCE_LIMIT: usize =
        6 * (CATALOG_LIMIT + SIGNATURE_LIMIT + MANIFEST_LIMIT) + 1024;

    pub(crate) fn trust_fingerprint(&self) -> &str {
        &self.key_fingerprint
    }

    pub(crate) fn verify_manifest(bytes: &[u8], sha256: &str) -> Result<Manifest, CatalogIssue> {
        if bytes.len() > MANIFEST_LIMIT {
            return Err(ErrorCode::ManifestInvalid.into());
        }
        if digest(bytes) != sha256 {
            return Err(ErrorCode::ManifestHashMismatch.into());
        }
        decode_manifest(bytes)
    }

    pub(crate) fn check_manifest_binding(
        manifest: &Manifest,
        entry: &PackEntry,
    ) -> Result<(), CatalogIssue> {
        if manifest.matches(entry) {
            Ok(())
        } else {
            Err(ErrorCode::ManifestIdentityMismatch.into())
        }
    }

    pub fn production() -> Result<Self, ErrorCode> {
        let public_key = option_env!("RAFFALE_CATALOG_PUBLIC_KEY")
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .ok_or(ErrorCode::CatalogNotConfigured)?;
        let url = option_env!("RAFFALE_CATALOG_URL")
            .filter(|url| !url.is_empty())
            .unwrap_or(CATALOG_URL);
        #[cfg(debug_assertions)]
        if let Ok(address) = std::env::var("RAFFALE_CATALOG_URL") {
            let fixture = Url::parse(&address).map_err(|_| ErrorCode::CatalogNotConfigured)?;
            if fixture.path() != "/catalog.json" {
                return Err(ErrorCode::CatalogNotConfigured);
            }
            return Self::fixture(
                url,
                public_key,
                fixture
                    .join("/")
                    .map_err(|_| ErrorCode::CatalogNotConfigured)?,
            );
        }
        Self::new(url, public_key)
    }

    pub fn new(url: &str, public_key: &str) -> Result<Self, ErrorCode> {
        let error = ErrorCode::CatalogNotConfigured;
        let url = Url::parse(url).map_err(|_| error)?;
        if !valid_catalog_url(&url) {
            return Err(error);
        }
        let public_key = public_key.trim();
        let key = PublicKey::from_base64(public_key).map_err(|_| error)?;
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .no_proxy()
            .build()
            .map_err(|_| error)?;
        Ok(Self {
            url,
            key: Arc::new(key),
            key_fingerprint: digest(public_key.as_bytes()),
            client,
            slots: Arc::new(Semaphore::new(4)),
            fixture: None,
        })
    }

    /// Use a loopback transport while continuing to validate logical publication URLs.
    pub fn fixture(url: &str, key: &str, origin: Url) -> Result<Self, ErrorCode> {
        if origin.scheme() != "http"
            || origin.host_str() != Some("127.0.0.1")
            || origin.path() != "/"
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.query().is_some()
            || origin.fragment().is_some()
        {
            return Err(ErrorCode::CatalogNotConfigured);
        }
        let mut source = Self::new(url, key)?;
        source.fixture = Some(origin);
        Ok(source)
    }

    pub fn url(&self) -> &Url {
        &self.url
    }

    pub fn verify_catalog(&self, body: &[u8], signature: &[u8]) -> Result<Catalog, CatalogIssue> {
        let error = ErrorCode::CatalogSignatureInvalid;
        if body.len() > CATALOG_LIMIT || signature.len() > SIGNATURE_LIMIT {
            return Err(error.into());
        }
        let signature = std::str::from_utf8(signature).map_err(|_| error)?;
        let signature = Signature::decode(signature).map_err(|_| error)?;
        self.key
            .verify(body, &signature, false)
            .map_err(|_| error)?;
        decode_catalog(body, &self.url)
    }

    pub(super) async fn refresh(&self, etag: Option<&str>) -> Result<Refresh, CatalogIssue> {
        match self.fetch_pair(etag).await {
            Err(issue)
                if matches!(
                    issue.code,
                    ErrorCode::CatalogUnreachable
                        | ErrorCode::CatalogSignatureInvalid
                        | ErrorCode::CatalogRevisionConflict
                ) =>
            {
                tokio::time::sleep(Duration::from_millis(200)).await;
                self.fetch_pair(None).await
            }
            outcome => outcome,
        }
    }

    async fn fetch_pair(&self, etag: Option<&str>) -> Result<Refresh, CatalogIssue> {
        let unavailable = ErrorCode::CatalogUnreachable;
        let mut request = self
            .request(&self.url, unavailable)?
            .header(header::CACHE_CONTROL, "no-cache");
        if let Some(value) = etag.and_then(wire_tag) {
            request = request.header(header::IF_NONE_MATCH, value);
        }
        let permit = self.slots.acquire().await.map_err(|_| unavailable)?;
        let response = request.send().await.map_err(|_| unavailable)?;
        let response_etag = response_tag(response.headers());
        if response.status() == StatusCode::NOT_MODIFIED {
            let matches = etag
                .and_then(opaque_tag)
                .is_some_and(|saved| match &response_etag {
                    Ok(None) => true,
                    Ok(Some(tag)) => opaque_tag(tag) == Some(saved),
                    Err(()) => false,
                });
            return if matches {
                Ok(Refresh::Unchanged)
            } else {
                Err(ErrorCode::CatalogRevisionConflict.into())
            };
        }
        if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Err(ErrorCode::InstallTargetUnavailable.into());
        }
        if response.status() != StatusCode::OK {
            return Err(unavailable.into());
        }
        let tag = response_etag.ok().flatten();
        let body = read_bounded(
            response,
            CATALOG_LIMIT,
            ErrorCode::CatalogInvalid,
            unavailable,
        )
        .await?;
        drop(permit);

        let signature_url = self
            .url
            .join("catalog.json.minisig")
            .map_err(|_| ErrorCode::CatalogInvalid)?;
        let signature = self
            .download(
                &signature_url,
                SIGNATURE_LIMIT,
                ErrorCode::CatalogSignatureInvalid,
            )
            .await?;
        let catalog = self.verify_catalog(&body, &signature)?;
        Ok(Refresh::Published(Publication {
            catalog,
            body: String::from_utf8(body).map_err(|_| ErrorCode::CatalogInvalid)?,
            signature: String::from_utf8(signature)
                .map_err(|_| ErrorCode::CatalogSignatureInvalid)?,
            etag: tag,
        }))
    }

    pub(super) async fn download(
        &self,
        url: &Url,
        limit: usize,
        failure: ErrorCode,
    ) -> Result<Vec<u8>, ErrorCode> {
        let _permit = self.slots.acquire().await.map_err(|_| failure)?;
        let mut request = self.request(url, failure)?;
        if failure == ErrorCode::CatalogSignatureInvalid {
            request = request.header(header::CACHE_CONTROL, "no-cache");
        }
        let response = request.send().await.map_err(|_| failure)?;
        if response.status() != StatusCode::OK {
            return Err(failure);
        }
        read_bounded(response, limit, failure, failure).await
    }

    fn request(&self, url: &Url, failure: ErrorCode) -> Result<reqwest::RequestBuilder, ErrorCode> {
        if !clean_https(url) || url.origin() != self.url.origin() || url.query().is_some() {
            return Err(failure);
        }
        let target = if let Some(fixture) = &self.fixture {
            let mut target = fixture.clone();
            target.set_path(url.path());
            target
        } else {
            url.clone()
        };
        Ok(self.client.get(target))
    }
}

// Encode each field octet as the matching scalar in the JSON cache to preserve opaque tags.
fn response_tag(headers: &header::HeaderMap) -> Result<Option<String>, ()> {
    let values = headers.get_all(header::ETAG);
    let mut values = values.iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    let tag: String = value.as_bytes().iter().copied().map(char::from).collect();
    if values.next().is_some() || opaque_tag(&tag).is_none() {
        return Err(());
    }
    Ok(Some(tag))
}

fn wire_tag(value: &str) -> Option<header::HeaderValue> {
    opaque_tag(value)?;
    let bytes = value
        .chars()
        .map(u8::try_from)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    header::HeaderValue::from_bytes(&bytes).ok()
}

pub(super) fn opaque_tag(value: &str) -> Option<&str> {
    let tag = value.strip_prefix("W/").unwrap_or(value);
    let inner = tag.strip_prefix('"')?.strip_suffix('"')?;
    inner
        .chars()
        .all(|character| matches!(character, '!' | '#'..='~' | '\u{80}'..='\u{ff}'))
        .then_some(inner)
}

async fn read_bounded(
    mut response: reqwest::Response,
    limit: usize,
    excess: ErrorCode,
    transport: ErrorCode,
) -> Result<Vec<u8>, ErrorCode> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(excess);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| transport)? {
        if chunk.len() > limit - bytes.len() {
            return Err(excess);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{header, opaque_tag, response_tag, wire_tag};

    #[test]
    fn preserves_opaque_octets_and_rejects_multiple_returned_tags() {
        let mut headers = header::HeaderMap::new();
        let raw = b"W/\"v\xff\"";
        headers.insert(header::ETAG, header::HeaderValue::from_bytes(raw).unwrap());
        let tag = response_tag(&headers).unwrap().unwrap();
        assert_eq!(wire_tag(&tag).unwrap().as_bytes(), raw);
        assert_eq!(opaque_tag(&tag), opaque_tag("\"vÿ\""));
        headers.append(header::ETAG, header::HeaderValue::from_static("\"other\""));
        assert!(response_tag(&headers).is_err());
    }
}
