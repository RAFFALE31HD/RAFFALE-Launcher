//! Coordinate independently reviewed public and protected pointer changes.

use std::future::Future;

use crate::{
    bundle::sha256,
    diff::private_review_digest,
    error::Result,
    protected::{ProtectedCandidate, private_error},
};

const JOURNAL: &str = "control/paired-activation.json";
const JOURNAL_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationSide {
    Public,
    Private,
}

pub struct PairedPublication<'a> {
    pub public_catalog: &'a [u8],
    pub previous_public_digest: Option<&'a str>,
    pub expected_public_review: &'a str,
    pub private: &'a ProtectedCandidate,
    pub previous_private: Option<&'a ProtectedCandidate>,
}

impl std::fmt::Debug for PairedPublication<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PairedPublication")
            .finish_non_exhaustive()
    }
}

pub trait CoordinatedPublisher {
    fn read_active(&self, side: PublicationSide) -> impl Future<Output = Result<Option<String>>>;
    fn verify_staged(&self, pair: &PairedPublication<'_>) -> impl Future<Output = Result<()>>;
    fn activate(
        &self,
        side: PublicationSide,
        expected: Option<&str>,
        next: &str,
    ) -> impl Future<Output = Result<()>>;
    fn verify_active(&self, pair: &PairedPublication<'_>) -> impl Future<Output = Result<()>>;
}

/// Verify both reviews and staged inventories before either conditional activation.
/// The private journal binds a retry to the same approved pair. Hosted pointers
/// supply the progress checkpoints after interruption.
pub async fn activate_pair(
    pair: &PairedPublication<'_>,
    target: &impl CoordinatedPublisher,
    approved_public: &str,
    approved_private: &str,
) -> Result<()> {
    let expected_private = private_review_digest(
        pair.private,
        pair.previous_private,
        pair.expected_public_review,
    )?;
    if !pair.private.matches_public_catalog(pair.public_catalog)
        || approved_public != pair.expected_public_review
        || approved_private != expected_private
    {
        return Err(private_error(
            "Both approvals must match the staged candidates.",
        ));
    }

    let safe_failure = |_| private_error("The coordinated publication is pending verification.");
    let public_digest = sha256(pair.public_catalog);
    let sides = [
        (
            PublicationSide::Public,
            pair.previous_public_digest,
            public_digest.as_str(),
        ),
        (
            PublicationSide::Private,
            pair.previous_private.map(ProtectedCandidate::index_digest),
            pair.private.index_digest(),
        ),
    ];
    let workspace = &pair.private.workspace;
    let journal = serde_json::to_vec(&("paired-activation-v1", approved_public, approved_private))
        .map_err(|_| private_error("Could not encode the activation journal."))?;
    let previous = workspace.optional_read(JOURNAL, JOURNAL_LIMIT)?;
    if previous.as_ref().is_some_and(|bytes| *bytes != journal) {
        return Err(private_error(
            "A different coordinated publication is pending.",
        ));
    }

    target.verify_staged(pair).await.map_err(safe_failure)?;
    let mut already_active = [false; 2];
    for (idx, (side, baseline, candidate)) in sides.iter().enumerate() {
        let active = target.read_active(*side).await.map_err(safe_failure)?;
        already_active[idx] = active.as_deref() == Some(candidate);
        if active.as_deref() != *baseline && !(previous.is_some() && already_active[idx]) {
            return Err(private_error(
                "A publication target changed. Recheck the baseline.",
            ));
        }
    }
    if previous.is_none() {
        workspace.write(JOURNAL, &journal)?;
    }
    for (idx, (side, baseline, candidate)) in sides.iter().enumerate() {
        if !already_active[idx] {
            target
                .activate(*side, *baseline, candidate)
                .await
                .map_err(safe_failure)?;
        }
    }
    for (side, _, candidate) in sides {
        if target
            .read_active(side)
            .await
            .map_err(safe_failure)?
            .as_deref()
            != Some(candidate)
        {
            return Err(private_error("The paired publication readback is pending."));
        }
    }
    target.verify_active(pair).await.map_err(safe_failure)
}
