use crate::SegmentId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Free,
    Producer { enabled: bool, quota: usize },
    Upstream(SegmentId),
    UpstreamPort { segment: SegmentId, output: usize },
}

impl Input {
    pub fn source(self) -> Option<(SegmentId, usize)> {
        match self {
            Self::Upstream(segment) => Some((segment, 0)),
            Self::UpstreamPort { segment, output } => Some((segment, output)),
            _ => None,
        }
    }
    pub(crate) fn upstream(segment: SegmentId, output: usize) -> Self {
        if output == 0 {
            Self::Upstream(segment)
        } else {
            Self::UpstreamPort { segment, output }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntryPolicy {
    #[default]
    Single,
    Merge,
    Merge3,
}
impl EntryPolicy {
    pub fn port_count(self) -> usize {
        match self {
            Self::Single => 1,
            Self::Merge => 2,
            Self::Merge3 => 3,
        }
    }
    pub fn is_merge(self) -> bool {
        self != Self::Single
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExitPolicy {
    #[default]
    Single,
    Split,
    Split3,
}
impl ExitPolicy {
    pub fn port_count(self) -> usize {
        match self {
            Self::Single => 1,
            Self::Split => 2,
            Self::Split3 => 3,
        }
    }
    pub fn is_split(self) -> bool {
        self != Self::Single
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Free,
    Consumer { enabled: bool, quota: usize },
    Downstream { segment: SegmentId, input: usize },
}
