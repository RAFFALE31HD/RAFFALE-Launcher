//! Shared transport types and validation for restricted access.

pub mod portable_path;
mod publication;
mod wire;

pub use publication::{
    CardDescriptor, FileSide, GameRelease, IndexedVariant, LoaderKind, PrivateIndex,
    PrivateRelease, ProtectedFile, ProtectedManifest, ReleaseBinding, SignedCard, SignedVariant,
    TargetKind, decode_files, decode_manifest, digest, valid_pack_id, valid_version,
    verify_signed_bytes,
};
pub use wire::{
    BINDING_DIGEST, ContractError, DecisionRevisions, DeliveryGrant, DeliveryRequest,
    MEMBERSHIP_REVISION, PUBLICATION_REVISION, Session, SessionRequest,
};
