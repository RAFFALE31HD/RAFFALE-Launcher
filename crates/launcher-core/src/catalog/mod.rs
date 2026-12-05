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
pub use installed::installed_state;
pub use manifest::{
    Archive, Digests, FileHashes, ManagedFile, Manifest, ManifestLoader, Overrides, ServerAddress,
    Side, decode_manifest,
};
pub use publication::{Catalog, Loader, PackEntry, Reference, decode_catalog};
pub use service::{CatalogEvent, CatalogService};
pub use source::CatalogSource;
