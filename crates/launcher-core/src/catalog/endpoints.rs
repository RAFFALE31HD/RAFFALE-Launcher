use url::Url;

const FIRST_PARTY: &str = "catalog.launcher.raffale.fr";
pub(super) const CATALOG_URL: &str = "https://catalog.launcher.raffale.fr/catalog.json";

pub(super) fn valid_catalog_url(url: &Url) -> bool {
    clean_https(url)
        && url.host_str() == Some(FIRST_PARTY)
        && url.path().ends_with("/catalog.json")
        && url.query().is_none()
}

pub(super) fn clean_https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

pub(super) fn bound_url(source: &Url, raw: &str, suffix: &str) -> bool {
    raw.len() <= 2048
        && source
            .join(suffix)
            .is_ok_and(|expected| expected.as_str() == raw)
}

pub(crate) fn valid_payload_url(raw: &str) -> bool {
    raw.len() <= 2048
        && Url::parse(raw).is_ok_and(|url| {
            clean_https(&url)
                && matches!(
                    url.host_str(),
                    Some(
                        FIRST_PARTY
                            | "cdn.modrinth.com"
                            | "edge.forgecdn.net"
                            | "mediafilez.forgecdn.net"
                    )
                )
        })
}
