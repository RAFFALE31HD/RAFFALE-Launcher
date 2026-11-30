#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Mutex;

use launcher_core::accounts::token_store::{TokenStore, VaultError};
use secrecy::SecretString;

pub const REFRESH_CANARY: &str = "fixture-refresh-secret-canary";
pub const ACCOUNT: &str = "0123456789abcdef0123456789abcdef";

#[derive(Default)]
pub struct Vault {
    values: Mutex<HashMap<String, SecretString>>,
    pub failure: Mutex<Option<VaultError>>,
}

impl TokenStore for Vault {
    fn read(&self, location: &str) -> Result<Option<SecretString>, VaultError> {
        self.check()?;
        Ok(self.values.lock().unwrap().get(location).cloned())
    }

    fn write(&self, location: &str, token: &SecretString) -> Result<(), VaultError> {
        self.check()?;
        self.values
            .lock()
            .unwrap()
            .insert(location.into(), token.clone());
        Ok(())
    }

    fn delete(&self, location: &str) -> Result<(), VaultError> {
        self.check()?;
        self.values.lock().unwrap().remove(location);
        Ok(())
    }
}

impl Vault {
    fn check(&self) -> Result<(), VaultError> {
        self.failure.lock().unwrap().map_or(Ok(()), Err)
    }
}

pub async fn mock_provider() -> wiremock::MockServer {
    wiremock::MockServer::start().await
}

pub async fn minecraft_chain(server: &wiremock::MockServer, expires: u64) {
    use serde_json::json;
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{method, path},
    };
    let responses = [
        (
            "POST",
            "/user/authenticate",
            json!({"Token":"fixture-xbox-canary"}),
        ),
        (
            "POST",
            "/xsts/authorize",
            json!({"Token":"fixture-xsts-canary","DisplayClaims":{"xui":[{"uhs":"fixture-uhs-canary"}]}}),
        ),
        (
            "POST",
            "/authentication/login_with_xbox",
            json!({"access_token":"fixture-minecraft-canary","expires_in":expires}),
        ),
        (
            "GET",
            "/entitlements/mcstore",
            json!({"items":[{"name":"product_minecraft"}]}),
        ),
        (
            "GET",
            "/minecraft/profile",
            json!({"id":ACCOUNT,"name":"Player","skins":[]}),
        ),
    ];
    for (verb, endpoint, value) in responses {
        Mock::given(method(verb))
            .and(path(endpoint))
            .respond_with(ResponseTemplate::new(200).set_body_json(value))
            .mount(server)
            .await;
    }
}

pub async fn eventually(mut check: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !check().await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the expected checkpoint was not reached");
}

#[derive(Clone, Default)]
pub struct LogCapture(std::sync::Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogCapture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl LogCapture {
    pub fn install() -> Self {
        static CAPTURE: std::sync::OnceLock<LogCapture> = std::sync::OnceLock::new();
        CAPTURE
            .get_or_init(|| {
                let capture = Self::default();
                let writer = capture.clone();
                let subscriber = tracing_subscriber::fmt()
                    .with_ansi(false)
                    .with_max_level(tracing::Level::INFO)
                    .with_writer(move || writer.clone())
                    .finish();
                tracing::subscriber::set_global_default(subscriber).unwrap();
                capture
            })
            .clone()
    }

    pub fn assert_contains(&self, message: &str) {
        let bytes = self.0.lock().unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains(message));
    }

    pub fn assert_no_secrets(&self, secrets: &[&str]) {
        let bytes = self.0.lock().unwrap();
        let logs = String::from_utf8_lossy(&bytes);
        for secret in secrets {
            assert!(
                !logs.contains(secret),
                "a credential canary reached the launcher logs"
            );
        }
    }
}
