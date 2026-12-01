use std::time::Duration;

use launcher_core::accounts::loopback::BrowserCallback;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[tokio::test]
async fn matching_callback_consumes_only_one_result() {
    let callback = BrowserCallback::bind().await.unwrap();
    let address = callback.redirect().socket_addrs(|| None).unwrap()[0];
    let wait = tokio::spawn(callback.receive("expected".into(), "Completion text".into()));
    for (request_path, host) in [
        (
            "/oauth/callback?code=ignored&state=wrong",
            address.to_string(),
        ),
        ("/other?code=ignored&state=expected", address.to_string()),
        (
            "/oauth/callback?code=ignored&state=expected",
            "invalid.host".into(),
        ),
        (
            "/oauth/callback?code=ignored&state=expected&state=expected",
            address.to_string(),
        ),
    ] {
        let mut invalid = TcpStream::connect(address).await.unwrap();
        invalid
            .write_all(format!("GET {request_path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut response = Vec::new();
        invalid.read_to_end(&mut response).await.unwrap();
        assert!(String::from_utf8_lossy(&response).starts_with("HTTP/1.1 400"));
    }
    let mut valid = TcpStream::connect(address).await.unwrap();
    valid
        .write_all(
            format!(
                "GET /oauth/callback?code=canary&state=expected HTTP/1.1\r\nHost: {address}\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    valid.read_to_end(&mut response).await.unwrap();
    let response = String::from_utf8_lossy(&response);
    assert!(response.contains("Completion text"));
    assert!(!response.contains("canary"));
    assert!(wait.await.unwrap().is_ok());
    assert!(TcpStream::connect(address).await.is_err());
}

#[tokio::test]
async fn cancelling_wait_closes_listener() {
    let callback = BrowserCallback::bind().await.unwrap();
    let address = callback.redirect().socket_addrs(|| None).unwrap()[0];
    assert!(
        tokio::time::timeout(
            Duration::from_millis(10),
            callback.receive("state".into(), String::new())
        )
        .await
        .is_err()
    );
    assert!(TcpStream::connect(address).await.is_err());
}

#[tokio::test]
async fn a_terminal_oauth_error_is_consumed_without_echoing_the_response() {
    use launcher_core::error::ErrorCode;

    let callback = BrowserCallback::bind().await.unwrap();
    let address = callback.redirect().socket_addrs(|| None).unwrap()[0];
    let wait = tokio::spawn(callback.receive("expected".into(), "Completion text".into()));
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream
        .write_all(format!(
            "GET /oauth/callback?state=expected&error=access_denied&error_description=canary HTTP/1.1\r\nHost: {address}\r\n\r\n"
        ).as_bytes())
        .await
        .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let response = String::from_utf8_lossy(&response);
    assert!(response.contains("Completion text"));
    assert!(!response.contains("canary"));
    assert_eq!(
        wait.await.unwrap().err(),
        Some(ErrorCode::AuthProviderDenied)
    );
    assert!(TcpStream::connect(address).await.is_err());
}
