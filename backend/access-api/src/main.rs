use std::{
    future::{Future, ready},
    net::IpAddr,
    sync::Arc,
    time::Duration,
};

use access_api::{
    http::{Request, SessionHttp, SourceAdmission},
    proof::{DisabledProfileProvider, OsEntropy, SystemClock},
    rate_limit::{RateLimitError, VerifiedAdmission},
    session::SessionService,
    store::InMemorySessionStore,
};
use lambda_http::{
    Body, Error, RequestExt, Response, http::header, request::RequestContext, service_fn,
};

#[derive(Debug)]
struct DisabledAdmission;

impl SourceAdmission for DisabledAdmission {
    fn admit(&self, _: IpAddr) -> impl Future<Output = Result<(), RateLimitError>> {
        ready(Err(RateLimitError::Unavailable))
    }
}

impl VerifiedAdmission for DisabledAdmission {
    fn admit_verified_uuid(&self, _: &str) -> impl Future<Output = Result<(), RateLimitError>> {
        ready(Err(RateLimitError::Unavailable))
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    // Keep Lambda runtime tracing disabled. Its trace events can contain raw invocations.
    // T041 owns the live profile adapter and hosted qualification.
    let server = Arc::new(SessionHttp::new(
        SessionService::new(
            SystemClock,
            OsEntropy,
            DisabledProfileProvider,
            InMemorySessionStore::default(),
            DisabledAdmission,
            Duration::ZERO,
        ),
        DisabledAdmission,
    ));
    lambda_http::run(service_fn(move |request: lambda_http::Request| {
        let server = Arc::clone(&server);
        async move {
            let source_ip = match request.request_context_ref() {
                Some(RequestContext::ApiGatewayV2(context)) => context
                    .http
                    .source_ip
                    .as_deref()
                    .and_then(|address| address.parse().ok()),
                _ => None,
            };
            let mut credentials = request.headers().get_all(header::AUTHORIZATION).iter();
            let authorization = match (credentials.next(), credentials.next()) {
                (Some(value), None) => value.to_str().ok(),
                _ => None,
            };
            let reply = server
                .handle(Request {
                    method: request.method().as_str(),
                    path: request.uri().path(),
                    body: request.body().as_ref(),
                    content_type: request
                        .headers()
                        .get(header::CONTENT_TYPE)
                        .and_then(|value| value.to_str().ok()),
                    source_ip,
                    authorization,
                })
                .await;
            Response::builder()
                .status(reply.status)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::CACHE_CONTROL, reply.cache_control())
                .body(Body::Binary(reply.body))
                .map_err(Error::from)
        }
    }))
    .await
}
