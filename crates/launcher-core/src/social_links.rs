//! Team-maintained social links (FR-005, FR-006, FR-008; data-model.md `SocialLink`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use url::Url;

use crate::error::CoreError;

/// Hosts a social link may point to, including their subdomains (constitution, Principle III).
/// Adding a domain is a reviewed code change.
/// `raffale.fr` is RAFFALE's own domain (e.g. `discord.raffale.fr` redirects to the Discord invite).
pub const ALLOWED_LINK_DOMAINS: [&str; 4] =
    ["twitch.tv", "youtube.com", "instagram.com", "raffale.fr"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Network {
    Twitch,
    Youtube,
    Discord,
    Instagram,
    Other,
}

/// What the UI receives: never the URL (research R11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SocialLinkView {
    pub id: String,
    pub network: Network,
    pub label_key: String,
}

/// A validated entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialLink {
    pub id: String,
    pub network: Network,
    pub label_key: String,
    pub url: Url,
}

/// Why an entry of the configuration was ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    InvalidId,
    DuplicateId,
    InvalidLabelKey,
    InvalidUrl,
    DomainNotAllowed,
}

/// An ignored configuration entry, reported to the caller and logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub index: usize,
    pub id: String,
    pub reason: Rejection,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SocialLinks {
    links: Vec<SocialLink>,
}

const SUPPORTED_SCHEMA_VERSION: u32 = 1;
const EMBEDDED: &str = include_str!("../config/social-links.json");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFile {
    schema_version: u32,
    links: Vec<RawLink>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLink {
    id: String,
    network: Network,
    label_key: String,
    url: String,
}

impl SocialLinks {
    /// The configuration embedded at build time; never fails (invalid content → empty list).
    pub fn embedded() -> Self {
        match Self::parse(EMBEDDED) {
            Ok((links, _)) => links,
            Err(err) => {
                tracing::error!(error = %err, "embedded social links configuration is invalid");
                Self::default()
            }
        }
    }

    /// Parse and validate a configuration, returning the valid links and the rejected entries.
    pub fn parse(json: &str) -> Result<(Self, Vec<Rejected>), CoreError> {
        let raw: RawFile = serde_json::from_str(json)?;
        if raw.schema_version != SUPPORTED_SCHEMA_VERSION {
            return Err(CoreError::Json(serde::de::Error::custom(format!(
                "unsupported social links schemaVersion {}",
                raw.schema_version
            ))));
        }
        let mut links: Vec<SocialLink> = Vec::with_capacity(raw.links.len());
        let mut rejected = Vec::new();
        for (index, entry) in raw.links.into_iter().enumerate() {
            match validate(&entry, &links) {
                Ok(url) => links.push(SocialLink {
                    id: entry.id,
                    network: entry.network,
                    label_key: entry.label_key,
                    url,
                }),
                Err(reason) => {
                    tracing::warn!(index, id = %entry.id, ?reason, "social link ignored");
                    rejected.push(Rejected {
                        index,
                        id: entry.id,
                        reason,
                    });
                }
            }
        }
        Ok((Self { links }, rejected))
    }

    pub fn views(&self) -> Vec<SocialLinkView> {
        self.links
            .iter()
            .map(|l| SocialLinkView {
                id: l.id.clone(),
                network: l.network,
                label_key: l.label_key.clone(),
            })
            .collect()
    }

    /// URL to open for `id`, re-checked against the allowlist right before use.
    pub fn resolve_url(&self, id: &str) -> Result<Url, CoreError> {
        let unknown = || CoreError::SocialLinkUnknown { id: id.to_owned() };
        let link = self.links.iter().find(|l| l.id == id).ok_or_else(unknown)?;
        if is_allowed_link_url(&link.url) {
            Ok(link.url.clone())
        } else {
            tracing::error!(id, "social link outside the allowlist refused at open time");
            Err(unknown())
        }
    }
}

fn validate(entry: &RawLink, accepted: &[SocialLink]) -> Result<Url, Rejection> {
    let id_ok = (1..=32).contains(&entry.id.len())
        && entry
            .id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !id_ok {
        return Err(Rejection::InvalidId);
    }
    if accepted.iter().any(|l| l.id == entry.id) {
        return Err(Rejection::DuplicateId);
    }
    let label_ok = entry.label_key.strip_prefix("social.").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    });
    if !label_ok {
        return Err(Rejection::InvalidLabelKey);
    }
    let url = Url::parse(&entry.url).map_err(|_| Rejection::InvalidUrl)?;
    if !is_allowed_link_url(&url) {
        return Err(Rejection::DomainNotAllowed);
    }
    Ok(url)
}

/// HTTPS, host in [`ALLOWED_LINK_DOMAINS`] (or a subdomain), no credentials, no explicit port.
pub fn is_allowed_link_url(url: &Url) -> bool {
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return false;
    }
    let Some(url::Host::Domain(host)) = url.host() else {
        return false;
    };
    ALLOWED_LINK_DOMAINS.iter().any(|domain| {
        host == *domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    fn config(links: &str) -> String {
        format!(r#"{{ "schemaVersion": 1, "links": [{links}] }}"#)
    }

    fn entry(id: &str, url: &str) -> String {
        format!(
            r#"{{ "id": "{id}", "network": "twitch", "labelKey": "social.{id}", "url": "{url}" }}"#
        )
    }

    fn ids(links: &SocialLinks) -> Vec<String> {
        links.views().into_iter().map(|v| v.id).collect()
    }

    #[test]
    fn valid_entries_keep_their_order() {
        let json = config(
            &[
                entry("b", "https://www.twitch.tv/b"),
                entry("a", "https://youtube.com/@a"),
            ]
            .join(","),
        );
        let (links, rejected) = SocialLinks::parse(&json).unwrap();
        assert_eq!(rejected, Vec::<Rejected>::new());
        assert_eq!(ids(&links), ["b", "a"]);
    }

    #[test]
    fn views_never_contain_the_url() {
        let json = config(&entry("a", "https://twitch.tv/a"));
        let (links, _) = SocialLinks::parse(&json).unwrap();
        let view = serde_json::to_value(&links.views()[0]).unwrap();
        assert_eq!(
            view,
            serde_json::json!({ "id": "a", "network": "twitch", "labelKey": "social.a" })
        );
    }

    #[test]
    fn invalid_entries_are_ignored_with_a_reason() {
        let json = config(&[
            entry("Bad Id", "https://twitch.tv/a"),
            entry("ok", "https://twitch.tv/ok"),
            entry("ok", "https://twitch.tv/dup"),
            r#"{ "id": "lbl", "network": "twitch", "labelKey": "Social.X", "url": "https://twitch.tv/a" }"#
                .to_owned(),
            entry("http", "http://twitch.tv/a"),
            entry("notaurl", "not a url"),
            entry("evil", "https://twitch.tv.evil.com/a"),
        ]
        .join(","));
        let (links, rejected) = SocialLinks::parse(&json).unwrap();
        assert_eq!(ids(&links), ["ok"]);
        let reasons: Vec<Rejection> = rejected.into_iter().map(|r| r.reason).collect();
        assert_eq!(
            reasons,
            [
                Rejection::InvalidId,
                Rejection::DuplicateId,
                Rejection::InvalidLabelKey,
                Rejection::DomainNotAllowed,
                Rejection::InvalidUrl,
                Rejection::DomainNotAllowed,
            ]
        );
    }

    #[test]
    fn allowlist_accepts_domains_and_subdomains() {
        for u in [
            "https://twitch.tv/raffale",
            "https://www.twitch.tv/raffale",
            "https://www.youtube.com/@raffale",
            "https://www.instagram.com/raffale31hd/",
            "https://discord.raffale.fr",
            "https://raffale.fr/",
        ] {
            assert!(is_allowed_link_url(&Url::parse(u).unwrap()), "{u}");
        }
    }

    #[test]
    fn allowlist_rejects_lookalikes_credentials_ports_and_schemes() {
        for u in [
            "https://twitch.tv.evil.com/",
            "https://eviltwitch.tv/",
            "https://evil.com/twitch.tv",
            "https://user@twitch.tv/",
            "https://user:pass@twitch.tv/",
            "https://twitch.tv:8443/",
            "http://twitch.tv/",
            "ftp://twitch.tv/",
            "https://203.0.113.1/",
            "https://youtu.be/abc",
            "https://x.com/raffale",
            "https://discord.gg/abc",
            "https://www.tiktok.com/@raffale",
            "https://evilraffale.fr/",
            "https://raffale.fr.evil.com/",
        ] {
            assert!(!is_allowed_link_url(&Url::parse(u).unwrap()), "{u}");
        }
    }

    #[test]
    fn resolve_url_returns_the_link_and_rechecks_the_allowlist() {
        let json = config(&entry("a", "https://twitch.tv/a"));
        let (mut links, _) = SocialLinks::parse(&json).unwrap();
        assert_eq!(
            links.resolve_url("a").unwrap().as_str(),
            "https://twitch.tv/a"
        );
        assert_eq!(
            links.resolve_url("missing").unwrap_err().code(),
            ErrorCode::SocialLinkUnknown
        );
        // Defense in depth: even a link that bypassed parsing is refused at open time.
        links.links[0].url = Url::parse("https://evil.com/").unwrap();
        assert_eq!(
            links.resolve_url("a").unwrap_err().code(),
            ErrorCode::SocialLinkUnknown
        );
    }

    #[test]
    fn unsupported_schema_version_is_an_error() {
        assert!(SocialLinks::parse(r#"{ "schemaVersion": 2, "links": [] }"#).is_err());
        assert!(SocialLinks::parse("not json").is_err());
    }

    #[test]
    fn embedded_configuration_has_no_invalid_entry() {
        let (_, rejected) =
            SocialLinks::parse(include_str!("../config/social-links.json")).unwrap();
        assert!(rejected.is_empty(), "{rejected:?}");
    }
}
