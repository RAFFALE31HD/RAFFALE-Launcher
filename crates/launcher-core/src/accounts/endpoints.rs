//! Production authentication endpoints and explicit loopback fixtures.

use url::Url;

use crate::error::ErrorCode;

pub const AUTHORIZE_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize";
pub const CALLBACK_PATH: &str = "/oauth/callback";
pub const XBOX_RELYING_PARTY: &str = "rp://api.minecraftservices.com/";

#[derive(Clone, Debug)]
pub struct Endpoints {
    pub authorize: Url,
    pub token: Url,
    pub device: Url,
    pub xbox: Url,
    pub xsts: Url,
    pub login: Url,
    pub entitlements: Url,
    pub profile: Url,
    pub textures: Url,
}

impl Endpoints {
    pub fn production() -> Self {
        let parse = |s: &str| Url::parse(s).expect("fixed endpoint URL");
        Self {
            authorize: parse(AUTHORIZE_URL),
            token: parse("https://login.microsoftonline.com/consumers/oauth2/v2.0/token"),
            device: parse("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode"),
            xbox: parse("https://user.auth.xboxlive.com/user/authenticate"),
            xsts: parse("https://xsts.auth.xboxlive.com/xsts/authorize"),
            login: parse("https://api.minecraftservices.com/authentication/login_with_xbox"),
            entitlements: parse("https://api.minecraftservices.com/entitlements/mcstore"),
            profile: parse("https://api.minecraftservices.com/minecraft/profile"),
            textures: parse("https://textures.minecraft.net/texture/"),
        }
    }

    /// Explicit fixture injection. Production callers always use the fixed endpoints.
    pub fn local_fixture(base: &str) -> Result<Self, ErrorCode> {
        let base = Url::parse(base).map_err(|_| ErrorCode::Internal)?;
        if base.scheme() != "http"
            || base.host_str() != Some("127.0.0.1")
            || !base.username().is_empty()
            || base.password().is_some()
        {
            return Err(ErrorCode::Internal);
        }
        let at = |path| base.join(path).expect("fixed endpoint path");
        Ok(Self {
            authorize: at("/authorize"),
            token: at("/token"),
            device: at("/devicecode"),
            xbox: at("/user/authenticate"),
            xsts: at("/xsts/authorize"),
            login: at("/authentication/login_with_xbox"),
            entitlements: at("/entitlements/mcstore"),
            profile: at("/minecraft/profile"),
            textures: at("/texture/"),
        })
    }
}

pub fn resolve_client_id(
    runtime: Option<&str>,
    compiled: Option<&str>,
) -> Result<String, ErrorCode> {
    runtime
        .or(compiled)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or(ErrorCode::ClientIdMissing)
}

pub fn configured_client_id() -> Result<String, ErrorCode> {
    let runtime = std::env::var("RAFFALE_MSA_CLIENT_ID").ok();
    resolve_client_id(runtime.as_deref(), option_env!("RAFFALE_MSA_CLIENT_ID"))
}

pub fn is_browser_authorization_url(url: &Url) -> bool {
    let mut base = url.clone();
    base.set_query(None);
    base.as_str() == AUTHORIZE_URL
}
