#[path = "support/accounts.rs"]
mod support;

use launcher_core::accounts::{endpoints::Endpoints, provider::Provider};
use launcher_core::error::ErrorCode;
use secrecy::SecretString;
use serde_json::json;
use support::{minecraft_chain, mock_provider};
use wiremock::{
    Mock, ResponseTemplate,
    matchers::{method, path},
};

#[tokio::test]
async fn xsts_failures_are_classified_independently() {
    for (xerr, code) in [
        (2_148_916_233u64, ErrorCode::XboxProfileMissing),
        (2_148_916_235, ErrorCode::XboxRegionUnavailable),
        (2_148_916_238, ErrorCode::XboxParentalConsentRequired),
        (2_148_916_236, ErrorCode::XboxAgeVerificationRequired),
        (2_148_916_237, ErrorCode::XboxCurfew),
    ] {
        let server = mock_provider().await;
        Mock::given(method("POST"))
            .and(path("/user/authenticate"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"Token":"private-xbox-token"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/xsts/authorize"))
            .respond_with(
                ResponseTemplate::new(401)
                    .set_body_json(json!({"XErr":xerr,"Message":"private-canary"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let provider = Provider::new(Endpoints::local_fixture(&server.uri()).unwrap()).unwrap();
        assert_eq!(
            provider
                .verify(SecretString::from("private-microsoft-token"))
                .await
                .err(),
            Some(code)
        );
    }
}

#[tokio::test]
async fn provider_transport_failure_is_sanitized() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let provider =
        Provider::new(Endpoints::local_fixture(&format!("http://{address}")).unwrap()).unwrap();
    assert_eq!(
        provider
            .verify(SecretString::from("private-microsoft-token"))
            .await
            .err(),
        Some(ErrorCode::NetworkUnavailable)
    );
}

#[tokio::test]
async fn minecraft_failures_require_stage_specific_evidence() {
    let logs = support::LogCapture::install();
    for (verb, endpoint, status, body, expected) in [
        (
            "GET",
            "/entitlements/mcstore",
            200,
            json!({"items":[{"name":"game_minecraft"}]}),
            ErrorCode::MinecraftJavaNotOwned,
        ),
        (
            "GET",
            "/minecraft/profile",
            404,
            json!({"error":"Not found"}),
            ErrorCode::MinecraftProfileMissing,
        ),
        (
            "POST",
            "/authentication/login_with_xbox",
            403,
            json!({"errorMessage":"Invalid app registration"}),
            ErrorCode::AppNotApproved,
        ),
        (
            "POST",
            "/authentication/login_with_xbox",
            403,
            json!({"errorMessage":"Generic denial"}),
            ErrorCode::AuthProviderDenied,
        ),
        (
            "GET",
            "/entitlements/mcstore",
            200,
            json!({"unexpected":true}),
            ErrorCode::AuthProviderUnavailable,
        ),
    ] {
        let server = mock_provider().await;
        minecraft_chain(&server, 300).await;
        Mock::given(method(verb))
            .and(path(endpoint))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .with_priority(1)
            .expect(1)
            .mount(&server)
            .await;
        let provider = Provider::new(Endpoints::local_fixture(&server.uri()).unwrap()).unwrap();
        assert_eq!(
            provider
                .verify(SecretString::from("fixture-msa-canary"))
                .await
                .err(),
            Some(expected)
        );
    }
    logs.assert_no_secrets(&[
        "fixture-msa-canary",
        "fixture-xbox-canary",
        "fixture-minecraft-canary",
    ]);
}

#[tokio::test]
async fn device_authorization_rejects_an_untrusted_address_and_zero_interval() {
    for (uri, interval) in [
        ("https://fixture.invalid/devicelogin", 1),
        ("https://www.microsoft.com/devicelogin", 0),
    ] {
        let server = mock_provider().await;
        Mock::given(method("POST"))
            .and(path("/devicecode"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "device_code":"fixture-private-device-code", "user_code":"FIXTURE-123",
                "verification_uri":uri, "expires_in":30, "interval":interval
            })))
            .expect(1)
            .mount(&server)
            .await;
        let provider = Provider::new(Endpoints::local_fixture(&server.uri()).unwrap()).unwrap();
        assert_eq!(
            provider.device("fixture").await.err(),
            Some(ErrorCode::AuthDeviceFlowUnavailable)
        );
    }
}

#[tokio::test]
async fn device_polling_reports_a_transport_outage_separately_from_expiry() {
    use std::time::Duration;
    use tokio::io::AsyncWriteExt;

    let server = mock_provider().await;
    mount_device_code(&server, 4, 1).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut endpoints = Endpoints::local_fixture(&server.uri()).unwrap();
    endpoints.token =
        url::Url::parse(&format!("http://{}/token", listener.local_addr().unwrap())).unwrap();
    let provider = Provider::new(endpoints).unwrap();
    let grant = provider.device("fixture").await.unwrap();

    // An accepted connection with an interrupted body avoids OS-dependent connect retries.
    let interrupt_response = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{")
            .await
            .unwrap();
        stream.shutdown().await.unwrap();
        // Drain the request so dropping the socket does not reset the connection.
        let _ = tokio::io::copy(&mut stream, &mut tokio::io::sink()).await;
    };
    let (result, interrupted) = tokio::join!(
        provider.poll_device("fixture", &grant),
        tokio::time::timeout(Duration::from_secs(5), interrupt_response),
    );
    interrupted.expect("the first token poll must receive the interrupted response");
    assert_eq!(result.err(), Some(ErrorCode::NetworkUnavailable));
}

#[tokio::test]
async fn device_polling_reports_expiry_when_no_poll_is_due() {
    let server = mock_provider().await;
    mount_device_code(&server, 1, 2).await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let provider = Provider::new(Endpoints::local_fixture(&server.uri()).unwrap()).unwrap();
    let grant = provider.device("fixture").await.unwrap();
    tokio::time::pause();
    assert_eq!(
        provider.poll_device("fixture", &grant).await.err(),
        Some(ErrorCode::AuthCodeExpired)
    );
}

#[tokio::test]
async fn device_polling_honors_pending_and_slow_down() {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let server = mock_provider().await;
    mount_device_code(&server, 30, 1).await;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(move |_: &wiremock::Request| {
            let mut requests = observed.lock().unwrap();
            requests.push(Instant::now());
            match requests.len() {
                1 => ResponseTemplate::new(400)
                    .set_body_json(json!({"error":"authorization_pending"})),
                2 => ResponseTemplate::new(400).set_body_json(json!({"error":"slow_down"})),
                _ => ResponseTemplate::new(200).set_body_json(json!({
                    "access_token":"fixture-msa-canary", "token_type":"Bearer",
                    "refresh_token":"fixture-refresh-secret-canary"
                })),
            }
        })
        .expect(3)
        .mount(&server)
        .await;
    let provider = Provider::new(Endpoints::local_fixture(&server.uri()).unwrap()).unwrap();
    let grant = provider.device("fixture").await.unwrap();
    let start = Instant::now();
    assert!(provider.poll_device("fixture", &grant).await.is_ok());
    let requests = requests.lock().unwrap();
    assert!(requests[0] - start >= Duration::from_secs(1));
    assert!(requests[1] - requests[0] >= Duration::from_secs(1));
    assert!(requests[2] - requests[1] >= Duration::from_secs(6));
}

async fn mount_device_code(server: &wiremock::MockServer, expires_in: u64, interval: u64) {
    Mock::given(method("POST"))
        .and(path("/devicecode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code":"fixture-private-device-code",
            "user_code":"FIXTURE-123",
            "verification_uri":"https://www.microsoft.com/devicelogin",
            "expires_in":expires_in,
            "interval":interval
        })))
        .expect(1)
        .mount(server)
        .await;
}
