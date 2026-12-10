use std::collections::BTreeSet;

use access_api::{
    authorization::{
        AuthorizationSnapshot, Membership, PublicationDecision, select_entitled_variant,
    },
    rate_limit::{Admission, AdmissionKey, AdmissionPolicy, RateLimitError},
};
use access_contract::{IndexedVariant, PrivateRelease, ReleaseBinding, TargetKind};

#[test]
fn a_membership_or_publication_change_invalidates_the_decision() {
    let original = AuthorizationSnapshot {
        membership: Membership {
            revision: 1,
            groups: BTreeSet::from(["staff".to_owned()]),
        },
        publication: PublicationDecision {
            revision: 1,
            digest: "a".repeat(128),
        },
    };
    let mut current = original.clone();
    assert!(original.matches(&current));
    assert!(
        original
            .membership
            .permits(&BTreeSet::from(["staff".into(), "dev".into()]))
    );
    current.membership.revision += 1;
    current.membership.groups.clear();
    assert!(!original.matches(&current));
    assert!(
        !current
            .membership
            .permits(&BTreeSet::from(["staff".into()]))
    );
    current = original.clone();
    current.publication.revision += 1;
    assert!(!original.matches(&current));
}

#[test]
fn admission_windows_are_bounded_and_namespace_keys_do_not_collide() {
    let policy = AdmissionPolicy::new(2, 60).unwrap();
    let key = AdmissionKey::Ip("::1".parse().unwrap());
    let first = Admission::for_request(&key, policy, 59).unwrap();
    let next = Admission::for_request(&key, policy, 60).unwrap();
    assert_ne!(first.storage_key(), next.storage_key());
    assert_ne!(
        first.storage_key(),
        Admission::for_request(&AdmissionKey::Uuid("::1"), policy, 59)
            .unwrap()
            .storage_key()
    );
    assert_eq!(first.expires_at(), 60);
    assert_eq!(first.limit(), 2);
    assert_eq!(
        AdmissionPolicy::new(0, 60),
        Err(RateLimitError::InvalidPolicy)
    );
}

#[test]
fn selects_only_the_exact_union_of_files_for_current_membership() {
    let binding = ReleaseBinding {
        kind: TargetKind::Restricted,
        pack_id: "fixture".into(),
        version: "1.0".into(),
        signed_manifest_digest: "a".repeat(128),
        origin_publication_revision: 1,
        public_manifest_digest: None,
    };
    let release = PrivateRelease {
        kind: TargetKind::Restricted,
        pack_id: "fixture".into(),
        version: "1.0".into(),
        public_manifest_digest: None,
        advertised: false,
        groups: BTreeSet::from(["staff".into()]),
        files: [
            ("core".into(), BTreeSet::from(["staff".into()])),
            ("extras".into(), BTreeSet::from(["dev".into()])),
        ]
        .into(),
        variants: vec![IndexedVariant {
            binding,
            file_ids: BTreeSet::from(["core".into()]),
        }],
    };
    let staff = Membership {
        revision: 1,
        groups: BTreeSet::from(["staff".into()]),
    };
    assert!(select_entitled_variant(&release, &staff).is_some());
    let both = Membership {
        revision: 2,
        groups: BTreeSet::from(["staff".into(), "dev".into()]),
    };
    assert!(select_entitled_variant(&release, &both).is_none());
    assert!(select_entitled_variant(&release, &Membership::default()).is_none());
}
