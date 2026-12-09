use crate::SegmentId;
use crate::item_queue::Distance;

/// Physical occupants finish first. Ready entrances use strict priority and
/// round robin; distant traffic approaches in arrival order. No arity limit.
pub(crate) fn select_merge_input(
    candidates: impl Iterator<Item = (usize, Distance)>,
    count: usize,
    cursor: usize,
    levels: &[u32],
    minimum: Distance,
    travel: Distance,
) -> Option<usize> {
    candidates
        .min_by(|&(a, da), &(b, db)| {
            let inner_a = da.cmp(minimum).is_lt();
            let inner_b = db.cmp(minimum).is_lt();
            inner_b.cmp(&inner_a).then_with(|| {
                let ready_a = da.cmp(minimum.combine(travel)).is_le();
                let ready_b = db.cmp(minimum.combine(travel)).is_le();
                ready_b.cmp(&ready_a).then_with(|| {
                    if inner_a || !ready_a {
                        da.cmp(db)
                    } else {
                        levels
                            .get(b)
                            .copied()
                            .unwrap_or(0)
                            .cmp(&levels.get(a).copied().unwrap_or(0))
                            .then_with(|| {
                                ((a + count - cursor) % count).cmp(&((b + count - cursor) % count))
                            })
                    }
                })
            })
        })
        .map(|(slot, _)| slot)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority_round_robin_supports_five_entrances_and_skips_absent_inputs() {
        let minimum = Distance::from_units(960_000);
        let travel = Distance::from_units(64_000);
        let choose = |cursor, levels: &[u32], slots: &[usize]| {
            select_merge_input(
                slots.iter().map(|&i| (i, minimum)),
                5,
                cursor,
                levels,
                minimum,
                travel,
            )
            .unwrap()
        };
        for i in 0..10 {
            assert_eq!(choose(i % 5, &[], &[0, 1, 2, 3, 4]), i % 5);
        }
        let levels = [1, 3, 3, 1, 9];
        assert_eq!(choose(0, &levels, &[0, 1, 2, 3, 4]), 4);
        assert_eq!(choose(0, &levels, &[0, 1, 2, 3]), 1);
        assert_eq!(choose(2, &levels, &[0, 1, 2, 3]), 2);
        assert_eq!(choose(3, &levels, &[0, 1, 2, 3]), 1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Free,
    Consumer { enabled: bool, quota: usize },
    Downstream { segment: SegmentId, input: usize },
}
