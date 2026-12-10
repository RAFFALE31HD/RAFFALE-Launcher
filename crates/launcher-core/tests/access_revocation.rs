use access_contract::DecisionRevisions;
use launcher_core::{
    access::{DecisionScope, DecisionTarget},
    error::AccessError,
};

#[test]
fn cross_route_denial_fences_in_flight_and_accepted_dependents_in_both_response_orders() {
    let binding = DecisionTarget::Binding("fixture-release".into());
    let delivery = DecisionTarget::Delivery {
        binding: "fixture-release".into(),
        file_id: "fixture-file".into(),
    };
    let independent = DecisionTarget::Binding("unrelated-release".into());
    let revisions = DecisionRevisions {
        membership: 4,
        publication: 8,
    };

    for grant_arrives_first in [true, false] {
        let mut scope = DecisionScope::default();
        let denied = scope.issue(binding.clone(), &[]);
        let grant = scope.issue(delivery.clone(), std::slice::from_ref(&binding));
        let unrelated = scope.issue(independent.clone(), &[]);
        scope.accept(&unrelated, revisions).unwrap();

        if grant_arrives_first {
            scope.accept(&grant, revisions).unwrap();
            assert!(scope.is_current(&grant));
        }
        scope.invalidate(&denied).unwrap();
        assert!(!scope.is_current(&grant));
        assert_eq!(
            scope.accept(&grant, revisions),
            Err(AccessError::ViewChanged)
        );
        assert!(scope.is_current(&unrelated));

        let retained = scope.issue(binding.clone(), &[]);
        scope.accept(&retained, revisions).unwrap();
        let new_grant = scope.issue(delivery.clone(), std::slice::from_ref(&binding));
        scope.accept(&new_grant, revisions).unwrap();
        assert!(scope.is_current(&retained));
        assert!(scope.is_current(&new_grant));
    }
}

#[test]
fn an_empty_supplement_fences_only_its_exact_public_manifest() {
    let mut scope = DecisionScope::default();
    let supplement = |digest: &str| DecisionTarget::Supplement {
        id: "fixture".into(),
        version: "1".into(),
        public_digest: digest.into(),
    };
    let first = supplement("base-a");
    let second = supplement("base-b");
    let revisions = DecisionRevisions {
        membership: 1,
        publication: 2,
    };
    let empty_reply = scope.issue(first.clone(), &[]);
    let first_success = scope.issue(first.clone(), &[]);
    let second_success = scope.issue(second, &[]);
    scope.accept(&first_success, revisions).unwrap();
    scope.accept(&second_success, revisions).unwrap();

    scope.invalidate(&empty_reply).unwrap();
    assert!(!scope.is_current(&first_success));
    assert!(scope.is_current(&second_success));
    let fresh = scope.issue(first, &[]);
    scope.accept(&fresh, revisions).unwrap();
    assert!(scope.is_current(&fresh));
}
