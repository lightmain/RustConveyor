use crate::item_queue::Distance;
use crate::{Error, ItemTag, SegmentId};

/// Maximum number of explicit tags stored inline in a [`SlotFilter::Set`].
pub const MAX_FILTER_TAGS: usize = 8;

/// Stack-allocated sorted unique set of up to [`MAX_FILTER_TAGS`] item tags.
/// Enables zero-allocation O(1) filter checks on the scheduling hot path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SmallTagSet {
    tags: [ItemTag; MAX_FILTER_TAGS],
    len: u8,
}
impl SmallTagSet {
    pub fn from_slice(input: &[ItemTag]) -> Result<Self, Error> {
        let mut tags = [ItemTag::DEFAULT; MAX_FILTER_TAGS];
        let mut len = 0usize;
        for &tag in input {
            if tags[..len].contains(&tag) {
                continue;
            }
            if len >= MAX_FILTER_TAGS {
                return Err(Error::InvalidConfig);
            }
            tags[len] = tag;
            len += 1;
        }
        tags[..len].sort();
        Ok(Self {
            tags,
            len: len as u8,
        })
    }
    pub fn as_slice(&self) -> &[ItemTag] {
        &self.tags[..self.len as usize]
    }
    pub fn contains(&self, tag: ItemTag) -> bool {
        self.as_slice().binary_search(&tag).is_ok()
    }
    pub fn len(&self) -> usize {
        self.len as usize
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Per-outlet filter predicate used by [`SplitRouting::Filter`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SlotFilter {
    /// Wildcard / overflow outlet: accepts any tag when no higher-precedence
    /// explicit match takes the item (unless `strict` forbids matched overflow).
    #[default]
    Any,
    /// Explicit single-tag filter.
    Only(ItemTag),
    /// Explicit multi-tag filter (up to [`MAX_FILTER_TAGS`] tags, must be non-empty).
    Set(SmallTagSet),
}
impl SlotFilter {
    pub fn matches_explicit(self, tag: ItemTag) -> bool {
        match self {
            Self::Any => false,
            Self::Only(expected) => expected == tag,
            Self::Set(set) => set.contains(tag),
        }
    }
    pub fn is_any(self) -> bool {
        matches!(self, Self::Any)
    }
}

/// Congestion handling policy for [`SplitRouting::Ratio`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RatioMode {
    /// If the SWRR-preferred outlet is blocked/unconnected, route to the next
    /// highest-weight available positive-weight outlet.
    #[default]
    WorkConserving,
    /// Strictly wait for the single SWRR-chosen outlet; backpressure upstream
    /// when that outlet is blocked or unconnected.
    Strict,
}

/// Declarative split routing rule attached to `ExitPolicy::Split` / `ExitPolicy::Split3`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SplitRouting {
    /// Default uniform round-robin across available outlets.
    #[default]
    RoundRobin,
    /// Strict priority with overflow: larger level wins; ties rotate round-robin;
    /// blocked high-priority outlets overflow to lower levels.
    Priority { levels: [u32; 3] },
    /// Tag-based filter routing. Explicit matches take priority over `Any` overflow
    /// outlets; when `strict == true`, items matching an explicit outlet never spill
    /// to `Any` even if their matching outlet is blocked.
    Filter {
        filters: [SlotFilter; 3],
        strict: bool,
    },
    /// Smooth Weighted Round-Robin (SWRR) integer ratio routing.
    /// At least one active slot must have weight > 0; weight-0 slots receive nothing.
    Ratio { weights: [u32; 3], mode: RatioMode },
}
impl SplitRouting {
    pub fn validate(self, exit: ExitPolicy) -> Result<(), Error> {
        let count = exit.port_count();
        if !exit.is_split() {
            return if self == Self::RoundRobin {
                Ok(())
            } else {
                Err(Error::UnsupportedObject)
            };
        }
        match self {
            Self::RoundRobin => Ok(()),
            Self::Priority { levels } => {
                if levels[count..].iter().any(|&l| l != 0) {
                    return Err(Error::InvalidConfig);
                }
                Ok(())
            }
            Self::Filter { filters, .. } => {
                for &filter in &filters[..count] {
                    if let SlotFilter::Set(set) = filter
                        && set.is_empty()
                    {
                        return Err(Error::InvalidConfig);
                    }
                }
                if filters[count..].iter().any(|&f| f != SlotFilter::Any) {
                    return Err(Error::InvalidConfig);
                }
                Ok(())
            }
            Self::Ratio { weights, .. } => {
                if weights[count..].iter().any(|&w| w != 0) {
                    return Err(Error::InvalidConfig);
                }
                if weights[..count].iter().all(|&w| w == 0) {
                    return Err(Error::InvalidConfig);
                }
                Ok(())
            }
        }
    }

    /// Returns the precedence rank for `outlet` (smaller is higher priority), or
    /// `None` if this routing rule forbids `head_tag` from using `outlet` right now.
    pub(crate) fn outlet_rank(
        self,
        outlet: usize,
        count: usize,
        cursor: usize,
        current_weights: [i64; 3],
        head_tag: ItemTag,
    ) -> Option<i64> {
        if outlet >= count {
            return None;
        }
        match self {
            Self::RoundRobin => Some(0),
            Self::Priority { levels } => Some(-(i64::from(levels[outlet]))),
            Self::Filter { filters, strict } => {
                let any_explicit = filters[..count]
                    .iter()
                    .any(|f| f.matches_explicit(head_tag));
                if filters[outlet].matches_explicit(head_tag) {
                    Some(0)
                } else if filters[outlet].is_any() && !(strict && any_explicit) {
                    Some(1)
                } else {
                    None
                }
            }
            Self::Ratio { weights, mode } => {
                if weights[outlet] == 0 {
                    return None;
                }
                match mode {
                    RatioMode::Strict => {
                        let best = (0..count).filter(|&s| weights[s] > 0).min_by(|&a, &b| {
                            let wa = current_weights[a].saturating_add(i64::from(weights[a]));
                            let wb = current_weights[b].saturating_add(i64::from(weights[b]));
                            wb.cmp(&wa).then_with(|| {
                                ((a + count - cursor) % count).cmp(&((b + count - cursor) % count))
                            })
                        })?;
                        (outlet == best).then_some(0)
                    }
                    RatioMode::WorkConserving => {
                        let candidate =
                            current_weights[outlet].saturating_add(i64::from(weights[outlet]));
                        Some(-candidate)
                    }
                }
            }
        }
    }

    /// Advances smooth weighted round-robin state on a committed departure/consumption.
    pub(crate) fn commit_ratio(self, chosen: usize, count: usize, current_weights: &mut [i64; 3]) {
        let Self::Ratio { weights, mode } = self else {
            return;
        };
        let total: i64 = weights[..count].iter().map(|&w| i64::from(w)).sum();
        if total <= 0 || chosen >= count {
            return;
        }
        for (slot, &w) in weights.iter().enumerate().take(count) {
            if w > 0 {
                current_weights[slot] = current_weights[slot].saturating_add(i64::from(w));
            }
        }
        current_weights[chosen] = current_weights[chosen].saturating_sub(total);
        if mode == RatioMode::WorkConserving {
            for cw in current_weights.iter_mut().take(count) {
                *cw = (*cw).clamp(-total, total);
            }
        }
    }
}

/// Physical occupants finish first. Ready entrances use strict priority and
/// round robin; distant traffic approaches in arrival-time order. No arity limit.
pub(crate) fn select_merge_input(
    candidates: impl Iterator<Item = (usize, Distance, Distance)>,
    count: usize,
    cursor: usize,
    levels: &[u32],
    minimum: Distance,
) -> Option<usize> {
    candidates
        .min_by(|&(a, da, ta), &(b, db, tb)| {
            let inner_a = da.cmp(minimum).is_lt();
            let inner_b = db.cmp(minimum).is_lt();
            inner_b.cmp(&inner_a).then_with(|| {
                let ready_a = ta.units() > 0 && da.cmp(minimum.combine(ta)).is_le();
                let ready_b = tb.units() > 0 && db.cmp(minimum.combine(tb)).is_le();
                ready_b.cmp(&ready_a).then_with(|| {
                    if inner_a {
                        da.cmp(db)
                    } else if !ready_a {
                        // Compare time to reach waiting line: (da - min) / ta vs (db - min) / tb.
                        let rem_a = da.minus(minimum).units() as i128;
                        let rem_b = db.minus(minimum).units() as i128;
                        let va = ta.units() as i128;
                        let vb = tb.units() as i128;
                        match (va > 0, vb > 0) {
                            (true, true) => {
                                (rem_a * vb).cmp(&(rem_b * va)).then_with(|| da.cmp(db))
                            }
                            (true, false) => std::cmp::Ordering::Less,
                            (false, true) => std::cmp::Ordering::Greater,
                            (false, false) => da.cmp(db),
                        }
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
        .map(|(slot, _, _)| slot)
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
                slots.iter().map(|&i| (i, minimum, travel)),
                5,
                cursor,
                levels,
                minimum,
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
