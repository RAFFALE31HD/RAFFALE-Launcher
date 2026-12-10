use std::path::Path;

use launcher_core::catalog::{CatalogSource, production_catalog_key};
use url::Url;

use crate::{
    error::{Error, Result},
    workspace::read_input,
};

pub fn source(origin: &Url, test_public_key: Option<&Path>) -> Result<Option<CatalogSource>> {
    public_key(test_public_key)?
        .map(|key| {
            CatalogSource::new(origin.as_str(), &key)
                .map_err(|_| Error::new("Trust", "The configured catalog public key is invalid."))
        })
        .transpose()
}

pub(crate) fn public_key(test_public_key: Option<&Path>) -> Result<Option<String>> {
    if let Some(path) = test_public_key {
        let raw = read_input(path, crate::bundle::SIGNATURE_LIMIT)?;
        let text = std::str::from_utf8(&raw)
            .map_err(|_| Error::new("Trust", "The test public key is invalid."))?;
        let key = if text.starts_with("untrusted comment:") {
            text.lines()
                .nth(1)
                .ok_or_else(|| Error::new("Trust", "The test public key is invalid."))?
        } else {
            text.trim()
        };
        return Ok(Some(key.trim().to_owned()));
    }
    Ok(production_catalog_key().map(str::to_owned))
}
