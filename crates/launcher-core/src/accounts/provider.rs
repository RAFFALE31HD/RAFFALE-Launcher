//! Microsoft, Xbox and Minecraft exchanges. Provider bodies and secrets stay inside the core.

use oauth2::RefreshToken;
use oauth2::basic::{BasicClient, BasicErrorResponse, BasicErrorResponseType, BasicTokenResponse};
use oauth2::{
    AsyncHttpClient, AuthType, AuthUrl, AuthorizationCode, ClientId, CsrfToken,
    DeviceAuthorizationUrl, DeviceCodeErrorResponseType, EndpointNotSet, EndpointSet, HttpRequest,
    HttpResponse, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, RequestTokenError, Scope,
    StandardDeviceAuthorizationResponse, TokenResponse, TokenUrl,
};
use reqwest::{Client, RequestBuilder, StatusCode};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::json;
use std::{
    future::Future,
    pin::Pin,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;

use super::avatar::skin_digest;
use super::endpoints::{Endpoints, XBOX_RELYING_PARTY};
use super::store::{RegisteredAccount, canonical_uuid};
use crate::error::ErrorCode;
use crate::ipc_types::DeviceInstructions;

pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const RESPONSE_LIMIT: usize = 512 * 1024;

type OAuthClient =
    BasicClient<EndpointSet, EndpointSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

#[derive(Clone, Debug)]
pub struct Provider {
    client: Client,
    endpoints: Endpoints,
}

#[derive(Debug)]
pub struct VerifiedProfile {
    pub uuid: String,
    pub username: String,
    pub skin: Option<String>,
    pub minecraft: SecretString,
    pub(super) xuid: Option<SecretString>,
    pub(super) expires: tokio::time::Instant,
    pub(super) wall_expiry: SystemTime,
}

impl VerifiedProfile {
    pub fn registration(&self, namespace: String) -> RegisteredAccount {
        RegisteredAccount {
            uuid: self.uuid.clone(),
            username: self.username.clone(),
            namespace,
        }
    }
}

pub struct BrowserGrant {
    pub url: Url,
    pub state: CsrfToken,
    verifier: PkceCodeVerifier,
    redirect: Url,
}

#[derive(Debug)]
pub struct MicrosoftGrant {
    pub access: SecretString,
    pub refresh: Option<SecretString>,
}

pub struct DeviceGrant {
    pub instructions: DeviceInstructions,
    response: StandardDeviceAuthorizationResponse,
    deadline: tokio::time::Instant,
}

#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("provider request failed: {0}")]
pub struct TransportError(ErrorCode);

impl<'a> AsyncHttpClient<'a> for Provider {
    type Error = TransportError;
    type Future = Pin<Box<dyn Future<Output = Result<HttpResponse, TransportError>> + Send + 'a>>;

    fn call(&'a self, request: HttpRequest) -> Self::Future {
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let request = self
                .client
                .request(parts.method, parts.uri.to_string())
                .headers(parts.headers)
                .body(body);
            let response = request
                .send()
                .await
                .map_err(|error| map_transport(&error))
                .map_err(TransportError)?;
            let mut output = oauth2::http::Response::builder().status(response.status());
            if let Some(headers) = output.headers_mut() {
                *headers = response.headers().clone();
            }
            let body = bounded_body(response, RESPONSE_LIMIT)
                .await
                .map_err(TransportError)?;
            output
                .body(body)
                .map_err(|_| TransportError(ErrorCode::AuthProviderUnavailable))
        })
    }
}

struct DeviceTransport<'a> {
    provider: &'a Provider,
    last_error: Mutex<Option<ErrorCode>>,
}

impl<'a> AsyncHttpClient<'a> for DeviceTransport<'_> {
    type Error = TransportError;
    type Future = <Provider as AsyncHttpClient<'a>>::Future;

    fn call(&'a self, request: HttpRequest) -> Self::Future {
        Box::pin(async move {
            let result = self.provider.call(request).await;
            if let Ok(mut error) = self.last_error.lock() {
                *error = result.as_ref().err().map(|err| err.0);
            }
            result
        })
    }
}

impl Provider {
    pub fn new(endpoints: Endpoints) -> Result<Self, ErrorCode> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| ErrorCode::AuthProviderUnavailable)?;
        Ok(Self { client, endpoints })
    }

    fn oauth(&self, client_id: &str) -> OAuthClient {
        BasicClient::new(ClientId::new(client_id.to_owned()))
            .set_auth_type(AuthType::RequestBody)
            .set_auth_uri(AuthUrl::from_url(self.endpoints.authorize.clone()))
            .set_token_uri(TokenUrl::from_url(self.endpoints.token.clone()))
            .set_device_authorization_url(DeviceAuthorizationUrl::from_url(
                self.endpoints.device.clone(),
            ))
    }

    pub fn browser(&self, id: &str, redirect: &Url) -> BrowserGrant {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state) = self
            .oauth(id)
            .set_redirect_uri(RedirectUrl::from_url(redirect.clone()))
            .authorize_url(CsrfToken::new_random)
            .add_scope(Scope::new("XboxLive.signin".into()))
            .add_scope(Scope::new("offline_access".into()))
            .add_extra_param("prompt", "select_account")
            .set_pkce_challenge(challenge)
            .url();
        BrowserGrant {
            url,
            state,
            verifier,
            redirect: redirect.clone(),
        }
    }

    pub async fn redeem(
        &self,
        id: &str,
        grant: BrowserGrant,
        code: AuthorizationCode,
    ) -> Result<MicrosoftGrant, ErrorCode> {
        self.oauth(id)
            .set_redirect_uri(RedirectUrl::from_url(grant.redirect))
            .exchange_code(code)
            .set_pkce_verifier(grant.verifier)
            .request_async(self)
            .await
            .map(|value| to_grant(&value))
            .map_err(|e| map_oauth(e, false))
    }

    pub async fn device(&self, id: &str) -> Result<DeviceGrant, ErrorCode> {
        let response: StandardDeviceAuthorizationResponse = self
            .oauth(id)
            .exchange_device_code()
            .add_scope(Scope::new("XboxLive.signin".into()))
            .add_scope(Scope::new("offline_access".into()))
            .request_async(self)
            .await
            .map_err(|e| match e {
                RequestTokenError::Request(e) => e.0,
                _ => ErrorCode::AuthDeviceFlowUnavailable,
            })?;
        let url = response.verification_uri().url();
        if !valid_verification_uri(url) || response.interval().is_zero() {
            return Err(ErrorCode::AuthDeviceFlowUnavailable);
        }
        let code = response.user_code().secret();
        if code.is_empty()
            || code.len() > 64
            || !code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err(ErrorCode::AuthDeviceFlowUnavailable);
        }
        let deadline = tokio::time::Instant::now()
            .checked_add(response.expires_in())
            .ok_or(ErrorCode::AuthDeviceFlowUnavailable)?;
        let expires_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ErrorCode::Internal)?
            .checked_add(response.expires_in())
            .ok_or(ErrorCode::AuthDeviceFlowUnavailable)?
            .as_millis();
        let instructions = DeviceInstructions {
            user_code: code.clone(),
            verification_uri: url.to_string(),
            expires_at: u64::try_from(expires_at)
                .map_err(|_| ErrorCode::AuthDeviceFlowUnavailable)?,
        };
        Ok(DeviceGrant {
            instructions,
            response,
            deadline,
        })
    }

    pub async fn poll_device(
        &self,
        id: &str,
        grant: &DeviceGrant,
    ) -> Result<MicrosoftGrant, ErrorCode> {
        let transport = DeviceTransport {
            provider: self,
            last_error: Mutex::new(None),
        };
        let poll = async {
            // The oauth2 client makes the first request immediately.
            tokio::time::sleep(grant.response.interval()).await;
            self.oauth(id)
                .exchange_device_access_token(&grant.response)
                .set_max_backoff_interval(grant.response.expires_in())
                .request_async(&transport, tokio::time::sleep, None)
                .await
        };
        let deadline_error = || {
            transport
                .last_error
                .lock()
                .ok()
                .and_then(|error| *error)
                .unwrap_or(ErrorCode::AuthCodeExpired)
        };
        tokio::time::timeout_at(grant.deadline, poll)
            .await
            .map_err(|_| deadline_error())?
            .map(|value| to_grant(&value))
            .map_err(|e| match e {
                RequestTokenError::ServerResponse(e) => {
                    if e.error() == &DeviceCodeErrorResponseType::ExpiredToken {
                        ErrorCode::AuthCodeExpired
                    } else {
                        ErrorCode::AuthProviderDenied
                    }
                }
                RequestTokenError::Request(e) => e.0,
                _ => ErrorCode::AuthProviderUnavailable,
            })
    }

    pub async fn renew(
        &self,
        id: &str,
        refresh: &SecretString,
    ) -> Result<MicrosoftGrant, ErrorCode> {
        self.oauth(id)
            .exchange_refresh_token(&RefreshToken::new(refresh.expose_secret().to_owned()))
            .add_scope(Scope::new("XboxLive.signin".into()))
            .add_scope(Scope::new("offline_access".into()))
            .request_async(self)
            .await
            .map(|value| to_grant(&value))
            .map_err(|err| map_oauth(err, true))
    }

    pub async fn verify(&self, access: SecretString) -> Result<VerifiedProfile, ErrorCode> {
        let xbox: XboxResponse = self.json(self.client.post(self.endpoints.xbox.clone())
            .header("x-xbl-contract-version","1").json(&json!({
                "Properties":{"AuthMethod":"RPS", "SiteName":"user.auth.xboxlive.com","RpsTicket":format!("d={}",access.expose_secret())},
                "RelyingParty":"http://auth.xboxlive.com","TokenType":"JWT"
            })), Stage::Xbox).await?;
        drop(access);
        let xsts: XboxResponse = self.json(self.client.post(self.endpoints.xsts.clone())
            .header("x-xbl-contract-version","1").json(&json!({
                "Properties":{"SandboxId":"RETAIL","UserTokens":[xbox.token.expose_secret()]},
                "RelyingParty":XBOX_RELYING_PARTY,"TokenType":"JWT"
            })), Stage::Xsts).await?;
        let xbox_identity = xsts
            .display_claims
            .and_then(|claims| claims.xui.into_iter().next())
            .filter(|claim| !claim.uhs.expose_secret().is_empty())
            .ok_or(ErrorCode::AuthProviderUnavailable)?;
        let minecraft: MinecraftToken = self.json(self.client.post(self.endpoints.login.clone())
            .json(&json!({"identityToken":format!("XBL3.0 x={};{}",xbox_identity.uhs.expose_secret(),xsts.token.expose_secret())})), Stage::Login).await?;
        let received = tokio::time::Instant::now();
        let wall_received = SystemTime::now();
        let lifetime = Duration::from_secs(minecraft.expires_in);
        let expires = received
            .checked_add(lifetime)
            .filter(|expiry| *expiry > received)
            .ok_or(ErrorCode::AuthProviderUnavailable)?;
        let wall_expiry = wall_received
            .checked_add(lifetime)
            .ok_or(ErrorCode::AuthProviderUnavailable)?;
        let token = minecraft.access_token.expose_secret();
        self.check_entitlement(&minecraft.access_token).await?;
        let profile: Profile = self
            .json(
                self.client
                    .get(self.endpoints.profile.clone())
                    .bearer_auth(token),
                Stage::Profile,
            )
            .await?;
        let uuid = canonical_uuid(&profile.id).ok_or(ErrorCode::AuthProviderUnavailable)?;
        if profile.name.is_empty()
            || profile.name.len() > 16
            || !profile
                .name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err(ErrorCode::AuthProviderUnavailable);
        }
        if expires <= tokio::time::Instant::now() || wall_expiry <= SystemTime::now() {
            return Err(ErrorCode::AuthProviderUnavailable);
        }
        Ok(VerifiedProfile {
            uuid,
            username: profile.name,
            skin: profile
                .skins
                .into_iter()
                .find(|skin| skin.state == "ACTIVE")
                .and_then(|skin| skin_digest(&skin.url)),
            minecraft: minecraft.access_token,
            xuid: xbox_identity.xuid(),
            expires,
            wall_expiry,
        })
    }

    pub(super) async fn check_entitlement(&self, token: &SecretString) -> Result<(), ErrorCode> {
        let entitlements: Entitlements = self
            .json(
                self.client
                    .get(self.endpoints.entitlements.clone())
                    .bearer_auth(token.expose_secret()),
                Stage::Entitlements,
            )
            .await?;
        if entitlements
            .items
            .iter()
            .any(|item| item.name == "product_minecraft")
        {
            Ok(())
        } else {
            Err(ErrorCode::MinecraftJavaNotOwned)
        }
    }

    pub(super) fn is_loopback_fixture(&self) -> bool {
        [
            &self.endpoints.token,
            &self.endpoints.entitlements,
            &self.endpoints.profile,
        ]
        .into_iter()
        .all(|endpoint| endpoint.scheme() == "http" && endpoint.host_str() == Some("127.0.0.1"))
    }

    async fn json<T: serde::de::DeserializeOwned>(
        &self,
        request: RequestBuilder,
        stage: Stage,
    ) -> Result<T, ErrorCode> {
        let response = request
            .send()
            .await
            .map_err(|error| map_transport(&error))?;
        let status = response.status();
        if matches!(stage, Stage::Entitlements) && !status.is_success() {
            return Err(if status == StatusCode::UNAUTHORIZED {
                ErrorCode::ReauthenticationRequired
            } else {
                classify(status, stage, &[])
            });
        }
        let body = bounded_body(response, RESPONSE_LIMIT).await?;
        if !status.is_success() {
            return Err(classify(status, stage, &body));
        }
        serde_json::from_slice(&body).map_err(|_| ErrorCode::AuthProviderUnavailable)
    }

    pub fn textures(&self) -> &Url {
        &self.endpoints.textures
    }
}

fn to_grant(value: &BasicTokenResponse) -> MicrosoftGrant {
    MicrosoftGrant {
        access: value.access_token().secret().clone().into(),
        refresh: value.refresh_token().map(|t| t.secret().clone().into()),
    }
}

fn map_oauth(
    error: RequestTokenError<TransportError, BasicErrorResponse>,
    refresh: bool,
) -> ErrorCode {
    match error {
        RequestTokenError::Request(err) => err.0,
        RequestTokenError::ServerResponse(err)
            if refresh
                && (err.error() == &BasicErrorResponseType::InvalidGrant
                    || matches!(
                        err.error().as_ref(),
                        "interaction_required" | "consent_required"
                    )) =>
        {
            ErrorCode::ReauthenticationRequired
        }
        RequestTokenError::ServerResponse(_) => ErrorCode::AuthProviderDenied,
        _ => ErrorCode::AuthProviderUnavailable,
    }
}

fn map_transport(error: &reqwest::Error) -> ErrorCode {
    if error.is_connect() || error.is_timeout() || error.is_body() {
        ErrorCode::NetworkUnavailable
    } else {
        ErrorCode::AuthProviderUnavailable
    }
}

pub(super) async fn bounded_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ErrorCode> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(ErrorCode::AuthProviderUnavailable);
    }
    let mut body = Vec::new();
    // Reqwest can report an interrupted HTTP transfer as a decoding error.
    // Provider payloads are parsed only after the full body has been read.
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ErrorCode::NetworkUnavailable)?
    {
        if chunk.len() > limit - body.len() {
            return Err(ErrorCode::AuthProviderUnavailable);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn valid_verification_uri(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(
            (url.host_str(), url.path()),
            (Some("microsoft.com" | "www.microsoft.com"), "/devicelogin")
                | (
                    Some("login.microsoftonline.com"),
                    "/common/oauth2/deviceauth"
                )
        )
}

#[derive(Clone, Copy)]
enum Stage {
    Xbox,
    Xsts,
    Login,
    Entitlements,
    Profile,
}

fn classify(status: StatusCode, stage: Stage, body: &[u8]) -> ErrorCode {
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return ErrorCode::AuthProviderUnavailable;
    }
    if matches!(stage, Stage::Profile) && status == StatusCode::NOT_FOUND {
        return ErrorCode::MinecraftProfileMissing;
    }
    if matches!(stage, Stage::Xsts | Stage::Login) {
        let error = serde_json::from_slice::<ProviderError>(body).unwrap_or_default();
        if matches!(stage, Stage::Xsts)
            && matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
        {
            return match error.xerr {
                Some(2_148_916_233) => ErrorCode::XboxProfileMissing,
                Some(2_148_916_235) => ErrorCode::XboxRegionUnavailable,
                Some(2_148_916_229 | 2_148_916_238) => ErrorCode::XboxParentalConsentRequired,
                Some(2_148_916_236) => ErrorCode::XboxAgeVerificationRequired,
                Some(2_148_916_237) => ErrorCode::XboxCurfew,
                _ => ErrorCode::AuthProviderDenied,
            };
        }
        if matches!(stage, Stage::Login)
            && status == StatusCode::FORBIDDEN
            && [error.error, error.error_message, error.message]
                .iter()
                .flatten()
                .any(|s| s.eq_ignore_ascii_case("Invalid app registration"))
        {
            return ErrorCode::AppNotApproved;
        }
    }
    ErrorCode::AuthProviderDenied
}

#[derive(Default, Deserialize)]
struct ProviderError {
    #[serde(rename = "XErr")]
    xerr: Option<u64>,
    error: Option<String>,
    #[serde(rename = "errorMessage")]
    error_message: Option<String>,
    message: Option<String>,
}

fn deserialize_secret<'de, D: serde::Deserializer<'de>>(d: D) -> Result<SecretString, D::Error> {
    String::deserialize(d).map(Into::into)
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XboxResponse {
    #[serde(deserialize_with = "deserialize_secret")]
    token: SecretString,
    display_claims: Option<XboxClaims>,
}
#[derive(Deserialize)]
struct XboxClaims {
    xui: Vec<XboxUser>,
}
#[derive(Deserialize)]
struct XboxUser {
    #[serde(deserialize_with = "deserialize_secret")]
    uhs: SecretString,
    xid: Option<serde_json::Value>,
}

impl XboxUser {
    fn xuid(&self) -> Option<SecretString> {
        let claim = self.xid.as_ref()?.as_str()?;
        if claim.len() > 20 || !claim.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let id = claim.parse::<std::num::NonZeroU64>().ok()?;
        Some(SecretString::from(id.to_string()))
    }
}
#[derive(Deserialize)]
struct MinecraftToken {
    #[serde(deserialize_with = "deserialize_secret")]
    access_token: SecretString,
    expires_in: u64,
}
#[derive(Deserialize)]
struct Entitlements {
    items: Vec<Entitlement>,
}
#[derive(Deserialize)]
struct Entitlement {
    name: String,
}
#[derive(Deserialize)]
struct Profile {
    id: String,
    name: String,
    #[serde(default)]
    skins: Vec<Skin>,
}
#[derive(Deserialize)]
struct Skin {
    state: String,
    url: String,
}

impl std::fmt::Debug for BrowserGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserGrant").finish_non_exhaustive()
    }
}
impl std::fmt::Debug for DeviceGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceGrant").finish_non_exhaustive()
    }
}
