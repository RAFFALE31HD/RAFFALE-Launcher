use serde::{Deserialize, Serialize};

pub const MEMBERSHIP_REVISION: &str = "raffale-membership-revision";
pub const PUBLICATION_REVISION: &str = "raffale-publication-revision";
pub const BINDING_DIGEST: &str = "raffale-binding-digest";

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ContractError {
    #[error("invalid protected document")]
    InvalidDocument,
    #[error("invalid protected binding")]
    InvalidBinding,
    #[error("invalid protected content digest")]
    InvalidDigest,
    #[error("invalid protected signature")]
    InvalidSignature,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecisionRevisions {
    pub membership: u64,
    pub publication: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionRequest {
    pub uuid: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Session {
    pub uuid: String,
    pub bearer: String,
    pub expires_at: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliveryRequest {
    pub binding_digest: String,
    pub file_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliveryGrant {
    pub file_id: String,
    pub url: String,
    pub expires_at: u64,
}

macro_rules! redact_debug {
    ($($record:ident),+ $(,)?) => {
        $(
            impl std::fmt::Debug for $record {
                fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    formatter.debug_struct(stringify!($record)).finish_non_exhaustive()
                }
            }
        )+
    };
}

redact_debug!(SessionRequest, Session, DeliveryRequest, DeliveryGrant);
