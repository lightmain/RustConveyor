//! Deterministic conveyor experiment.
pub mod allocation;
pub mod item_queue;
pub mod junction;
pub mod metrics;
pub mod motion_plan;
pub mod ports;
pub mod scenarios;
pub mod segment;
pub mod simulation;
pub mod topology;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SegmentId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidConfig,
    InvalidSegment,
    InvalidItem,
    InvalidCut,
    OccupiedEndpoint,
    UnsupportedObject,
    Cycle,
    InsufficientSpace,
    IdExhausted,
    Numerical,
    Invariant,
    Injected,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}
