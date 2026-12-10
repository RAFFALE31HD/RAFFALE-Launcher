use std::collections::BTreeSet;

use access_contract::{DecisionRevisions, IndexedVariant, PrivateRelease, TargetKind};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Membership {
    pub revision: u64,
    pub groups: BTreeSet<String>,
}

impl std::fmt::Debug for Membership {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Membership").finish_non_exhaustive()
    }
}

impl Membership {
    pub fn permits(&self, grants: &BTreeSet<String>) -> bool {
        !self.groups.is_disjoint(grants)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PublicationDecision {
    pub revision: u64,
    pub digest: String,
}

impl std::fmt::Debug for PublicationDecision {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PublicationDecision")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorizationSnapshot {
    pub membership: Membership,
    pub publication: PublicationDecision,
}

impl AuthorizationSnapshot {
    pub const fn revisions(&self) -> DecisionRevisions {
        DecisionRevisions {
            membership: self.membership.revision,
            publication: self.publication.revision,
        }
    }

    pub fn matches(&self, current: &Self) -> bool {
        self == current
    }
}

/// Select a pre-signed variant with exactly the union of the current groups' files.
pub fn select_entitled_variant<'a>(
    release: &'a PrivateRelease,
    membership: &Membership,
) -> Option<&'a IndexedVariant> {
    if release.kind == TargetKind::Restricted && !membership.permits(&release.groups) {
        return None;
    }
    let entitled: BTreeSet<_> = release
        .files
        .iter()
        .filter(|(_, grants)| membership.permits(grants))
        .map(|(id, _)| id)
        .collect();
    if release.kind == TargetKind::Supplement && entitled.is_empty() {
        return None;
    }
    release
        .variants
        .iter()
        .find(|variant| variant.file_ids.iter().eq(entitled.iter().copied()))
}
