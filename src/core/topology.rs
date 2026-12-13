use crate::SegmentId;
use crate::ports::{EntryPolicy, ExitPolicy, Input, Output};

#[derive(Clone, Copy, Debug)]
pub enum Edit {
    PortOutput {
        segment: SegmentId,
        slot: usize,
        output: Output,
    },
    PortInput {
        segment: SegmentId,
        slot: usize,
        input: Input,
    },
    LinkPorts {
        upstream: SegmentId,
        output: usize,
        downstream: SegmentId,
        input: usize,
    },
    UnlinkPort {
        upstream: SegmentId,
        output: usize,
    },
    Policies {
        segment: SegmentId,
        entry: EntryPolicy,
        exit: ExitPolicy,
    },
    Output {
        segment: SegmentId,
        output: Output,
    },
    Link {
        upstream: SegmentId,
        downstream: SegmentId,
        input: usize,
    },
    Unlink {
        upstream: SegmentId,
    },
    Cut {
        segment: SegmentId,
        at: f64,
    },
    Connect {
        upstream: SegmentId,
        downstream: SegmentId,
    },
    Junction {
        segment: SegmentId,
        at: f64,
        side: Option<SegmentId>,
    },
    JunctionInput {
        node: SegmentId,
        slot: usize,
        input: Input,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditResult {
    Created(SegmentId),
    Deleted(SegmentId),
    CellDeleted {
        cell: crate::grid::CellId,
        upstream: Option<SegmentId>,
        downstream: Option<SegmentId>,
    },
    Cleared(SegmentId),
    Inserted {
        segment: SegmentId,
        item: crate::ItemId,
    },
    Cut {
        upstream: SegmentId,
        downstream: SegmentId,
    },
    Connected(SegmentId),
    Junction {
        node: SegmentId,
        upstream: Option<SegmentId>,
        downstream: Option<SegmentId>,
    },
    Rewired(SegmentId),
}
