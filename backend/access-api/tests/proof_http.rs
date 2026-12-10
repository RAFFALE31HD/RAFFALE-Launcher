mod support;

use std::{
    future::ready,
    net::IpAddr,
    sync::atomic::{AtomicUsize, Ordering},
};

use access_api::{
    http::{Request, SessionHttp, SessionOperations, SourceAdmission},
    rate_limit::RateLimitError,
    session::AccessError,
};
use access_contract::{Session, SessionRequest};
use secrecy::{ExposeSecret, SecretString};
use support::MEMBER;

const TOKEN: &str = "synthetic.minecraft-credential";
const BEARER: &str = "Bearer synthetic.minecraft-credential";
const RAFFALE: &str = "synthetic-raffale-credential";
const BODY: &[u8] = br#"{"uuid":"00000000-0000-4000-8000-000000000001"}"#;

#[derive(Default)]
struct Exchange {
    calls: AtomicUsize,
    error: Option<AccessError>,
}

impl SessionOperations for &Exchange {
    fn session(
        &self,
        request: &SessionRequest,
        bearer: &SecretString,
    ) -> impl Future<Output = Result<Session, AccessError>> + Send {
        assert_eq!(request.uuid, MEMBER);
        assert_eq!(bearer.expose_secret(), TOKEN);
        assert!(!format!("{bearer:?}").contains(TOKEN));
        self.calls.fetch_add(1, Ordering::Relaxed);
        ready(self.error.map_or_else(
            || {
                Ok(Session {
                    uuid: MEMBER.into(),
                    bearer: RAFFALE.into(),
                    expires_at: 100,
                })
            },
            Err,
        ))
    }
}

struct Source(Result<(), RateLimitError>);

impl SourceAdmission for Source {
    fn admit(&self, ip: IpAddr) -> impl Future<Output = Result<(), RateLimitError>> + Send {
        assert_eq!(ip, "192.0.2.1".parse::<IpAddr>().unwrap());
        ready(self.0)
    }
}

fn request(body: &[u8]) -> Request<'_> {
    Request {
        method: "POST",
        path: "/v1/session",
        body,
        content_type: Some("application/json"),
        source_ip: Some("192.0.2.1".parse().unwrap()),
        authorization: Some(BEARER),
    }
}

#[tokio::test]
async fn exchanges_only_a_json_expected_uuid_and_redacts_both_credentials() {
    let exchange = Exchange::default();
    let http = SessionHttp::new(&exchange, Source(Ok(())));
    let incoming = request(BODY);
    assert!(!format!("{incoming:?}").contains(TOKEN));
    let valid = http.handle(incoming).await;
    assert_eq!(valid.status, 200);
    assert_eq!(valid.cache_control(), "no-store");
    let session: Session = serde_json::from_slice(&valid.body).unwrap();
    assert_eq!(session.bearer, RAFFALE);
    assert!(!std::str::from_utf8(&valid.body).unwrap().contains(TOKEN));
    assert!(!format!("{valid:?} {session:?}").contains(RAFFALE));

    for authorization in [
        None,
        Some("Basic synthetic"),
        Some("Bearer "),
        Some("Bearer a b"),
        Some("Bearer a,b"),
        Some("Bearer a=b"),
    ] {
        let reply = http
            .handle(Request {
                authorization,
                ..request(BODY)
            })
            .await;
        assert_eq!(reply.status, 401);
        assert_eq!(reply.body, br#"{"code":"access_proof_invalid"}"#);
    }
    let oversized = format!("Bearer {}", "a".repeat(16 * 1024));
    assert_eq!(
        http.handle(Request {
            authorization: Some(&oversized),
            ..request(BODY)
        })
        .await
        .status,
        401
    );
    let extra = br#"{"uuid":"00000000-0000-4000-8000-000000000001","token":"synthetic"}"#;
    assert_eq!(http.handle(request(extra)).await.status, 401);
    assert_eq!(http.handle(request(&[b' '; 8192])).await.status, 413);
    assert_eq!(
        http.handle(Request {
            content_type: Some("text/plain"),
            ..request(BODY)
        })
        .await
        .status,
        415
    );
    assert_eq!(
        http.handle(Request {
            path: "/v1/challenge",
            ..request(BODY)
        })
        .await
        .status,
        404
    );
    assert_eq!(exchange.calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn rejects_untrusted_source_and_source_limits_before_exchange() {
    let exchange = Exchange::default();
    let http = SessionHttp::new(&exchange, Source(Ok(())));
    let untrusted = http
        .handle(Request {
            source_ip: None,
            ..request(BODY)
        })
        .await;
    assert_eq!(untrusted.status, 503);
    for (error, status) in [
        (RateLimitError::Limited, 429),
        (RateLimitError::Unavailable, 503),
    ] {
        let reply = SessionHttp::new(&exchange, Source(Err(error)))
            .handle(request(BODY))
            .await;
        assert_eq!(reply.status, status);
        assert_eq!(reply.cache_control(), "no-store");
    }
    assert_eq!(exchange.calls.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn maps_verified_limits_and_upstream_failures_to_safe_wire_codes() {
    for (error, status, code) in [
        (AccessError::RateLimited, 429, "access_rate_limited"),
        (AccessError::ProofInvalid, 401, "access_proof_invalid"),
        (AccessError::Unavailable, 503, "access_service_unavailable"),
    ] {
        let exchange = Exchange {
            error: Some(error),
            ..Exchange::default()
        };
        let reply = SessionHttp::new(&exchange, Source(Ok(())))
            .handle(request(BODY))
            .await;
        assert_eq!(reply.status, status);
        assert_eq!(reply.cache_control(), "no-store");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&reply.body).unwrap(),
            serde_json::json!({"code": code})
        );
    }
}

#[test]
fn gateway_template_only_routes_session_and_logs_safe_context() {
    let template = include_str!("../template.yaml");
    assert!(template.contains("RouteKey: 'POST /v1/session'"));
    assert!(!template.contains("challenge") && !template.contains("{proxy+}"));
    let format = template
        .lines()
        .find_map(|line| line.trim().strip_prefix("Format: '"))
        .and_then(|line| line.strip_suffix('\''))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(format).unwrap(),
        serde_json::json!({
            "requestId": "$context.requestId",
            "route": "$context.routeKey",
            "status": "$context.status"
        })
    );
}
