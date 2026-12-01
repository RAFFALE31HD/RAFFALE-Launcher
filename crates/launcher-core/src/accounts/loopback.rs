//! Single-use browser callback scoped to the ephemeral IPv4 loopback port.

use std::time::Duration;

use oauth2::{AuthorizationCode, CsrfToken};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

use super::endpoints::CALLBACK_PATH;
use crate::error::ErrorCode;

const MAX_HEADERS: usize = 8192;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct BrowserCallback {
    listener: TcpListener,
    redirect: Url,
}

impl BrowserCallback {
    pub async fn bind() -> Result<Self, ErrorCode> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| ErrorCode::AuthDeviceFlowUnavailable)?;
        let addr = listener.local_addr().map_err(|_| ErrorCode::Internal)?;
        let redirect = Url::parse(&format!("http://{addr}{CALLBACK_PATH}"))
            .map_err(|_| ErrorCode::Internal)?;
        Ok(Self { listener, redirect })
    }

    pub fn redirect(&self) -> &Url {
        &self.redirect
    }

    /// Dropping this future also drops the listener. Its caller owns the overall deadline.
    pub async fn receive(
        self,
        state: String,
        completion: String,
    ) -> Result<AuthorizationCode, ErrorCode> {
        let expected = CsrfToken::new(state);
        let addr = self
            .listener
            .local_addr()
            .map_err(|_| ErrorCode::Internal)?
            .to_string();
        loop {
            let (mut socket, _) = self
                .listener
                .accept()
                .await
                .map_err(|_| ErrorCode::AuthDeviceFlowUnavailable)?;
            let request = tokio::time::timeout(CONNECTION_TIMEOUT, read_request(&mut socket)).await;
            let result = match request {
                Ok(Some(bytes)) => parse_request(&bytes, &addr, &expected),
                _ => None,
            };
            let (status, body) = match &result {
                Some(_) => ("200 OK", completion.as_str()),
                None => ("400 Bad Request", ""),
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = tokio::time::timeout(CONNECTION_TIMEOUT, socket.write_all(response.as_bytes()))
                .await;
            if let Some(result) = result {
                return result;
            }
        }
    }
}

async fn read_request(socket: &mut TcpStream) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(MAX_HEADERS);
    let mut buf = [0u8; 512];
    loop {
        let size = socket.read(&mut buf).await.ok()?;
        if size == 0 || bytes.len() + size > MAX_HEADERS {
            return None;
        }
        bytes.extend_from_slice(&buf[..size]);
        if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
            return Some(bytes);
        }
    }
}

fn parse_request(
    bytes: &[u8],
    addr: &str,
    expected: &CsrfToken,
) -> Option<Result<AuthorizationCode, ErrorCode>> {
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut request = httparse::Request::new(&mut headers);
    if !request.parse(bytes).ok()?.is_complete()
        || request.method != Some("GET")
        || request.version != Some(1)
    {
        return None;
    }
    let mut hosts = request
        .headers
        .iter()
        .filter(|h| h.name.eq_ignore_ascii_case("Host"));
    if hosts.next()?.value != addr.as_bytes() || hosts.next().is_some() {
        return None;
    }
    let (path, query) = request.path?.split_once('?')?;
    if path != CALLBACK_PATH {
        return None;
    }
    let mut state = None;
    let mut code = None;
    let mut error = None;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let target = match key.as_ref() {
            "state" => &mut state,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if value.is_empty() || target.replace(value.into_owned()).is_some() {
            return None;
        }
    }
    if &CsrfToken::new(state?) != expected {
        return None;
    }
    match (code, error) {
        (Some(code), None) => Some(Ok(AuthorizationCode::new(code))),
        (None, Some(_)) => Some(Err(ErrorCode::AuthProviderDenied)),
        _ => None,
    }
}
