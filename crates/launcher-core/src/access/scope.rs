//! Ordering and invalidation of decisions within one account and root scope.

use std::{collections::HashMap, fmt, sync::Arc};

use access_contract::DecisionRevisions;
use tokio_util::sync::CancellationToken;

use crate::error::AccessError;

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum DecisionTarget {
    Catalog,
    Pack {
        id: String,
        version: String,
    },
    Binding(String),
    Supplement {
        id: String,
        version: String,
        public_digest: String,
    },
    Delivery {
        binding: String,
        file_id: String,
    },
    Cover(String),
}

impl fmt::Debug for DecisionTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionTarget").finish_non_exhaustive()
    }
}

pub struct DecisionRequest {
    scope: Arc<()>,
    target: DecisionTarget,
    dependencies: Vec<DecisionTarget>,
    generation: u64,
    pub(super) retired: CancellationToken,
}

impl fmt::Debug for DecisionRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionRequest").finish_non_exhaustive()
    }
}

#[derive(Default)]
pub struct DecisionScope {
    identity: Arc<()>,
    generation: u64,
    accepted: HashMap<DecisionTarget, AcceptedDecision>,
    invalidated: HashMap<DecisionTarget, u64>,
    invalidated_all: u64,
    revisions: Option<DecisionRevisions>,
}

struct AcceptedDecision {
    generation: u64,
    revisions: DecisionRevisions,
    dependencies: Vec<DecisionTarget>,
    retired: CancellationToken,
}

impl fmt::Debug for DecisionScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionScope").finish_non_exhaustive()
    }
}

impl DecisionScope {
    /// Dependencies are the authorization targets whose invalidation also fences this request.
    pub fn issue(
        &mut self,
        target: DecisionTarget,
        dependencies: &[DecisionTarget],
    ) -> DecisionRequest {
        DecisionRequest {
            scope: self.identity.clone(),
            target,
            dependencies: dependencies.to_vec(),
            generation: self.next_generation(),
            retired: CancellationToken::new(),
        }
    }

    /// Call only after validating the response binding and any required signed payload.
    pub fn accept(
        &mut self,
        request: &DecisionRequest,
        revisions: DecisionRevisions,
    ) -> Result<(), AccessError> {
        if !self.applicable(request)
            || self
                .accepted
                .get(&request.target)
                .is_some_and(|accepted| accepted.generation >= request.generation)
            || self.revisions.is_some_and(|previous| {
                revisions.membership < previous.membership
                    || revisions.publication < previous.publication
            })
        {
            return Err(AccessError::ViewChanged);
        }
        if self
            .revisions
            .replace(revisions)
            .is_some_and(|prior| prior != revisions)
        {
            for prior in self.accepted.values() {
                prior.retired.cancel();
            }
        }
        if let Some(prior) = self.accepted.insert(
            request.target.clone(),
            AcceptedDecision {
                generation: request.generation,
                revisions,
                dependencies: request.dependencies.clone(),
                retired: request.retired.clone(),
            },
        ) {
            prior.retired.cancel();
        }
        Ok(())
    }

    pub(super) fn issue_dependent(
        &mut self,
        target: DecisionTarget,
        parent: &DecisionRequest,
    ) -> DecisionRequest {
        let mut dependencies = parent.dependencies.clone();
        dependencies.push(parent.target.clone());
        self.issue(target, &dependencies)
    }

    /// A denial or failure fences the target even if a later-issued check already succeeded.
    pub fn invalidate(&mut self, request: &DecisionRequest) -> Result<(), AccessError> {
        if !Arc::ptr_eq(&self.identity, &request.scope) {
            return Err(AccessError::ViewChanged);
        }
        self.invalidate_target(request.target.clone());
        Ok(())
    }

    /// Fence an affected target, such as a card omitted from a fresh catalog.
    pub fn invalidate_target(&mut self, target: DecisionTarget) {
        let generation = self.next_generation();
        for (accepted_target, accepted) in &self.accepted {
            if accepted_target == &target || accepted.dependencies.contains(&target) {
                accepted.retired.cancel();
            }
        }
        self.invalidated.insert(target, generation);
    }

    pub(super) fn invalidate_all(&mut self) {
        self.invalidated_all = self.next_generation();
        for prior in self.accepted.values() {
            prior.retired.cancel();
        }
        self.accepted.clear();
        self.invalidated.clear();
    }

    /// Use under the final commit or spawn guard.
    pub fn is_current(&self, request: &DecisionRequest) -> bool {
        self.applicable(request)
            && self.accepted.get(&request.target).is_some_and(|accepted| {
                accepted.generation == request.generation
                    && Some(accepted.revisions) == self.revisions
            })
    }

    fn applicable(&self, request: &DecisionRequest) -> bool {
        Arc::ptr_eq(&self.identity, &request.scope)
            && request.generation > self.invalidated_all
            && std::iter::once(&request.target)
                .chain(&request.dependencies)
                .all(|target| {
                    self.invalidated
                        .get(target)
                        .is_none_or(|generation| request.generation > *generation)
                })
    }

    fn next_generation(&mut self) -> u64 {
        self.generation = self
            .generation
            .checked_add(1)
            .expect("access decision generation exhausted");
        self.generation
    }
}
