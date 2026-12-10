use std::{fmt, future::Future, time::Duration};

use access_contract::{
    DecisionRevisions, DeliveryRequest, IndexedVariant, PrivateIndex, ReleaseBinding, SignedCard,
    SignedVariant, TargetKind, digest, valid_pack_id, valid_version,
};
use url::Url;

use crate::{
    authorization::{AuthorizationSnapshot, select_entitled_variant},
    delivery,
    proof::Clock,
    session::AccessError,
    store::AccessSession,
};

const MAX_DELIVERY_REQUEST: usize = 4096;
const MAX_CATALOG_REPLY: usize = 1024 * 1024;
const MAX_COVER_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceFailure {
    Unavailable,
    Limited,
}

pub struct IndexDocument {
    pub bytes: Vec<u8>,
    pub signature: String,
}

impl fmt::Debug for IndexDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IndexDocument").finish_non_exhaustive()
    }
}

pub trait ProtectedStore: Send + Sync {
    fn authenticate(
        &self,
        bearer: &str,
    ) -> impl Future<Output = Result<AccessSession, AccessError>> + Send;
    fn admit_verified(&self, uuid: &str)
    -> impl Future<Output = Result<(), ServiceFailure>> + Send;
    fn snapshot(
        &self,
        uuid: &str,
    ) -> impl Future<Output = Result<AuthorizationSnapshot, ServiceFailure>> + Send;
    fn public_binding(
        &self,
        pack_id: &str,
        version: &str,
        digest: &str,
    ) -> impl Future<Output = Result<bool, ServiceFailure>> + Send;
    fn index(
        &self,
        digest: &str,
    ) -> impl Future<Output = Result<IndexDocument, ServiceFailure>> + Send;
    fn variant(
        &self,
        binding_digest: &str,
    ) -> impl Future<Output = Result<SignedVariant, ServiceFailure>> + Send;
    fn card(
        &self,
        binding_digest: &str,
    ) -> impl Future<Output = Result<SignedCard, ServiceFailure>> + Send;
    fn cover(&self, digest: &str) -> impl Future<Output = Result<Vec<u8>, ServiceFailure>> + Send;
    fn presign_file(
        &self,
        content_digest: &str,
        issued_at: u64,
        lifetime: Duration,
    ) -> impl Future<Output = Result<String, ServiceFailure>> + Send;
}

#[derive(Debug)]
pub enum ProtectedRoute<'a> {
    Catalog,
    Pack {
        kind: TargetKind,
        pack_id: &'a str,
        version: &'a str,
        installed_digest: Option<&'a str>,
        public_digest: Option<&'a str>,
    },
    Cover {
        pack_id: &'a str,
        version: &'a str,
    },
    Delivery(DeliveryRequest),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidRoute {
    Unknown,
    InvalidSelector,
}

pub struct ProtectedRequest<'a> {
    pub bearer: Option<&'a str>,
    pub route: ProtectedRoute<'a>,
}

pub const INSTALLED_DIGEST_HEADER: &str = "raffale-installed-manifest-digest";
pub const PUBLIC_DIGEST_HEADER: &str = "raffale-public-manifest-digest";

impl fmt::Debug for ProtectedRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectedRequest").finish_non_exhaustive()
    }
}

impl<'a> ProtectedRequest<'a> {
    pub fn route(
        method: &str,
        path: &'a str,
        installed_digest: Option<&'a str>,
        public_digest: Option<&'a str>,
        body: &[u8],
    ) -> Result<ProtectedRoute<'a>, InvalidRoute> {
        if method == "POST" && path == "/v1/delivery" {
            if body.len() > MAX_DELIVERY_REQUEST {
                return Err(InvalidRoute::InvalidSelector);
            }
            let request: DeliveryRequest =
                serde_json::from_slice(body).map_err(|_| InvalidRoute::InvalidSelector)?;
            if !valid_hex(&request.binding_digest, 64)
                || request.file_id.is_empty()
                || request.file_id.len() > 128
                || !request
                    .file_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err(InvalidRoute::InvalidSelector);
            }
            return Ok(ProtectedRoute::Delivery(request));
        }
        if method != "GET" || !body.is_empty() {
            return Err(InvalidRoute::Unknown);
        }
        if path == "/v1/catalog" {
            return Ok(ProtectedRoute::Catalog);
        }
        let selector = path
            .strip_prefix("/v1/packs/")
            .ok_or(InvalidRoute::Unknown)?;
        let mut parts = selector.split('/');
        let pack_id = parts
            .next()
            .filter(|id| valid_pack_id(id))
            .ok_or(InvalidRoute::InvalidSelector)?;
        let version = parts
            .next()
            .filter(|version| valid_version(version))
            .ok_or(InvalidRoute::InvalidSelector)?;
        match (parts.next(), parts.next()) {
            (None, None)
                if installed_digest.is_none_or(|hash| valid_hex(hash, 128))
                    && public_digest.is_none() =>
            {
                Ok(ProtectedRoute::Pack {
                    kind: TargetKind::Restricted,
                    pack_id,
                    version,
                    installed_digest,
                    public_digest: None,
                })
            }
            (Some("supplement"), None)
                if public_digest.is_some_and(|hash| valid_hex(hash, 64))
                    && installed_digest.is_none() =>
            {
                Ok(ProtectedRoute::Pack {
                    kind: TargetKind::Supplement,
                    pack_id,
                    version,
                    installed_digest: None,
                    public_digest,
                })
            }
            (Some("cover"), None) if installed_digest.is_none() && public_digest.is_none() => {
                Ok(ProtectedRoute::Cover { pack_id, version })
            }
            _ => Err(InvalidRoute::InvalidSelector),
        }
    }
}

fn valid_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub struct ProtectedReply {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: &'static str,
    pub revisions: Option<DecisionRevisions>,
    pub binding_digest: Option<String>,
}

impl fmt::Debug for ProtectedReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectedReply")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl ProtectedReply {
    fn new(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            body,
            content_type: "application/json",
            revisions: None,
            binding_digest: None,
        }
    }

    fn code(status: u16, code: &'static str) -> Self {
        Self::new(status, format!(r#"{{"code":"{code}"}}"#).into_bytes())
    }

    fn denied() -> Self {
        Self::code(404, "access_resource_unavailable")
    }

    fn unavailable() -> Self {
        Self::code(503, "access_service_unavailable")
    }

    fn bound(mut self, binding: &ReleaseBinding) -> Result<Self, ServiceFailure> {
        self.binding_digest = Some(
            binding
                .binding_digest()
                .map_err(|_| ServiceFailure::Unavailable)?,
        );
        Ok(self)
    }
}

pub struct ProtectedCatalog<S, C> {
    store: S,
    clock: C,
    trusted_key: String,
    private_origin: Url,
}

impl<S, C> fmt::Debug for ProtectedCatalog<S, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProtectedCatalog").finish_non_exhaustive()
    }
}

impl<S: ProtectedStore, C: Clock> ProtectedCatalog<S, C> {
    pub fn new(store: S, clock: C, trusted_key: String, private_origin: Url) -> Self {
        Self {
            store,
            clock,
            trusted_key,
            private_origin,
        }
    }

    pub async fn handle(&self, request: ProtectedRequest<'_>) -> ProtectedReply {
        let Some(bearer) = request.bearer else {
            return ProtectedReply::code(401, "access_session_required");
        };
        let session = match self.store.authenticate(bearer).await {
            Ok(session) => session,
            Err(AccessError::SessionRequired | AccessError::ProofInvalid) => {
                return ProtectedReply::code(401, "access_session_required");
            }
            Err(AccessError::RateLimited) => {
                return ProtectedReply::code(429, "access_rate_limited");
            }
            Err(AccessError::Unavailable) => return ProtectedReply::unavailable(),
        };
        match self.authorize(&session, request.route).await {
            Ok(reply) => reply,
            Err(ServiceFailure::Unavailable) => ProtectedReply::unavailable(),
            Err(ServiceFailure::Limited) => ProtectedReply::code(429, "access_rate_limited"),
        }
    }

    async fn authorize(
        &self,
        session: &AccessSession,
        route: ProtectedRoute<'_>,
    ) -> Result<ProtectedReply, ServiceFailure> {
        self.store.admit_verified(&session.uuid).await?;
        let snapshot = self.store.snapshot(&session.uuid).await?;
        let signed = self.store.index(&snapshot.publication.digest).await?;
        let index = PrivateIndex::verify(
            &signed.bytes,
            &signed.signature,
            &self.trusted_key,
            snapshot.publication.revision,
            &snapshot.publication.digest,
        )
        .map_err(|_| ServiceFailure::Unavailable)?;
        let is_catalog = matches!(&route, ProtectedRoute::Catalog);
        let mut reply = self
            .render(&snapshot, &index, route, session.expires_at)
            .await?;
        let current = self.store.snapshot(&session.uuid).await?;
        if !snapshot.matches(&current) || self.clock.now() >= session.expires_at {
            return Err(ServiceFailure::Unavailable);
        }
        if reply.status == 200 && (!is_catalog || reply.body != b"[]") {
            reply.revisions = Some(snapshot.revisions());
        }
        Ok(reply)
    }

    async fn render(
        &self,
        snapshot: &AuthorizationSnapshot,
        index: &PrivateIndex,
        route: ProtectedRoute<'_>,
        expiry: u64,
    ) -> Result<ProtectedReply, ServiceFailure> {
        match route {
            ProtectedRoute::Catalog => self.catalog(snapshot, index).await,
            ProtectedRoute::Pack {
                kind,
                pack_id,
                version,
                installed_digest,
                public_digest,
            } => {
                if kind == TargetKind::Supplement {
                    let Some(hash) = public_digest else {
                        return Ok(ProtectedReply::denied());
                    };
                    if !self.store.public_binding(pack_id, version, hash).await? {
                        return Ok(ProtectedReply::denied());
                    }
                }
                let release = index.releases.iter().find(|release| {
                    release.kind == kind
                        && release.pack_id == pack_id
                        && release.version == version
                        && release.public_manifest_digest.as_deref() == public_digest
                });
                let Some(variant) = release
                    .and_then(|release| select_entitled_variant(release, &snapshot.membership))
                else {
                    return Ok(if kind == TargetKind::Supplement {
                        ProtectedReply::new(204, Vec::new())
                    } else {
                        ProtectedReply::denied()
                    });
                };
                if installed_digest
                    .is_some_and(|hash| hash != variant.binding.signed_manifest_digest)
                {
                    return Ok(ProtectedReply::denied());
                }
                let (signed, _) = self.variant(variant).await?;
                ProtectedReply::new(200, encode(&signed)?).bound(&variant.binding)
            }
            ProtectedRoute::Cover { pack_id, version } => {
                let variant = index
                    .releases
                    .iter()
                    .find(|release| {
                        release.advertised
                            && release.kind == TargetKind::Restricted
                            && release.pack_id == pack_id
                            && release.version == version
                    })
                    .and_then(|release| select_entitled_variant(release, &snapshot.membership));
                let Some(variant) = variant else {
                    return Ok(ProtectedReply::denied());
                };
                let (_, descriptor) = self.card(variant).await?;
                let Some(cover_digest) = descriptor.cover_digest else {
                    return Ok(ProtectedReply::denied());
                };
                let bytes = self.store.cover(&cover_digest).await?;
                if bytes.len() > MAX_COVER_BYTES || digest(&bytes) != cover_digest {
                    return Err(ServiceFailure::Unavailable);
                }
                let mut reply = ProtectedReply::new(200, bytes).bound(&variant.binding)?;
                reply.content_type = "application/octet-stream";
                Ok(reply)
            }
            ProtectedRoute::Delivery(request) => {
                self.delivery(snapshot, index, request, expiry).await
            }
        }
    }

    async fn catalog(
        &self,
        snapshot: &AuthorizationSnapshot,
        index: &PrivateIndex,
    ) -> Result<ProtectedReply, ServiceFailure> {
        let mut cards = Vec::new();
        for release in index
            .releases
            .iter()
            .filter(|release| release.advertised && release.kind == TargetKind::Restricted)
        {
            if let Some(variant) = select_entitled_variant(release, &snapshot.membership) {
                cards.push(self.card(variant).await?.0);
            }
        }
        let body = encode(&cards)?;
        if body.len() > MAX_CATALOG_REPLY {
            return Err(ServiceFailure::Unavailable);
        }
        Ok(ProtectedReply::new(200, body))
    }

    async fn card(
        &self,
        variant: &IndexedVariant,
    ) -> Result<(SignedCard, access_contract::CardDescriptor), ServiceFailure> {
        let binding = variant
            .binding
            .binding_digest()
            .map_err(|_| ServiceFailure::Unavailable)?;
        let card = self.store.card(&binding).await?;
        let checked = card
            .verify(&self.trusted_key)
            .map_err(|_| ServiceFailure::Unavailable)?;
        if checked.binding != variant.binding {
            return Err(ServiceFailure::Unavailable);
        }
        Ok((card, checked))
    }

    async fn variant(
        &self,
        variant: &IndexedVariant,
    ) -> Result<(SignedVariant, access_contract::ProtectedManifest), ServiceFailure> {
        let binding = variant
            .binding
            .binding_digest()
            .map_err(|_| ServiceFailure::Unavailable)?;
        let signed = self.store.variant(&binding).await?;
        let manifest = signed
            .verify(&self.trusted_key)
            .map_err(|_| ServiceFailure::Unavailable)?;
        let actual_files = manifest
            .files
            .iter()
            .map(|file| &file.id)
            .collect::<std::collections::BTreeSet<_>>();
        if signed.binding != variant.binding
            || !actual_files.into_iter().eq(variant.file_ids.iter())
        {
            return Err(ServiceFailure::Unavailable);
        }
        Ok((signed, manifest))
    }

    async fn delivery(
        &self,
        snapshot: &AuthorizationSnapshot,
        index: &PrivateIndex,
        request: DeliveryRequest,
        expiry: u64,
    ) -> Result<ProtectedReply, ServiceFailure> {
        for release in &index.releases {
            if let Some(variant) = select_entitled_variant(release, &snapshot.membership)
                && variant
                    .binding
                    .binding_digest()
                    .map_err(|_| ServiceFailure::Unavailable)?
                    == request.binding_digest
                && variant.file_ids.contains(&request.file_id)
            {
                let binding = &variant.binding;
                if let Some(public_digest) = binding.public_manifest_digest.as_deref()
                    && !self
                        .store
                        .public_binding(&binding.pack_id, &binding.version, public_digest)
                        .await?
                {
                    return Ok(ProtectedReply::denied());
                }
                let (_, manifest) = self.variant(variant).await?;
                let file = manifest
                    .files
                    .iter()
                    .find(|file| file.id == request.file_id)
                    .ok_or(ServiceFailure::Unavailable)?;
                let grant = delivery::grant(
                    &self.store,
                    &self.private_origin,
                    file,
                    self.clock.now(),
                    expiry,
                )
                .await?;
                if let Some(public_digest) = binding.public_manifest_digest.as_deref()
                    && !self
                        .store
                        .public_binding(&binding.pack_id, &binding.version, public_digest)
                        .await?
                {
                    return Ok(ProtectedReply::denied());
                }
                return ProtectedReply::new(200, encode(&grant)?).bound(binding);
            }
        }
        Ok(ProtectedReply::denied())
    }

    #[cfg(feature = "aws")]
    pub async fn handle_gateway(
        &self,
        request: &lambda_http::Request,
    ) -> Result<lambda_http::Response<lambda_http::Body>, lambda_http::Error> {
        use access_contract::{BINDING_DIGEST, MEMBERSHIP_REVISION, PUBLICATION_REVISION};
        use lambda_http::http::header;

        let header_value = |name| {
            request
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
        };
        let header_route = ProtectedRequest::route(
            request.method().as_str(),
            request.uri().path(),
            header_value(INSTALLED_DIGEST_HEADER),
            header_value(PUBLIC_DIGEST_HEADER),
            request.body().as_ref(),
        );
        let reply = match header_route {
            Ok(route) => {
                self.handle(ProtectedRequest {
                    bearer: header_value("authorization")
                        .and_then(|value| value.strip_prefix("Bearer ")),
                    route,
                })
                .await
            }
            Err(_) => ProtectedReply::denied(),
        };
        let mut response = lambda_http::Response::builder()
            .status(reply.status)
            .header(header::CONTENT_TYPE, reply.content_type)
            .header(header::CACHE_CONTROL, "no-store");
        if let Some(revisions) = reply.revisions {
            response = response
                .header(MEMBERSHIP_REVISION, revisions.membership.to_string())
                .header(PUBLICATION_REVISION, revisions.publication.to_string());
        }
        if let Some(binding) = reply.binding_digest {
            response = response.header(BINDING_DIGEST, binding);
        }
        response
            .body(lambda_http::Body::Binary(reply.body))
            .map_err(lambda_http::Error::from)
    }
}

fn encode(value: &impl serde::Serialize) -> Result<Vec<u8>, ServiceFailure> {
    serde_json::to_vec(value).map_err(|_| ServiceFailure::Unavailable)
}
