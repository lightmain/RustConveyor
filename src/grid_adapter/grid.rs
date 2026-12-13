//! Geometry has its own identity index and AVL paths. It is never traversed
//! by the motion planner. Cell identities survive local path split/join.
use crate::item_queue::Index;
use crate::line_path::{ArmId, ArmIndex};
use crate::ports::{EntryPolicy, ExitPolicy};
use crate::{Error, LogicalKey, SegmentId};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Coord {
    pub x: i32,
    pub y: i32,
}
impl Coord {
    pub fn neighbor(self, side: Direction) -> Result<Self, Error> {
        let (dx, dy) = match side {
            Direction::North => (0, -1),
            Direction::East => (1, 0),
            Direction::South => (0, 1),
            Direction::West => (-1, 0),
        };
        Ok(Self {
            x: self.x.checked_add(dx).ok_or(Error::InvalidCell)?,
            y: self.y.checked_add(dy).ok_or(Error::InvalidCell)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Direction {
    North,
    East,
    South,
    West,
}
impl Direction {
    pub const ALL: [Self; 4] = [Self::North, Self::East, Self::South, Self::West];
    pub fn opposite(self) -> Self {
        match self {
            Self::North => Self::South,
            Self::East => Self::West,
            Self::South => Self::North,
            Self::West => Self::East,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortState {
    Closed,
    Input,
    Output,
}
impl PortState {
    pub fn opposite(self) -> Self {
        match self {
            Self::Closed => Self::Closed,
            Self::Input => Self::Output,
            Self::Output => Self::Input,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub position: Coord,
    pub inputs: [Option<Direction>; 3],
    pub outputs: [Option<Direction>; 3],
}
impl Cell {
    pub fn ports(self) -> [PortState; 4] {
        let mut ports = [PortState::Closed; 4];
        for side in self.inputs.into_iter().flatten() {
            ports[side as usize] = PortState::Input;
        }
        for side in self.outputs.into_iter().flatten() {
            ports[side as usize] = PortState::Output;
        }
        ports
    }
    pub fn from_ports(position: Coord, ports: [PortState; 4]) -> Result<Self, Error> {
        let mut cell = Self {
            position,
            inputs: [None; 3],
            outputs: [None; 3],
        };
        let (mut inputs, mut outputs) = (0, 0);
        for side in Direction::ALL {
            match ports[side as usize] {
                PortState::Closed => {}
                PortState::Input => {
                    if inputs == 3 {
                        return Err(Error::InvalidCell);
                    }
                    cell.inputs[inputs] = Some(side);
                    inputs += 1;
                }
                PortState::Output => {
                    if outputs == 3 {
                        return Err(Error::InvalidCell);
                    }
                    cell.outputs[outputs] = Some(side);
                    outputs += 1;
                }
            }
        }
        cell.validate()?;
        Ok(cell)
    }
    pub fn same_ports(self, other: Self) -> bool {
        self.position == other.position && self.ports() == other.ports()
    }
    pub fn ordinary(position: Coord, input: Direction, output: Direction) -> Self {
        Self {
            position,
            inputs: [Some(input), None, None],
            outputs: [Some(output), None, None],
        }
    }
    pub fn merge(position: Coord, inputs: [Direction; 2], output: Direction) -> Self {
        Self {
            position,
            inputs: [Some(inputs[0]), Some(inputs[1]), None],
            outputs: [Some(output), None, None],
        }
    }
    pub fn split(position: Coord, input: Direction, outputs: [Direction; 2]) -> Self {
        Self {
            position,
            inputs: [Some(input), None, None],
            outputs: [Some(outputs[0]), Some(outputs[1]), None],
        }
    }
    pub fn merge3(position: Coord, inputs: [Direction; 3], output: Direction) -> Self {
        Self {
            position,
            inputs: inputs.map(Some),
            outputs: [Some(output), None, None],
        }
    }
    pub fn split3(position: Coord, input: Direction, outputs: [Direction; 3]) -> Self {
        Self {
            position,
            inputs: [Some(input), None, None],
            outputs: outputs.map(Some),
        }
    }
    pub(crate) fn entry_policy(self) -> EntryPolicy {
        if self.inputs[2].is_some() {
            EntryPolicy::Merge3
        } else if self.is_merge() {
            EntryPolicy::Merge
        } else {
            EntryPolicy::Single
        }
    }
    pub(crate) fn exit_policy(self) -> ExitPolicy {
        if self.outputs[2].is_some() {
            ExitPolicy::Split3
        } else if self.is_split() {
            ExitPolicy::Split
        } else {
            ExitPolicy::Single
        }
    }
    pub fn is_merge(self) -> bool {
        self.inputs[1].is_some()
    }
    pub fn is_split(self) -> bool {
        self.outputs[1].is_some()
    }
    pub(crate) fn validate(self) -> Result<(), Error> {
        if self.inputs[0].is_none()
            || self.outputs[0].is_none()
            || (self.inputs[1].is_none() && self.inputs[2].is_some())
            || (self.outputs[1].is_none() && self.outputs[2].is_some())
            || (self.is_merge() && self.is_split())
        {
            return Err(Error::InvalidCell);
        }
        let mut seen = [false; 4];
        for side in self.inputs.into_iter().chain(self.outputs).flatten() {
            let slot = match side {
                Direction::North => 0,
                Direction::East => 1,
                Direction::South => 2,
                Direction::West => 3,
            };
            if seen[slot] {
                return Err(Error::InvalidCell);
            }
            seen[slot] = true;
        }
        Ok(())
    }
    pub(crate) fn connects(self, output: usize, next: Self, input: usize) -> Result<(), Error> {
        let side = self
            .outputs
            .get(output)
            .copied()
            .flatten()
            .ok_or(Error::InvalidCell)?;
        let back = next
            .inputs
            .get(input)
            .copied()
            .flatten()
            .ok_or(Error::InvalidCell)?;
        if side.opposite() != back || self.position.neighbor(side)? != next.position {
            return Err(Error::InvalidCell);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLocation {
    pub cell: CellId,
    pub position: Coord,
    pub progress: f64,
}

/// A directed half-cell. Junction centers have no length or queue of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineArm {
    pub position: Coord,
    pub side: Direction,
    pub incoming: bool,
}
impl LineArm {
    pub fn point(self, progress: f64) -> [f64; 2] {
        let radius = if self.incoming {
            0.5 - progress
        } else {
            progress
        };
        let (dx, dy) = match self.side {
            Direction::North => (0.0, -1.0),
            Direction::East => (1.0, 0.0),
            Direction::South => (0.0, 1.0),
            Direction::West => (-1.0, 0.0),
        };
        [
            self.position.x as f64 + 0.5 + dx * radius,
            self.position.y as f64 + 0.5 + dy * radius,
        ]
    }
}

#[derive(Clone, Debug)]
pub enum GridEdit {
    Create {
        key: LogicalKey,
        cells: Vec<Cell>,
    },
    Delete {
        segment: SegmentId,
    },
    DeleteCell {
        cell: CellId,
    },
    Replace {
        cell: CellId,
        device: Cell,
    },
    /// Forms an entrance before this cell, disconnecting an internal seam.
    InputAt {
        cell: CellId,
        slot: usize,
        input: crate::ports::Input,
    },
    /// Forms a terminal after this cell; this is not a passing-item tap.
    OutputAt {
        cell: CellId,
        slot: usize,
        output: crate::ports::Output,
    },
    Clear {
        segment: SegmentId,
    },
    Insert {
        segment: SegmentId,
        position: f64,
    },
}

#[derive(Default)]
pub(crate) struct Grid {
    pub cells: BTreeMap<CellId, Cell>,
    pub occupied: BTreeMap<Coord, CellId>,
    pub index: Index,
    pub last_id: u64,
    pub last_arm: u64,
    pub arms: BTreeMap<LineArm, ArmId>,
    pub arm_index: ArmIndex,
    pub selected: BTreeMap<CellId, ArmId>,
    pub sources: BTreeSet<Coord>,
    pub junctions: BTreeMap<CellId, JunctionState>,
    // Transparent seams protecting a two-object cycle. Both indexes have
    // one entry per endpoint, so edits find guards without scanning cycles.
    pub guards: BTreeMap<ArmId, ArmId>,
    pub guard_heads: BTreeMap<ArmId, ArmId>,
}

/// Junction state uses physical directions, independent of path compression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JunctionState {
    pub input_cursor: Direction,
    pub output_cursor: Direction,
    pub levels: [u32; 4],
    pub hold: Option<(crate::ItemId, Direction)>,
}
impl Default for JunctionState {
    fn default() -> Self {
        Self {
            input_cursor: Direction::North,
            output_cursor: Direction::North,
            levels: [0; 4],
            hold: None,
        }
    }
}
