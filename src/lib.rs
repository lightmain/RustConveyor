//! Deterministic conveyor experiment.
pub mod allocation;
pub mod alpha_bench;
mod avl_rope;
pub mod belt_operation;
mod branch_plan;
pub mod centerline_delta;
mod distance;
pub mod grid;
mod inline_vec;
pub mod item_queue;
pub mod junction;
pub mod line_path;
pub mod metrics;
pub mod motion_plan;
mod planning_cache;
pub mod ports;
pub mod scenarios;
pub mod segment;
pub mod segment_view;
pub mod simulation;
/// Supported host-facing transport API. Experimental modules above are not
/// part of this contract.
pub mod api {
    pub use crate::simulation::host_api::*;
}
pub mod topology;
mod trajectory;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SegmentId(pub u32);

/// Stable scheduling identity. Supply explicit keys when comparing worlds
/// constructed in different orders; handles are storage identities only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogicalKey(pub u128);
impl LogicalKey {
    pub(crate) fn child(self, role: u128) -> Self {
        Self(self.0.wrapping_mul(0x9e3779b97f4a7c15).rotate_left(31) ^ role)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidConfig,
    InvalidSegment,
    InvalidItem,
    DuplicateKey,
    InvalidCut,
    OccupiedEndpoint,
    UnsupportedObject,
    Cycle,
    InsufficientSpace,
    IdExhausted,
    Numerical,
    Invariant,
    Injected,
    /// A previous failed operation left the world stopped. Recreate or load it.
    Stopped,
    InvalidCell,
    OccupiedCell,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}
