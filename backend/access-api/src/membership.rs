//! Operator-only membership changes with revision checks and redacted audit records.

use std::{
    collections::BTreeSet,
    fmt::{self, Write as _},
    future::Future,
    io,
};

use serde::Serialize;

use crate::{proof::Entropy, session::canonical_uuid};

pub struct MembershipEdit {
    uuid: String,
    expected_revision: u64,
    groups: BTreeSet<String>,
}

impl MembershipEdit {
    /// Replace the full membership. An empty set revokes all groups.
    pub fn new(
        uuid: &str,
        expected_revision: u64,
        groups: BTreeSet<String>,
    ) -> Result<Self, EditError> {
        let uuid = canonical_uuid(uuid).ok_or(EditError::InvalidInput)?;
        if expected_revision == u64::MAX
            || groups
                .iter()
                .any(|group| group.trim().is_empty() || group.chars().any(char::is_control))
        {
            return Err(EditError::InvalidInput);
        }
        Ok(Self {
            uuid,
            expected_revision,
            groups,
        })
    }

    pub fn uuid(&self) -> &str {
        &self.uuid
    }

    pub const fn expected_revision(&self) -> u64 {
        self.expected_revision
    }

    pub const fn next_revision(&self) -> u64 {
        self.expected_revision + 1
    }

    pub const fn groups(&self) -> &BTreeSet<String> {
        &self.groups
    }
}

impl fmt::Debug for MembershipEdit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MembershipEdit")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MembershipWriteError {
    StaleRevision,
    Unavailable,
}

pub trait MembershipWriter: Send + Sync {
    /// Atomically compare the revision and replace the groups. Keep an empty row as a tombstone.
    fn replace(
        &self,
        edit: &MembershipEdit,
    ) -> impl Future<Output = Result<(), MembershipWriteError>> + Send;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    InvalidInput,
    StaleRevision,
    Unavailable,
    AuditUnavailable,
}

#[derive(Serialize)]
pub struct AuditEvent<'a> {
    actor: &'a str,
    correlation: &'a str,
    outcome: AuditOutcome,
}

impl fmt::Debug for AuditEvent<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("AuditEvent").finish_non_exhaustive()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum AuditOutcome {
    Attempted,
    Applied,
    StaleRevision,
    Unavailable,
}

/// Record the attempt before any write. If completion auditing fails, the attempt remains
/// available for reconciliation and the caller receives an error even if the edit applied.
pub async fn apply_membership_edit(
    writer: &impl MembershipWriter,
    edit: &MembershipEdit,
    actor: &str,
    entropy: &impl Entropy,
    mut audit: impl FnMut(&AuditEvent<'_>) -> io::Result<()>,
) -> Result<u64, EditError> {
    if actor.is_empty()
        || actor.len() > 256
        || !actor.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'-' | b'_' | b'.' | b':' | b'/' | b'@' | b'+' | b'=' | b','
                )
        })
    {
        return Err(EditError::InvalidInput);
    }
    let mut random = [0_u8; 16];
    entropy
        .fill(&mut random)
        .map_err(|_| EditError::AuditUnavailable)?;
    let mut correlation = String::with_capacity(random.len() * 2);
    for byte in random {
        write!(&mut correlation, "{byte:02x}").expect("writing into a string cannot fail");
    }
    let mut record = |outcome| {
        audit(&AuditEvent {
            actor,
            correlation: &correlation,
            outcome,
        })
        .map_err(|_| EditError::AuditUnavailable)
    };
    record(AuditOutcome::Attempted)?;
    let (outcome, result) = match writer.replace(edit).await {
        Ok(()) => (AuditOutcome::Applied, Ok(edit.next_revision())),
        Err(MembershipWriteError::StaleRevision) => {
            (AuditOutcome::StaleRevision, Err(EditError::StaleRevision))
        }
        Err(MembershipWriteError::Unavailable) => {
            (AuditOutcome::Unavailable, Err(EditError::Unavailable))
        }
    };
    record(outcome)?;
    result
}
