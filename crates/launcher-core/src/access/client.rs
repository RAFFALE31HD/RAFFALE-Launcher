//! Bounded transport pinned to the configured access API origin.

use std::{fmt, time::Duration};

use access_contract::{
    BINDING_DIGEST, DecisionRevisions, DeliveryGrant, DeliveryRequest, MEMBERSHIP_REVISION,
    PUBLICATION_REVISION, ReleaseBinding, Session, SessionRequest,
};
use reqwest::{
    Client, Response, StatusCode,
    header::{AUTHORIZATION, HeaderMap, HeaderValue},
};
use secrecy::{ExposeSecret, SecretString};
use url::Url;

use super::endpoints;
use crate::error::AccessError;

// The HTTP contract requires bounds. Proof messages only contain identifiers and a bearer.
const PROOF_BODY_LIMIT: usize = 4 * 1024;
const CATALOG_BODY_LIMIT: usize = 1024 * 1024;
const COVER_BODY_LIMIT: usize = 2 * 1024 * 1024;
// Allow JSON escaping of the access-contract document and signature limits plus their envelope.
const PACK_BODY_LIMIT: usize = 6 * (8 * 1024 * 1024 + 4 * 1024) + 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub struct AccessClient {
    origin: Url,
    http: Client,
    pub(super) fixture: bool,
}

impl fmt::Debug for AccessClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessClient").finish_non_exhaustive()
    }
}

impl AccessClient {
    pub fn new(origin: &str) -> Result<Self, AccessError> {
        let approved = endpoints::RELEASE_ORIGIN.ok_or(AccessError::OriginInvalid)?;
        if endpoints::origin(origin, false)? != endpoints::origin(approved, false)? {
            return Err(AccessError::OriginInvalid);
        }
        Self::build(approved, false)
    }

    pub fn configured() -> Result<Self, AccessError> {
        Self::build(
            endpoints::RELEASE_ORIGIN.ok_or(AccessError::OriginInvalid)?,
            false,
        )
    }

    /// Explicit HTTP injection for tests running on a loopback mock server.
    pub fn local_fixture(origin: &str) -> Result<Self, AccessError> {
        Self::build(origin, true)
    }

    fn build(configured: &str, local_fixture: bool) -> Result<Self, AccessError> {
        let origin = endpoints::origin(configured, local_fixture)?;
        let http = Client::builder()
            .https_only(!local_fixture)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| AccessError::ServiceUnavailable)?;
        Ok(Self {
            origin,
            http,
            fixture: local_fixture,
        })
    }

    pub(super) async fn exchange(
        &self,
        minecraft: &SecretString,
        request: &SessionRequest,
    ) -> Result<Session, AccessError> {
        let body = serde_json::to_vec(request).map_err(|_| AccessError::ProofInvalid)?;
        if body.len() > PROOF_BODY_LIMIT {
            return Err(AccessError::ProofInvalid);
        }
        let response = self
            .http
            .post(self.url(endpoints::SESSION))
            .header(
                AUTHORIZATION,
                authorization(minecraft).map_err(|_| AccessError::ProofInvalid)?,
            )
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| AccessError::ServiceUnavailable)?;
        if response.status() != StatusCode::OK {
            return Err(safe_status(response.status(), true));
        }
        let body = bounded_body(response, PROOF_BODY_LIMIT).await?;
        serde_json::from_slice(&body).map_err(|_| AccessError::ServiceUnavailable)
    }

    pub(super) async fn catalog(
        &self,
        bearer: &SecretString,
    ) -> Result<CatalogResponse, AccessError> {
        let response = self
            .get_protected(endpoints::CATALOG, "application/json", bearer)
            .await?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(CatalogResponse::Empty),
            StatusCode::OK => {
                let metadata = DecisionMetadata::parse(response.headers());
                let body = bounded_body(response, CATALOG_BODY_LIMIT).await?;
                if serde_json::from_slice::<[serde_json::Value; 0]>(&body).is_ok() {
                    return Ok(CatalogResponse::Empty);
                }
                let decision = metadata?.ok_or(AccessError::ServiceUnavailable)?;
                decision.validate(None)?;
                Ok(CatalogResponse::Document { decision, body })
            }
            status => Err(safe_status(status, false)),
        }
    }

    pub(super) async fn bound(
        &self,
        bearer: &SecretString,
        binding: &ReleaseBinding,
        binding_digest: &str,
        route: BoundRoute,
    ) -> Result<(DecisionRevisions, Vec<u8>), AccessError> {
        let (suffix, accept, limit) = match route {
            BoundRoute::Pack | BoundRoute::Installed => ("", "application/json", PACK_BODY_LIMIT),
            BoundRoute::Cover => ("/cover", "application/octet-stream", COVER_BODY_LIMIT),
        };
        let path = endpoints::pack(&binding.pack_id, &binding.version, suffix);
        let mut request = self.protected_get(&path, accept, bearer)?;
        if matches!(route, BoundRoute::Pack | BoundRoute::Installed) {
            request = request.header(
                "raffale-installed-manifest-digest",
                &binding.signed_manifest_digest,
            );
        }
        let response = request
            .send()
            .await
            .map_err(|_| AccessError::ServiceUnavailable)?;
        if response.status() != StatusCode::OK {
            return Err(safe_status(response.status(), false));
        }
        let revisions = DecisionMetadata::parse(response.headers())?
            .ok_or(AccessError::ServiceUnavailable)?
            .validate(Some(binding_digest))?;
        if revisions.publication < binding.origin_publication_revision {
            return Err(AccessError::ServiceUnavailable);
        }
        let body = bounded_body(response, limit).await?;
        Ok((revisions, body))
    }

    pub(super) async fn supplement(
        &self,
        bearer: &SecretString,
        pack_id: &str,
        version: &str,
        public_digest: &str,
    ) -> Result<Option<(DecisionMetadata, Vec<u8>)>, AccessError> {
        let path = endpoints::pack(pack_id, version, "/supplement");
        let response = self
            .protected_get(&path, "application/json", bearer)?
            .header("raffale-public-manifest-digest", public_digest)
            .send()
            .await
            .map_err(|_| AccessError::ServiceUnavailable)?;
        match response.status() {
            StatusCode::NO_CONTENT => {
                if DecisionMetadata::parse(response.headers())?.is_some() {
                    return Err(AccessError::ServiceUnavailable);
                }
                Ok(None)
            }
            StatusCode::OK => {
                let metadata = DecisionMetadata::parse(response.headers())?
                    .ok_or(AccessError::ServiceUnavailable)?;
                let bytes = bounded_body(response, PACK_BODY_LIMIT).await?;
                Ok(Some((metadata, bytes)))
            }
            code => Err(safe_status(code, false)),
        }
    }

    async fn get_protected(
        &self,
        path: &str,
        accept: &str,
        bearer: &SecretString,
    ) -> Result<Response, AccessError> {
        self.protected_get(path, accept, bearer)?
            .send()
            .await
            .map_err(|_| AccessError::ServiceUnavailable)
    }

    fn protected_get(
        &self,
        path: &str,
        accept: &str,
        bearer: &SecretString,
    ) -> Result<reqwest::RequestBuilder, AccessError> {
        Ok(self
            .http
            .get(self.url(path))
            .header(AUTHORIZATION, authorization(bearer)?)
            .header(reqwest::header::ACCEPT, accept))
    }

    pub(super) async fn delivery(
        &self,
        bearer: &SecretString,
        request: &DeliveryRequest,
    ) -> Result<(DecisionRevisions, DeliveryGrant), AccessError> {
        let response = self
            .http
            .post(self.url(endpoints::DELIVERY))
            .header(AUTHORIZATION, authorization(bearer)?)
            .json(request)
            .send()
            .await
            .map_err(|_| AccessError::ServiceUnavailable)?;
        if response.status() != StatusCode::OK {
            return Err(safe_status(response.status(), false));
        }
        let revisions = DecisionMetadata::parse(response.headers())?
            .ok_or(AccessError::ServiceUnavailable)?
            .validate(Some(&request.binding_digest))?;
        let body = bounded_body(response, PROOF_BODY_LIMIT).await?;
        let value = serde_json::from_slice::<DeliveryGrant>(&body)
            .map_err(|_| AccessError::ServiceUnavailable)?;
        if value.file_id != request.file_id {
            return Err(AccessError::ServiceUnavailable);
        }
        Ok((revisions, value))
    }

    fn url(&self, path: &str) -> Url {
        let mut url = self.origin.clone();
        url.set_path(path);
        url
    }
}

/// Metadata from the active authorization snapshot, separate from an immutable binding's revision.
#[derive(Clone)]
pub struct DecisionMetadata {
    revisions: DecisionRevisions,
    binding: Option<String>,
}

impl fmt::Debug for DecisionMetadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionMetadata").finish_non_exhaustive()
    }
}

impl DecisionMetadata {
    pub fn parse(headers: &HeaderMap) -> Result<Option<Self>, AccessError> {
        let membership = single_header(headers, MEMBERSHIP_REVISION)?;
        let publication = single_header(headers, PUBLICATION_REVISION)?;
        let binding = single_header(headers, BINDING_DIGEST)?;
        match (membership, publication, binding) {
            (None, None, None) => Ok(None),
            (Some(membership), Some(publication), binding) => {
                if binding.is_some_and(|value| !valid_digest(value)) {
                    return Err(AccessError::ServiceUnavailable);
                }
                Ok(Some(Self {
                    revisions: DecisionRevisions {
                        membership: parse_revision(membership)?,
                        publication: parse_revision(publication)?,
                    },
                    binding: binding.map(str::to_owned),
                }))
            }
            _ => Err(AccessError::ServiceUnavailable),
        }
    }

    /// Call with the digest trusted for the exact requested target, or None for a catalog.
    pub fn validate(
        &self,
        expected_binding: Option<&str>,
    ) -> Result<DecisionRevisions, AccessError> {
        if self.binding.as_deref() == expected_binding {
            Ok(self.revisions)
        } else {
            Err(AccessError::ServiceUnavailable)
        }
    }
}

fn single_header<'a>(
    headers: &'a HeaderMap,
    name: &'static str,
) -> Result<Option<&'a str>, AccessError> {
    let values = headers.get_all(name);
    let mut values = values.iter();
    let value = values.next();
    if values.next().is_some() {
        return Err(AccessError::ServiceUnavailable);
    }
    value
        .map(HeaderValue::to_str)
        .transpose()
        .map_err(|_| AccessError::ServiceUnavailable)
}

fn parse_revision(value: &str) -> Result<u64, AccessError> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AccessError::ServiceUnavailable);
    }
    value.parse().map_err(|_| AccessError::ServiceUnavailable)
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn authorization(bearer: &SecretString) -> Result<HeaderValue, AccessError> {
    let bearer = bearer.expose_secret();
    // RFC 6750 b64token syntax avoids accepting an empty or ambiguous credential.
    let token = bearer.trim_end_matches('=');
    if token.is_empty()
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
    {
        return Err(AccessError::ServiceUnavailable);
    }
    let mut value = HeaderValue::from_str(&format!("Bearer {bearer}"))
        .map_err(|_| AccessError::ServiceUnavailable)?;
    value.set_sensitive(true);
    Ok(value)
}

async fn bounded_body(mut response: Response, limit: usize) -> Result<Vec<u8>, AccessError> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(AccessError::ServiceUnavailable);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AccessError::ServiceUnavailable)?
    {
        if chunk.len() > limit - body.len() {
            return Err(AccessError::ServiceUnavailable);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn safe_status(status: StatusCode, proof_route: bool) -> AccessError {
    match status {
        StatusCode::UNAUTHORIZED if proof_route => AccessError::ProofInvalid,
        StatusCode::UNAUTHORIZED => AccessError::SessionRequired,
        StatusCode::NOT_FOUND if !proof_route => AccessError::ResourceUnavailable,
        StatusCode::CONFLICT if !proof_route => AccessError::ViewChanged,
        StatusCode::TOO_MANY_REQUESTS => AccessError::RateLimited,
        _ => AccessError::ServiceUnavailable,
    }
}

pub(super) enum CatalogResponse {
    Empty,
    Document {
        decision: DecisionMetadata,
        body: Vec<u8>,
    },
}

#[derive(Clone, Copy)]
pub(super) enum BoundRoute {
    Pack,
    Cover,
    Installed,
}
