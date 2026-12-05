//! Logical request policies and the debug-only loopback transport.

use launcher_core::catalog::{valid_catalog_url, valid_payload_url};
use url::Url;

use crate::error::{Error, Result};

pub const MODRINTH_API: &str = "https://api.modrinth.com/";
pub const CURSEFORGE_API: &str = "https://api.curseforge.com/";

#[derive(Clone, Copy)]
pub(super) enum Service {
    Payload,
    Publication,
    Modrinth,
    CurseForge,
}

impl Service {
    fn allows(self, url: &Url) -> bool {
        if matches!(self, Self::Payload) {
            return valid_payload_url(url.as_str());
        }
        if url.scheme() != "https"
            || url.port_or_known_default() != Some(443)
            || url.username() != ""
            || url.password().is_some()
            || url.fragment().is_some()
            || url.as_str().len() > 2048
        {
            return false;
        }
        match self {
            Self::Publication => {
                url.query().is_none()
                    && url
                        .join("/catalog.json")
                        .is_ok_and(|catalog| valid_catalog_url(&catalog))
            }
            Self::Modrinth => url.as_str().starts_with(MODRINTH_API),
            Self::CurseForge => url.as_str().starts_with(CURSEFORGE_API),
            Self::Payload => unreachable!(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Endpoints {
    fixture: Option<Url>,
}

impl Endpoints {
    #[cfg(debug_assertions)]
    pub(super) fn fixture(origin: Url) -> Result<Self> {
        if origin.scheme() != "http"
            || !matches!(origin.host_str(), Some("127.0.0.1" | "[::1]"))
            || origin.path() != "/"
            || origin.username() != ""
            || origin.password().is_some()
            || origin.query().is_some()
            || origin.fragment().is_some()
            || origin.port() == Some(0)
        {
            return Err(Error::new(
                "Transfer",
                "Use a bare HTTP loopback fixture origin.",
            ));
        }
        Ok(Self {
            fixture: Some(origin),
        })
    }

    pub(super) fn request_url(&self, service: Service, logical: &Url) -> Result<Url> {
        if !service.allows(logical) {
            return Err(Error::new(
                "Transfer",
                "The request is outside the approved origin.",
            ));
        }
        if let Some(mut mapped) = self.fixture.clone() {
            mapped.set_path(logical.path());
            mapped.set_query(logical.query());
            return Ok(mapped);
        }
        Ok(logical.clone())
    }
}
