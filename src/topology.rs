use crate::SegmentId;
use crate::ports::{Input, Output};

#[derive(Clone, Copy, Debug)]
pub enum Edit {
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
