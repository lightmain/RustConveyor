//! Engine-agnostic metric transport kernel, compressed item queues, and fixed-point
//! continuous-time scheduling.

pub mod allocation;
pub(crate) mod avl_rope;
pub(crate) mod branch_plan;
pub(crate) mod distance;
pub(crate) mod inline_vec;
pub mod item_queue;
pub mod junction;
pub mod metrics;
pub mod motion_plan;
pub(crate) mod planning_cache;
pub mod ports;
pub mod segment;
pub mod segment_view;
pub mod simulation;
pub mod topology;
pub(crate) mod trajectory;
