//! Maximum game memory bounds derived from physical RAM (FR-013, FR-014;
//! data-model.md `MemoryBounds`).

use serde::Serialize;
use ts_rs::TS;

pub const STEP_MIB: u32 = 512;
const MIN_MIB: u32 = 1024;
const RECOMMENDED_TOTAL_MIB: u32 = 4096;
const RESERVE_MIB: u32 = 2048;
const LOW_RESERVE_MIB: u32 = 1024;
const DEFAULT_FLOOR_MIB: u32 = 2048;
const DEFAULT_CEILING_MIB: u32 = 8192;

/// Total physical memory, injectable for tests.
pub trait MemoryProbe {
    fn total_bytes(&self) -> u64;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemMemoryProbe;

impl MemoryProbe for SystemMemoryProbe {
    fn total_bytes(&self) -> u64 {
        match sysinfo::System::new() {
            Ok(mut system) => {
                system.refresh_memory();
                system.total_memory()
            }
            Err(err) => {
                // Unknown RAM: assume the supported minimum, the most conservative choice.
                tracing::warn!(error = %err, "total memory unavailable; assuming 4 GiB");
                u64::from(RECOMMENDED_TOTAL_MIB) * 1024 * 1024
            }
        }
    }
}

fn floor_step(mib: u32) -> u32 {
    mib / STEP_MIB * STEP_MIB
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MemoryBounds {
    pub total_mib: u32,
    pub reserve_mib: u32,
    pub max_mib: u32,
    pub min_mib: u32,
    pub step_mib: u32,
    pub default_mib: u32,
    pub below_recommended: bool,
}

impl MemoryBounds {
    /// Bounds for a machine with `total_mib` MiB of RAM (any value; rounded down to 512).
    pub fn from_total_mib(total_mib: u64) -> Self {
        let total = floor_step(u32::try_from(total_mib).unwrap_or(u32::MAX));
        let reserve = if total >= RECOMMENDED_TOTAL_MIB {
            RESERVE_MIB
        } else {
            LOW_RESERVE_MIB
        };
        let max = total.saturating_sub(reserve).max(MIN_MIB);
        let default = floor_step(total / 4)
            .clamp(DEFAULT_FLOOR_MIB, DEFAULT_CEILING_MIB)
            .min(max);
        Self {
            total_mib: total,
            reserve_mib: reserve,
            max_mib: max,
            min_mib: MIN_MIB,
            step_mib: STEP_MIB,
            default_mib: default,
            below_recommended: total < RECOMMENDED_TOTAL_MIB,
        }
    }

    pub fn from_probe(probe: &dyn MemoryProbe) -> Self {
        Self::from_total_mib(probe.total_bytes() / (1024 * 1024))
    }

    /// `true` when `mib` is selectable: inside the range and on a 512 MiB step.
    pub fn contains(&self, mib: u32) -> bool {
        mib.is_multiple_of(STEP_MIB) && (self.min_mib..=self.max_mib).contains(&mib)
    }

    /// Nearest selectable value (rounded down to the step, then clamped into the range).
    pub fn clamp(&self, mib: u32) -> u32 {
        floor_step(mib).clamp(self.min_mib, self.max_mib)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn bounds(total: u64) -> (u32, u32, u32, u32, bool) {
        let b = MemoryBounds::from_total_mib(total);
        (
            b.min_mib,
            b.max_mib,
            b.default_mib,
            b.reserve_mib,
            b.below_recommended,
        )
    }

    #[test]
    fn documented_examples() {
        // data-model.md "MemoryBounds" examples: (min, max, default, reserve, below).
        assert_eq!(bounds(2048), (1024, 1024, 1024, 1024, true));
        assert_eq!(bounds(3072), (1024, 2048, 2048, 1024, true));
        assert_eq!(bounds(8192), (1024, 6144, 2048, 2048, false));
        assert_eq!(bounds(32768), (1024, 30720, 8192, 2048, false));
    }

    #[test]
    fn usable_ram_is_rounded_down_to_the_step() {
        // e.g. 15.6 GiB reported by the OS.
        let b = MemoryBounds::from_total_mib(15_974);
        assert_eq!(b.total_mib, 15_872);
        assert_eq!(b.max_mib, 13_824);
        assert_eq!(b.default_mib, 3_968 / 512 * 512);
        assert_eq!(b.step_mib, 512);
    }

    #[test]
    fn tiny_machines_get_a_fixed_1_gib() {
        let b = MemoryBounds::from_total_mib(1536);
        assert_eq!((b.min_mib, b.max_mib, b.default_mib), (1024, 1024, 1024));
        assert!(b.below_recommended);
    }

    #[test]
    fn contains_and_clamp() {
        let b = MemoryBounds::from_total_mib(8192);
        assert!(b.contains(1024));
        assert!(b.contains(6144));
        assert!(!b.contains(512));
        assert!(!b.contains(6656));
        assert!(!b.contains(1500));
        assert_eq!(b.clamp(100), 1024);
        assert_eq!(b.clamp(1500), 1024);
        assert_eq!(b.clamp(4000), 3584);
        assert_eq!(b.clamp(64_000), 6144);
    }

    #[test]
    fn system_probe_reports_some_memory() {
        assert!(SystemMemoryProbe.total_bytes() > 0);
    }

    proptest! {
        #[test]
        fn invariants_hold_for_any_ram(total in 512_u64..=1_048_576) {
            let b = MemoryBounds::from_total_mib(total);
            prop_assert!(b.min_mib <= b.default_mib);
            prop_assert!(b.default_mib <= b.max_mib);
            for v in [b.total_mib, b.min_mib, b.max_mib, b.default_mib, b.reserve_mib] {
                prop_assert!(v.is_multiple_of(STEP_MIB));
            }
            prop_assert!(b.contains(b.default_mib));
            prop_assert_eq!(b.below_recommended, b.total_mib < 4096);
        }
    }
}
