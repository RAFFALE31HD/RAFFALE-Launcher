//! The configured service origin and relative routes used by the desktop client.

use url::Url;

use crate::error::AccessError;

pub(super) const SESSION: &str = "/v1/session";
pub(super) const CATALOG: &str = "/v1/catalog";
pub(super) const DELIVERY: &str = "/v1/delivery";
pub(super) const RELEASE_ORIGIN: Option<&str> = option_env!("RAFFALE_ACCESS_API_URL");

pub(super) fn origin(configured: &str, local_fixture: bool) -> Result<Url, AccessError> {
    let authority = configured
        .split_once("://")
        .map(|(_, value)| value.strip_suffix('/').unwrap_or(value))
        .ok_or(AccessError::OriginInvalid)?;
    if authority.contains(['/', '\\', '@', '?', '#']) || authority.chars().any(char::is_whitespace)
    {
        return Err(AccessError::OriginInvalid);
    }
    let endpoint = Url::parse(configured).map_err(|_| AccessError::OriginInvalid)?;
    let scheme_ok = if local_fixture {
        endpoint.scheme() == "http"
            && matches!(endpoint.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
    } else {
        endpoint.scheme() == "https"
    };
    if !scheme_ok
        || !endpoint.has_host()
        || endpoint.path() != "/"
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
    {
        return Err(AccessError::OriginInvalid);
    }
    Ok(endpoint)
}

pub(super) fn pack(id: &str, version: &str, suffix: &str) -> String {
    format!("/v1/packs/{id}/{version}{suffix}")
}
