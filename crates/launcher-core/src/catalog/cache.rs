use std::{fs, io::Read, path::Path};

use serde::{Deserialize, Serialize};

use super::source::{CatalogSource, Publication, opaque_tag};
use crate::{error::ErrorCode, fsutil::write_atomic};

const CACHE_LIMIT: u64 = 7 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope {
    schema_version: u32,
    source_url: String,
    key_fingerprint: String,
    body: String,
    signature: String,
    etag: Option<String>,
}

pub(super) fn load(path: &Path, source: &CatalogSource) -> Option<Publication> {
    let mut buf = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(CACHE_LIMIT + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > CACHE_LIMIT {
        return None;
    }
    let saved: Envelope = serde_json::from_slice(&buf).ok()?;
    if saved.schema_version != 1
        || saved.source_url != source.url().as_str()
        || saved.key_fingerprint != source.key_fingerprint
    {
        return None;
    }
    let catalog = source
        .verify_catalog(saved.body.as_bytes(), saved.signature.as_bytes())
        .ok()?;
    Some(Publication {
        catalog,
        body: saved.body,
        signature: saved.signature,
        etag: saved.etag.filter(|tag| opaque_tag(tag).is_some()),
    })
}

pub(super) fn save(
    path: &Path,
    source: &CatalogSource,
    publication: &Publication,
) -> Result<(), ErrorCode> {
    let record = Envelope {
        schema_version: 1,
        source_url: source.url().to_string(),
        key_fingerprint: source.key_fingerprint.clone(),
        body: publication.body.clone(),
        signature: publication.signature.clone(),
        etag: publication.etag.clone(),
    };
    let error = ErrorCode::CatalogCacheUnavailable;
    let bytes = serde_json::to_vec(&record).map_err(|_| error)?;
    write_atomic(path, &bytes).map_err(|_| error)
}
