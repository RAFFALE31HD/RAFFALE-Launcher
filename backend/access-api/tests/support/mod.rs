#![allow(dead_code)]

use std::sync::atomic::{AtomicU64, Ordering};

pub const MEMBER: &str = "00000000-0000-4000-8000-000000000001";
pub const OTHER_ACCOUNT: &str = "00000000-0000-4000-8000-000000000002";
pub const OPERATOR: &str = "fixture-operator";
pub const PUBLIC_PACK: &str = "fixture-public-pack";
pub const RESTRICTED_PACK: &str = "fixture-restricted-pack";
pub const HIDDEN_PATH: &str = "fixture-hidden-path";
pub const BEARER_CANARY: &str = "fixture-bearer-canary";
pub const GRANT_CANARY: &str = "https://private.example.invalid/file?grant=fixture-grant-canary";

#[derive(Debug)]
pub struct FixtureClock(AtomicU64);

impl FixtureClock {
    pub fn new() -> Self {
        Self(AtomicU64::new(1))
    }

    pub fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    pub fn advance(&self, seconds: u64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

pub mod protected;
