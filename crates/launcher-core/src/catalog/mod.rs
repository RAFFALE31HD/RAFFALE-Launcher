//! Verified public modpack publications.

mod cache;
mod cover;
pub(crate) mod endpoints;
mod installed;
mod manifest;
mod portable_path;
mod preferences;
mod publication;
mod service;
mod source;

pub use crate::ipc_types::{CatalogFreshness, LocalState};
pub use cover::normalize_cover;
pub use endpoints::{valid_catalog_url, valid_payload_url};
pub use installed::installed_state;
pub use manifest::{
    Archive, Digests, FileHashes, ManagedFile, Manifest, ManifestLoader, Overrides, ServerAddress,
    Side, decode_manifest, validate_manifest_binding,
};
pub use portable_path::valid_destination;
pub use publication::{
    Catalog, Loader, PackEntry, Reference, decode_catalog, valid_pack_id, valid_version,
};
pub use service::{CatalogEvent, CatalogService};
pub use source::{CatalogSource, production_catalog_key};
