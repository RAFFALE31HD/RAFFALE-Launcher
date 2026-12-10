use std::collections::{BTreeSet, HashMap};

use aws_sdk_dynamodb::{
    Client,
    operation::{put_item::PutItemError, update_item::UpdateItemError},
    types::{AttributeValue, Get, TransactGetItem},
};

use crate::{
    authorization::{AuthorizationSnapshot, Membership, PublicationDecision},
    http::SourceAdmission,
    membership::{MembershipEdit, MembershipWriteError, MembershipWriter},
    proof::Clock,
    rate_limit::{Admission, AdmissionKey, AdmissionPolicy, RateLimitError, VerifiedAdmission},
    store::{AccessSession, Digest, SessionStore, StoreError as SessionStoreError},
};

const KEY: &str = "pk";
const REVISION: &str = "revision";
const GROUPS: &str = "groups";
const DIGEST: &str = "digest";
const PUBLICATION_KEY: &str = "publication#active";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    Unavailable,
}

#[derive(Clone)]
pub struct DynamoAuthorizationStore {
    client: Client,
    table: String,
}

#[derive(Debug)]
pub struct DynamoAdmission<C> {
    store: DynamoAuthorizationStore,
    clock: C,
    global: AdmissionPolicy,
    ip: AdmissionPolicy,
    uuid: AdmissionPolicy,
}

impl<C: Clock> DynamoAdmission<C> {
    pub const fn new(
        store: DynamoAuthorizationStore,
        clock: C,
        global: AdmissionPolicy,
        ip: AdmissionPolicy,
        uuid: AdmissionPolicy,
    ) -> Self {
        Self {
            store,
            clock,
            global,
            ip,
            uuid,
        }
    }
}

impl<C: Clock> VerifiedAdmission for DynamoAdmission<C> {
    async fn admit_verified_uuid(&self, uuid: &str) -> Result<(), RateLimitError> {
        self.store
            .admit(&Admission::for_request(
                &AdmissionKey::Uuid(uuid),
                self.uuid,
                self.clock.now(),
            )?)
            .await
    }
}

impl<C: Clock> SourceAdmission for DynamoAdmission<C> {
    async fn admit(&self, source: std::net::IpAddr) -> Result<(), RateLimitError> {
        let now = self.clock.now();
        self.store
            .admit(&Admission::for_request(
                &AdmissionKey::Ip(source),
                self.ip,
                now,
            )?)
            .await?;
        self.store
            .admit(&Admission::for_request(
                &AdmissionKey::Global,
                self.global,
                now,
            )?)
            .await
    }
}

impl std::fmt::Debug for DynamoAuthorizationStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DynamoAuthorizationStore")
            .finish_non_exhaustive()
    }
}

impl SessionStore for DynamoAuthorizationStore {
    async fn insert_session(
        &self,
        digest: Digest,
        session: AccessSession,
    ) -> Result<(), SessionStoreError> {
        self.client
            .put_item()
            .table_name(&self.table)
            .item(KEY, AttributeValue::S(session_key(&digest)))
            .item("uuid", AttributeValue::S(session.uuid))
            .item(
                "issued_at",
                AttributeValue::N(session.issued_at.to_string()),
            )
            .item(
                "expires_at",
                AttributeValue::N(session.expires_at.to_string()),
            )
            .condition_expression("attribute_not_exists(pk)")
            .send()
            .await
            .map_err(|error| {
                if error
                    .as_service_error()
                    .is_some_and(PutItemError::is_conditional_check_failed_exception)
                {
                    SessionStoreError::Conflict
                } else {
                    SessionStoreError::Unavailable
                }
            })?;
        Ok(())
    }

    async fn find_session(
        &self,
        digest: Digest,
    ) -> Result<Option<AccessSession>, SessionStoreError> {
        let response = self
            .client
            .get_item()
            .table_name(&self.table)
            .key(KEY, AttributeValue::S(session_key(&digest)))
            .consistent_read(true)
            .send()
            .await
            .map_err(|_| SessionStoreError::Unavailable)?;
        response
            .item()
            .map(|item| {
                Ok(AccessSession {
                    uuid: session_field(item, "uuid")?
                        .as_s()
                        .map_err(|_| SessionStoreError::Unavailable)?
                        .clone(),
                    issued_at: session_timestamp(item, "issued_at")?,
                    expires_at: session_timestamp(item, "expires_at")?,
                })
            })
            .transpose()
    }
}

fn session_field<'a>(
    item: &'a HashMap<String, AttributeValue>,
    name: &str,
) -> Result<&'a AttributeValue, SessionStoreError> {
    item.get(name).ok_or(SessionStoreError::Unavailable)
}

fn session_timestamp(
    item: &HashMap<String, AttributeValue>,
    name: &str,
) -> Result<u64, SessionStoreError> {
    session_field(item, name)?
        .as_n()
        .ok()
        .and_then(|value| value.parse().ok())
        .ok_or(SessionStoreError::Unavailable)
}

fn session_key(digest: &Digest) -> String {
    use std::fmt::Write as _;
    let mut key = String::from("session#");
    for byte in digest {
        write!(&mut key, "{byte:02x}").expect("writing into a string cannot fail");
    }
    key
}

impl DynamoAuthorizationStore {
    pub fn new(client: Client, table: String) -> Self {
        Self { client, table }
    }

    /// Read the membership and active publication together in one transaction.
    pub async fn snapshot(&self, verified_uuid: &str) -> Result<AuthorizationSnapshot, StoreError> {
        let response = self
            .client
            .transact_get_items()
            .transact_items(self.read_item(member_key(verified_uuid))?)
            .transact_items(self.read_item(PUBLICATION_KEY.into())?)
            .send()
            .await
            .map_err(|_| StoreError::Unavailable)?;
        let [membership, publication] = response.responses() else {
            return Err(StoreError::Unavailable);
        };
        let membership = membership
            .item()
            .map(decode_membership)
            .transpose()?
            .unwrap_or_default();
        let publication = publication.item().ok_or(StoreError::Unavailable)?;
        let revision = read_revision(publication)?;
        let digest = publication
            .get(DIGEST)
            .and_then(|item| item.as_s().ok())
            .filter(|value| {
                value.len() == 128
                    && value
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            })
            .ok_or(StoreError::Unavailable)?
            .clone();
        Ok(AuthorizationSnapshot {
            membership,
            publication: PublicationDecision { revision, digest },
        })
    }

    fn read_item(&self, key: String) -> Result<TransactGetItem, StoreError> {
        let get = Get::builder()
            .table_name(&self.table)
            .key(KEY, AttributeValue::S(key))
            .build()
            .map_err(|_| StoreError::Unavailable)?;
        Ok(TransactGetItem::builder().get(get).build())
    }

    pub async fn admit(&self, admission: &Admission) -> Result<(), RateLimitError> {
        self.client
            .update_item()
            .table_name(&self.table)
            .key(KEY, AttributeValue::S(admission.storage_key().to_owned()))
            .condition_expression("attribute_not_exists(request_count) OR request_count < :limit")
            .update_expression("SET expires_at = :expiry ADD request_count :one")
            .expression_attribute_values(":limit", AttributeValue::N(admission.limit().to_string()))
            .expression_attribute_values(
                ":expiry",
                AttributeValue::N(admission.expires_at().to_string()),
            )
            .expression_attribute_values(":one", AttributeValue::N("1".into()))
            .send()
            .await
            .map_err(|error| {
                if error
                    .as_service_error()
                    .is_some_and(UpdateItemError::is_conditional_check_failed_exception)
                {
                    RateLimitError::Limited
                } else {
                    RateLimitError::Unavailable
                }
            })?;
        Ok(())
    }
}

/// A membership operator only needs conditional `PutItem` access to membership rows.
pub struct DynamoMembershipWriter {
    client: Client,
    table: String,
}

impl DynamoMembershipWriter {
    pub fn new(client: Client, table: String) -> Self {
        Self { client, table }
    }
}

impl std::fmt::Debug for DynamoMembershipWriter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DynamoMembershipWriter")
            .finish_non_exhaustive()
    }
}

impl MembershipWriter for DynamoMembershipWriter {
    async fn replace(&self, edit: &MembershipEdit) -> Result<(), MembershipWriteError> {
        let mut request = self
            .client
            .put_item()
            .table_name(&self.table)
            .item(KEY, AttributeValue::S(member_key(edit.uuid())))
            .item(
                REVISION,
                AttributeValue::N(edit.next_revision().to_string()),
            );
        if !edit.groups().is_empty() {
            request = request.item(
                GROUPS,
                AttributeValue::Ss(edit.groups().iter().cloned().collect()),
            );
        }
        request = if edit.expected_revision() == 0 {
            request.condition_expression("attribute_not_exists(pk)")
        } else {
            request
                .condition_expression("#rev = :expected")
                .expression_attribute_names("#rev", REVISION)
                .expression_attribute_values(
                    ":expected",
                    AttributeValue::N(edit.expected_revision().to_string()),
                )
        };
        request.send().await.map_err(|error| {
            if error
                .as_service_error()
                .is_some_and(PutItemError::is_conditional_check_failed_exception)
            {
                MembershipWriteError::StaleRevision
            } else {
                MembershipWriteError::Unavailable
            }
        })?;
        Ok(())
    }
}

fn member_key(verified_uuid: &str) -> String {
    format!("membership#{verified_uuid}")
}

fn read_revision(item: &HashMap<String, AttributeValue>) -> Result<u64, StoreError> {
    item.get(REVISION)
        .and_then(|value| value.as_n().ok())
        .and_then(|value| value.parse().ok())
        .filter(|revision| *revision > 0)
        .ok_or(StoreError::Unavailable)
}

fn decode_membership(item: &HashMap<String, AttributeValue>) -> Result<Membership, StoreError> {
    let revision = read_revision(item)?;
    let groups = match item.get(GROUPS) {
        Some(value) => value
            .as_ss()
            .map_err(|_| StoreError::Unavailable)?
            .iter()
            .cloned()
            .collect(),
        None => BTreeSet::new(),
    };
    Ok(Membership { revision, groups })
}
