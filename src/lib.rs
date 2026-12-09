//! Deterministic metric centerline conveyor simulation with compressed item queues.
//!
//! # Public Contract
//!
//! - [`api`] is the stable host-facing metric transport API (engine-agnostic,
//!   supporting weighted path pieces, bounded device exchange, transactional
//!   events, interval sampling, and versioned snapshots).
//! - [`grid_adapter`] provides the 2D four-connected grid centerline adapter
//!   used by 2D tile hosts and inspection viewers.
//!
//! Other modules are hidden internal/experimental interfaces kept for
//! regression tests and the `conveyor_bench` crate.

#[doc(hidden)]
pub mod allocation;
mod avl_rope;
#[doc(hidden)]
pub mod belt_operation;
mod branch_plan;
#[doc(hidden)]
pub mod centerline_delta;
mod distance;
#[doc(hidden)]
pub mod grid;
/// 2D four-connected grid centerline adapter and operation helpers.
pub mod grid_adapter;
mod inline_vec;
#[doc(hidden)]
pub mod item_queue;
#[doc(hidden)]
pub mod junction;
#[doc(hidden)]
pub mod line_path;
#[doc(hidden)]
pub mod metrics;
#[doc(hidden)]
pub mod motion_plan;
mod planning_cache;
#[doc(hidden)]
pub mod ports;
#[doc(hidden)]
pub mod segment;
#[doc(hidden)]
pub mod segment_view;
#[doc(hidden)]
pub mod simulation;
/// Supported host-facing transport API.
pub mod api {
    pub use crate::simulation::host_api::*;
}
#[doc(hidden)]
pub mod topology;
mod trajectory;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(pub u64);

/// Lightweight opaque item classification tag used by declarative split routing.
/// `ItemTag::DEFAULT` (`ItemTag(0)`) is used when routing does not distinguish item types.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemTag(pub u32);
impl ItemTag {
    pub const DEFAULT: Self = Self(0);
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SegmentId(pub u32);

/// Stable scheduling identity. Supply explicit keys when comparing worlds
/// constructed in different orders; handles are storage identities only.
#[doc(hidden)]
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
    SpeedMismatch,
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
