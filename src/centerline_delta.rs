//! Incremental editor input. Before values are optimistic preconditions.
use crate::SegmentId;
use crate::grid::{Cell, CellId, Coord};
use crate::line_path::ArmId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellChange {
    pub position: Coord,
    pub before: Option<Cell>,
    pub after: Option<Cell>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceChange {
    pub position: Coord,
    pub before: bool,
    pub after: bool,
}
#[derive(Clone, Debug, Default)]
pub struct CenterlineDelta {
    pub cells: Vec<CellChange>,
    pub sources: Vec<SourceChange>,
}
#[derive(Clone, Debug, Default)]
pub struct CenterlineChangeSet {
    pub changed_cells: Vec<CellId>,
    pub created_arms: Vec<ArmId>,
    pub removed_arms: Vec<ArmId>,
    pub retired_segments: Vec<SegmentId>,
    pub created_segments: Vec<SegmentId>,
    pub removed_items: usize,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct EditWork {
    pub commands: usize,
    pub arms: usize,
    pub splits: usize,
    pub joins: usize,
    pub boundaries: usize,
    pub port_writes: usize,
    pub self_edge_checks: usize,
    pub guards_created: usize,
    pub guards_removed: usize,
    pub map_writes: usize,
    pub map_restored: usize,
    pub map_released: usize,
}
