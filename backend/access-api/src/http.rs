use std::{fmt, future::Future, net::IpAddr};

use access_contract::{Session, SessionRequest};
use secrecy::SecretString;

use crate::{
    proof::{Clock, Entropy, ProfileProvider},
    rate_limit::{RateLimitError, VerifiedAdmission},
    session::{AccessError, SessionService},
    store::SessionStore,
};

// The exchange body contains only the expected Minecraft UUID.
const MAX_SESSION_BODY: usize = 4096;
const MAX_AUTHORIZATION_BYTES: usize = 8192;

pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub body: &'a [u8],
    pub content_type: Option<&'a str>,
    pub source_ip: Option<IpAddr>,
    pub authorization: Option<&'a str>,
}

impl fmt::Debug for Request<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Request").finish_non_exhaustive()
    }
}

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl fmt::Debug for Reply {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Reply")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl Reply {
    pub const fn cache_control(&self) -> &'static str {
        "no-store"
    }

    fn code(status: u16, code: &'static str) -> Self {
        Self {
            status,
            body: format!(r#"{{"code":"{code}"}}"#).into_bytes(),
        }
    }
}

pub trait SessionOperations: Send + Sync {
    fn session(
        &self,
        request: &SessionRequest,
        minecraft_bearer: &SecretString,
    ) -> impl Future<Output = Result<Session, AccessError>> + Send;
}

impl<C: Clock, E: Entropy, P: ProfileProvider, S: SessionStore, A: VerifiedAdmission>
    SessionOperations for SessionService<C, E, P, S, A>
{
    async fn session(
        &self,
        request: &SessionRequest,
        minecraft_bearer: &SecretString,
    ) -> Result<Session, AccessError> {
        self.exchange(request, minecraft_bearer).await
    }
}

pub trait SourceAdmission: Send + Sync {
    fn admit(&self, source: IpAddr) -> impl Future<Output = Result<(), RateLimitError>> + Send;
}

#[derive(Debug)]
pub struct SessionHttp<S, A> {
    sessions: S,
    admission: A,
}

impl<S: SessionOperations, A: SourceAdmission> SessionHttp<S, A> {
    pub const fn new(sessions: S, admission: A) -> Self {
        Self {
            sessions,
            admission,
        }
    }

    pub async fn handle(&self, request: Request<'_>) -> Reply {
        if request.method != "POST" || request.path != "/v1/session" {
            return Reply::code(404, "access_resource_unavailable");
        }
        if request.body.len() > MAX_SESSION_BODY {
            return Reply::code(413, "access_request_too_large");
        }
        if !request.content_type.is_some_and(|kind| {
            kind.split(';')
                .next()
                .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
        }) {
            return Reply::code(415, "access_invalid_content_type");
        }
        let Some(source) = request.source_ip else {
            return access_error(AccessError::Unavailable);
        };
        match self.admission.admit(source).await {
            Ok(()) => {}
            Err(RateLimitError::Limited) => return Reply::code(429, "access_rate_limited"),
            Err(_) => return access_error(AccessError::Unavailable),
        }
        let Some(minecraft_bearer) = request.authorization.and_then(parse_minecraft_bearer) else {
            return access_error(AccessError::ProofInvalid);
        };
        let Ok(input) = serde_json::from_slice::<SessionRequest>(request.body) else {
            return access_error(AccessError::ProofInvalid);
        };
        let body = self
            .sessions
            .session(&input, &minecraft_bearer)
            .await
            .and_then(|reply| serde_json::to_vec(&reply).map_err(|_| AccessError::Unavailable));
        match body {
            Ok(body) => Reply { status: 200, body },
            Err(error) => access_error(error),
        }
    }
}

fn parse_minecraft_bearer(authorization: &str) -> Option<SecretString> {
    if authorization.len() > MAX_AUTHORIZATION_BYTES {
        return None;
    }
    let (scheme, token) = authorization.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    // RFC 6750 allows one or more spaces after the scheme.
    let token = token.trim_start_matches(' ');
    let unpadded = token.trim_end_matches('=');
    if unpadded.is_empty()
        || !unpadded.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+' | b'/')
        })
    {
        return None;
    }
    Some(SecretString::from(token.to_owned()))
}

fn access_error(error: AccessError) -> Reply {
    let status = match error {
        AccessError::ProofInvalid | AccessError::SessionRequired => 401,
        AccessError::RateLimited => 429,
        AccessError::Unavailable => 503,
    };
    Reply::code(status, error.code())
}
