//! Build policy for authenticated cached-session play.

/// Production fallback stays disabled pending the approval recorded by spec 006 T037.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CachedSessionPolicy {
    allow_loopback_fixture: bool,
}

impl CachedSessionPolicy {
    /// Inject a synthetic decision for a loopback provider fixture.
    pub const fn local_fixture() -> Self {
        Self {
            allow_loopback_fixture: true,
        }
    }

    pub(crate) const fn allows_fallback(self, loopback_provider: bool) -> bool {
        self.allow_loopback_fixture && loopback_provider
    }
}
