use crate::SegmentId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Free,
    Producer { enabled: bool, quota: usize },
    Upstream(SegmentId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Free,
    Consumer { enabled: bool, quota: usize },
    Downstream { segment: SegmentId, input: usize },
}
