//! Direct stop/move intervals. One or two runs live inline; longer sequences
//! own a contiguous array of cumulative endpoints. No trajectory nodes or
//! shared suffixes are retained.
use crate::item_queue::Distance;
use crate::motion_plan::{PlanningWork, Position};

fn zero() -> Distance {
    Distance::default()
}

#[derive(Clone, Copy)]
struct Knot {
    time: Distance,
    movement: Distance,
}

struct Knots(Vec<Knot>);
impl Knots {
    fn new(values: Vec<Knot>) -> Self {
        crate::allocation::trajectory_created(values.capacity() * std::mem::size_of::<Knot>());
        Self(values)
    }
    fn push(&mut self, knot: Knot) {
        if self.0.len() == self.0.capacity() {
            crate::allocation::trajectory_released();
            self.0.reserve(1);
            crate::allocation::trajectory_created(self.0.capacity() * std::mem::size_of::<Knot>());
        }
        self.0.push(knot);
    }
}
impl Clone for Knots {
    fn clone(&self) -> Self {
        Self::new(self.0.clone())
    }
}
impl Drop for Knots {
    fn drop(&mut self) {
        crate::allocation::trajectory_released();
    }
}

#[derive(Clone, Default)]
enum Repr {
    #[default]
    Empty,
    Uniform {
        duration: Distance,
        moving: bool,
    },
    Two {
        duration: Distance,
        cut: Distance,
        first_moving: bool,
    },
    Many {
        knots: Knots,
        first_moving: bool,
    },
}

#[derive(Clone, Default)]
pub(crate) struct Curve(Repr);
impl Curve {
    pub(crate) fn interval_count(&self) -> usize {
        match &self.0 {
            Repr::Empty => 0,
            Repr::Uniform { .. } => 1,
            Repr::Two { .. } => 2,
            Repr::Many { knots, .. } => knots.0.len(),
        }
    }
    fn record(&self, work: &mut PlanningWork) {
        work.max_trajectory_intervals = work.max_trajectory_intervals.max(self.interval_count());
    }
    pub(crate) fn uniform(duration: Distance, moving: bool, work: &mut PlanningWork) -> Self {
        Self::uniform_with_start(duration, moving, work, None)
    }
    pub(crate) fn uniform_with_start(
        duration: Distance,
        moving: bool,
        work: &mut PlanningWork,
        start: Option<&mut Option<Distance>>,
    ) -> Self {
        let positive = duration.cmp(zero()).is_gt();
        if let Some(start) = start {
            *start = (positive && moving).then_some(zero());
        }
        let curve = if positive {
            Self(Repr::Uniform { duration, moving })
        } else {
            Self::default()
        };
        curve.record(work);
        curve
    }
    pub(crate) fn duration(&self) -> Distance {
        match &self.0 {
            Repr::Empty => zero(),
            Repr::Uniform { duration, .. } | Repr::Two { duration, .. } => *duration,
            Repr::Many { knots, .. } => knots.0.last().unwrap().time,
        }
    }
    pub(crate) fn end(&self) -> Distance {
        match &self.0 {
            Repr::Empty => zero(),
            Repr::Uniform { duration, moving } => {
                if *moving {
                    *duration
                } else {
                    zero()
                }
            }
            Repr::Two {
                duration,
                cut,
                first_moving,
            } => {
                if *first_moving {
                    *cut
                } else {
                    duration.minus(*cut)
                }
            }
            Repr::Many { knots, .. } => knots.0.last().unwrap().movement,
        }
    }
    #[cfg(test)]
    pub(crate) fn movement_start(&self, work: &mut PlanningWork) -> Option<Distance> {
        work.trajectory_queries += 1;
        match &self.0 {
            Repr::Empty | Repr::Uniform { moving: false, .. } => None,
            Repr::Uniform { .. } => Some(zero()),
            Repr::Two {
                cut, first_moving, ..
            } => Some(if *first_moving { zero() } else { *cut }),
            Repr::Many {
                knots,
                first_moving,
            } => Some(if *first_moving {
                zero()
            } else {
                knots.0[0].time
            }),
        }
    }
    pub(crate) fn clone_with_start(&self, start: Option<&mut Option<Distance>>) -> Self {
        let Some(start) = start else {
            return self.clone();
        };
        let (repr, time) = match &self.0 {
            Repr::Empty => (Repr::Empty, None),
            Repr::Uniform { duration, moving } => (
                Repr::Uniform {
                    duration: *duration,
                    moving: *moving,
                },
                moving.then_some(zero()),
            ),
            Repr::Two {
                duration,
                cut,
                first_moving,
            } => (
                Repr::Two {
                    duration: *duration,
                    cut: *cut,
                    first_moving: *first_moving,
                },
                Some(if *first_moving { zero() } else { *cut }),
            ),
            Repr::Many {
                knots,
                first_moving,
            } => (
                Repr::Many {
                    knots: knots.clone(),
                    first_moving: *first_moving,
                },
                Some(if *first_moving {
                    zero()
                } else {
                    knots.0[0].time
                }),
            ),
        };
        *start = time;
        Self(repr)
    }
    pub(crate) fn at(&self, time: Distance, work: &mut PlanningWork) -> Distance {
        work.trajectory_queries += 1;
        let time = time.max(zero()).min(self.duration());
        match &self.0 {
            Repr::Empty | Repr::Uniform { moving: false, .. } => zero(),
            Repr::Uniform { .. } => time,
            Repr::Two {
                cut, first_moving, ..
            } => {
                if *first_moving {
                    time.min(*cut)
                } else {
                    time.minus(*cut).max(zero())
                }
            }
            Repr::Many {
                knots,
                first_moving,
            } => {
                let i = knots.0.partition_point(|k| k.time.cmp(time).is_lt());
                let before = if i == 0 {
                    Knot {
                        time: zero(),
                        movement: zero(),
                    }
                } else {
                    knots.0[i - 1]
                };
                if (i % 2 == 0) == *first_moving {
                    before.movement.combine(time.minus(before.time))
                } else {
                    before.movement
                }
            }
        }
    }
    // Lower bound, including the start of a plateau rather than its end.
    fn inverse(&self, amount: Distance, moving: bool, work: &mut PlanningWork) -> Option<Distance> {
        work.trajectory_queries += 1;
        if !amount.cmp(zero()).is_gt() {
            return Some(zero());
        }
        let capacity = if moving {
            self.end()
        } else {
            self.duration().minus(self.end())
        };
        if amount.cmp(capacity).is_gt() {
            return None;
        }
        Some(self.inverse_with_capacity(amount, moving).0)
    }
    // The caller has already checked a positive amount against capacity.
    // Retain the endpoint index so following can copy the suffix directly.
    fn inverse_with_capacity(&self, amount: Distance, moving: bool) -> (Distance, Option<usize>) {
        match &self.0 {
            Repr::Empty => unreachable!("positive capacity in an empty trajectory"),
            Repr::Uniform { .. } => (amount, None),
            Repr::Two {
                cut, first_moving, ..
            } => (
                if *first_moving == moving {
                    amount
                } else {
                    cut.combine(amount)
                },
                None,
            ),
            Repr::Many { knots, .. } => {
                let capacity = |k: &Knot| {
                    if moving {
                        k.movement
                    } else {
                        k.time.minus(k.movement)
                    }
                };
                let i = knots.0.partition_point(|k| capacity(k).cmp(amount).is_lt());
                let before = if i == 0 {
                    Knot {
                        time: zero(),
                        movement: zero(),
                    }
                } else {
                    knots.0[i - 1]
                };
                (
                    before.time.combine(amount.minus(capacity(&before))),
                    Some(i),
                )
            }
        }
    }
    pub(crate) fn arrival(&self, movement: Distance, work: &mut PlanningWork) -> Option<Distance> {
        self.inverse(movement, true, work)
    }
    fn append(&mut self, duration: Distance, moving: bool, work: &mut PlanningWork) {
        if !duration.cmp(zero()).is_gt() {
            return;
        }
        match &mut self.0 {
            Repr::Empty => self.0 = Repr::Uniform { duration, moving },
            Repr::Uniform {
                duration: old,
                moving: state,
            } => {
                if *state == moving {
                    *old = old.combine(duration);
                } else {
                    self.0 = Repr::Two {
                        duration: old.combine(duration),
                        cut: *old,
                        first_moving: *state,
                    };
                }
            }
            Repr::Two {
                duration: old,
                cut,
                first_moving,
            } => {
                if moving != *first_moving {
                    *old = old.combine(duration);
                } else {
                    let first = if *first_moving { *cut } else { zero() };
                    let second = if *first_moving { *cut } else { old.minus(*cut) };
                    self.0 = Repr::Many {
                        knots: Knots::new(vec![
                            Knot {
                                time: *cut,
                                movement: first,
                            },
                            Knot {
                                time: *old,
                                movement: second,
                            },
                            Knot {
                                time: old.combine(duration),
                                movement: if moving {
                                    second.combine(duration)
                                } else {
                                    second
                                },
                            },
                        ]),
                        first_moving: *first_moving,
                    };
                }
            }
            Repr::Many {
                knots,
                first_moving,
            } => {
                let last = *knots.0.last().unwrap();
                let next = Knot {
                    time: last.time.combine(duration),
                    movement: if moving {
                        last.movement.combine(duration)
                    } else {
                        last.movement
                    },
                };
                if ((knots.0.len() % 2 == 1) == *first_moving) == moving {
                    *knots.0.last_mut().unwrap() = next;
                } else {
                    knots.push(next);
                }
            }
        }
        self.record(work);
    }
    fn append_with_start(
        &mut self,
        duration: Distance,
        moving: bool,
        work: &mut PlanningWork,
        start: Option<&mut Option<Distance>>,
    ) {
        if let Some(start) = start
            && start.is_none()
            && moving
            && duration.cmp(zero()).is_gt()
        {
            *start = Some(self.duration());
        }
        self.append(duration, moving, work);
    }
    fn append_clipped(
        &mut self,
        piece: (Distance, Distance, bool),
        window: (Distance, Distance),
        work: &mut PlanningWork,
        start: Option<&mut Option<Distance>>,
    ) {
        let (left, right, moving) = piece;
        let (begin, end) = window;
        self.append_with_start(right.min(end).minus(left.max(begin)), moving, work, start);
    }
    fn append_slice(
        &self,
        begin: Distance,
        end: Distance,
        result: &mut Self,
        work: &mut PlanningWork,
    ) {
        self.append_slice_from((begin, end), result, work, None, None);
    }
    fn append_slice_from(
        &self,
        window: (Distance, Distance),
        result: &mut Self,
        work: &mut PlanningWork,
        first: Option<usize>,
        mut start: Option<&mut Option<Distance>>,
    ) {
        let (begin, end) = window;
        if !end.cmp(begin).is_gt() {
            return;
        }
        let mut piece = |left: Distance, right: Distance, moving: bool| {
            result.append_clipped(
                (left, right, moving),
                (begin, end),
                work,
                start.as_deref_mut(),
            );
        };
        match &self.0 {
            Repr::Empty => {}
            Repr::Uniform { duration, moving } => piece(zero(), *duration, *moving),
            Repr::Two {
                duration,
                cut,
                first_moving,
            } => {
                piece(zero(), *cut, *first_moving);
                piece(*cut, *duration, !*first_moving);
            }
            Repr::Many {
                knots,
                first_moving,
            } => {
                let first = if let Some(mut first) = first {
                    // An exact endpoint belongs to the interval after it.
                    // Adjust locally also when compensated arithmetic rounds
                    // the inverse just before a neighbouring endpoint.
                    while first > 0 && knots.0[first - 1].time.cmp(begin).is_gt() {
                        first -= 1;
                    }
                    while first < knots.0.len() && !knots.0[first].time.cmp(begin).is_gt() {
                        first += 1;
                    }
                    first
                } else {
                    knots.0.partition_point(|k| !k.time.cmp(begin).is_gt())
                };
                let mut left = if first == 0 {
                    zero()
                } else {
                    knots.0[first - 1].time
                };
                for (i, knot) in knots.0.iter().enumerate().skip(first) {
                    piece(left, knot.time, (i % 2 == 0) == *first_moving);
                    if !knot.time.cmp(end).is_lt() {
                        break;
                    }
                    left = knot.time;
                }
            }
        }
    }
    /// follower movement = min(time, max(0, leader movement + excess gap)).
    pub(crate) fn follow(&self, gap: Distance, work: &mut PlanningWork) -> Self {
        self.follow_with_start(gap, work, None)
    }
    pub(crate) fn follow_with_start(
        &self,
        gap: Distance,
        work: &mut PlanningWork,
        mut start: Option<&mut Option<Distance>>,
    ) -> Self {
        let order = gap.cmp(zero());
        if order.is_eq() {
            return self.clone_with_start(start);
        }
        let moving = order.is_gt();
        let amount = if moving { gap } else { zero().minus(gap) };
        work.trajectory_queries += 1;
        match &self.0 {
            Repr::Uniform {
                duration,
                moving: state,
            } => {
                let capacity = if moving {
                    duration.minus(if *state { *duration } else { zero() })
                } else if *state {
                    *duration
                } else {
                    zero()
                };
                if amount.cmp(capacity).is_gt() {
                    return Self::uniform_with_start(*duration, moving, work, start);
                }
                let mut result =
                    Self::uniform_with_start(amount, moving, work, start.as_deref_mut());
                result.append_clipped(
                    (zero(), *duration, *state),
                    (amount, *duration),
                    work,
                    start,
                );
                return result;
            }
            Repr::Two {
                duration,
                cut,
                first_moving,
            } => {
                let end = if *first_moving {
                    *cut
                } else {
                    duration.minus(*cut)
                };
                let capacity = if moving { duration.minus(end) } else { end };
                if amount.cmp(capacity).is_gt() {
                    return Self::uniform_with_start(*duration, moving, work, start);
                }
                let begin = if *first_moving != moving {
                    amount
                } else {
                    cut.combine(amount)
                };
                let mut result =
                    Self::uniform_with_start(begin, moving, work, start.as_deref_mut());
                result.append_clipped(
                    (zero(), *cut, *first_moving),
                    (begin, *duration),
                    work,
                    start.as_deref_mut(),
                );
                result.append_clipped(
                    (*cut, *duration, !*first_moving),
                    (begin, *duration),
                    work,
                    start,
                );
                return result;
            }
            _ => {}
        }
        let duration = self.duration();
        let capacity = if moving {
            duration.minus(self.end())
        } else {
            self.end()
        };
        if amount.cmp(capacity).is_gt() {
            return Self::uniform_with_start(duration, moving, work, start);
        }
        let (cut, first) = self.inverse_with_capacity(amount, !moving);
        let mut result = Self::uniform_with_start(cut, moving, work, start.as_deref_mut());
        self.append_slice_from((cut, duration), &mut result, work, first, start);
        result
    }
    pub(crate) fn cap(&self, maximum: Distance, work: &mut PlanningWork) -> Self {
        self.cap_with_start(maximum, work, None)
    }
    pub(crate) fn cap_with_start(
        &self,
        maximum: Distance,
        work: &mut PlanningWork,
        mut start: Option<&mut Option<Distance>>,
    ) -> Self {
        let maximum = maximum.max(zero());
        match &self.0 {
            Repr::Uniform { duration, moving } => {
                let end = if *moving { *duration } else { zero() };
                if !maximum.cmp(end).is_lt() {
                    return self.clone_with_start(start);
                }
                work.trajectory_queries += 1;
                if let Some(start) = start.as_deref_mut() {
                    *start = None;
                }
                let mut result = Self::default();
                if maximum.cmp(zero()).is_gt() {
                    result.append_clipped(
                        (zero(), *duration, *moving),
                        (zero(), maximum),
                        work,
                        start,
                    );
                }
                result.append(duration.minus(maximum), false, work);
                return result;
            }
            Repr::Two {
                duration,
                cut,
                first_moving,
            } => {
                let end = if *first_moving {
                    *cut
                } else {
                    duration.minus(*cut)
                };
                if !maximum.cmp(end).is_lt() {
                    return self.clone_with_start(start);
                }
                work.trajectory_queries += 1;
                let finish = if !maximum.cmp(zero()).is_gt() {
                    zero()
                } else if *first_moving {
                    maximum
                } else {
                    cut.combine(maximum)
                };
                if let Some(start) = start.as_deref_mut() {
                    *start = None;
                }
                let mut result = Self::default();
                if finish.cmp(zero()).is_gt() {
                    result.append_clipped(
                        (zero(), *cut, *first_moving),
                        (zero(), finish),
                        work,
                        start.as_deref_mut(),
                    );
                    result.append_clipped(
                        (*cut, *duration, !*first_moving),
                        (zero(), finish),
                        work,
                        start,
                    );
                }
                result.append(duration.minus(finish), false, work);
                return result;
            }
            _ => {}
        }
        if !maximum.cmp(self.end()).is_lt() {
            return self.clone_with_start(start);
        }
        work.trajectory_queries += 1;
        let cut = if maximum.cmp(zero()).is_gt() {
            self.inverse_with_capacity(maximum, true).0
        } else {
            zero()
        };
        if let Some(start) = start.as_deref_mut() {
            *start = None;
        }
        let mut result = Self::default();
        self.append_slice_from((zero(), cut), &mut result, work, Some(0), start);
        result.append(self.duration().minus(cut), false, work);
        result
    }
    pub(crate) fn gated(
        leader: &Position,
        start: Distance,
        boundary: Distance,
        admission: Distance,
        minimum: Distance,
        work: &mut PlanningWork,
    ) -> Self {
        let approach = boundary.min(admission);
        let mut result = Self::uniform(approach, true, work);
        result.append(admission.minus(approach), false, work);
        let mut suffix = Self::default();
        leader
            .curve
            .append_slice(admission, leader.curve.duration(), &mut suffix, work);
        let gap = leader
            .at(admission, work)
            .minus(start.combine(boundary))
            .minus(minimum);
        let continuation = suffix.follow(gap, work);
        continuation.append_slice(zero(), continuation.duration(), &mut result, work);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_returns_first_movement_at_exact_and_compensated_cuts() {
        let mut work = PlanningWork::default();
        let small = Distance::new(2f64.powi(-60));
        for first_moving in [false, true] {
            let mut curve = Curve::default();
            for i in 0..8 {
                curve.append(
                    if i % 3 == 0 {
                        small
                    } else {
                        Distance::new(0.25)
                    },
                    (i % 2 == 0) == first_moving,
                    &mut work,
                );
                for gap in [
                    zero(),
                    small,
                    zero().minus(small),
                    Distance::new(0.25),
                    Distance::new(-0.25),
                ] {
                    let mut start = Some(Distance::new(-1.0));
                    let followed = curve.follow_with_start(gap, &mut work, Some(&mut start));
                    assert_eq!(
                        start.map(|d| (d.main.to_bits(), d.correction.to_bits())),
                        followed
                            .movement_start(&mut work)
                            .map(|d| (d.main.to_bits(), d.correction.to_bits()))
                    );
                    for maximum in [zero(), small, Distance::new(0.25), curve.end()] {
                        let capped = followed.cap_with_start(maximum, &mut work, Some(&mut start));
                        assert_eq!(
                            start.map(|d| (d.main.to_bits(), d.correction.to_bits())),
                            capped
                                .movement_start(&mut work)
                                .map(|d| (d.main.to_bits(), d.correction.to_bits()))
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn arbitrary_intervals_match_pointwise_follow_cap_and_inverse() {
        let mut work = PlanningWork::default();
        let mut curve = Curve::default();
        for i in 0..1024 {
            curve.append(Distance::new(1.0 / 1024.0), i % 2 == 0, &mut work);
        }
        assert_eq!(curve.interval_count(), 1024);
        for gap in [-0.125, 0.0, 0.125, 0.75] {
            let next = curve.follow(Distance::new(gap), &mut work);
            let capped = next.cap(Distance::new(0.1), &mut work);
            for i in 0..=2048 {
                let time = Distance::new(i as f64 / 2048.0);
                let expected = time.min(
                    curve
                        .at(time, &mut work)
                        .combine(Distance::new(gap))
                        .max(zero()),
                );
                assert!(next.at(time, &mut work).minus(expected).value().abs() < 1e-14);
                assert!(
                    capped
                        .at(time, &mut work)
                        .minus(expected.min(Distance::new(0.1)))
                        .value()
                        .abs()
                        < 1e-14
                );
            }
        }
        for i in 1..=512 {
            let amount = Distance::new(i as f64 / 1024.0);
            assert_eq!(
                curve.arrival(amount, &mut work).unwrap().value(),
                (2 * i - 1) as f64 / 1024.0
            );
            assert_eq!(
                curve.inverse(amount, false, &mut work).unwrap().value(),
                (2 * i) as f64 / 1024.0
            );
        }
        assert_eq!(curve.arrival(zero(), &mut work).unwrap().value(), 0.0);
        assert!(curve.arrival(Distance::new(0.5001), &mut work).is_none());
        assert_eq!(work.trajectory_nodes, 0);
        assert_eq!(work.query_depth, 0);
        assert_eq!(std::mem::size_of::<Curve>(), 40);
    }

    #[test]
    fn delayed_gate_keeps_three_intervals_and_cleans_up_owned_buffers() {
        let before = crate::allocation::trajectory_counts();
        let mut work = PlanningWork::default();
        {
            let leader = Position {
                start: Distance::new(0.25),
                curve: Curve::uniform(Distance::new(1.0), true, &mut work),
            };
            let gate = Curve::gated(
                &leader,
                zero(),
                Distance::new(0.1),
                Distance::new(0.3),
                Distance::new(0.25),
                &mut work,
            );
            assert_eq!(gate.interval_count(), 3);
            assert_eq!(gate.at(Distance::new(0.2), &mut work).value(), 0.1);
            assert!(
                gate.at(Distance::new(0.4), &mut work)
                    .minus(Distance::new(0.2))
                    .value()
                    .abs()
                    < 1e-14
            );
            let clone = gate.clone();
            assert_eq!(clone.interval_count(), 3);
        }
        let after = crate::allocation::trajectory_counts();
        assert_eq!(
            after.buffers - before.buffers,
            after.released - before.released
        );
        assert!(after.bytes > before.bytes);
    }

    #[test]
    fn inline_queries_preserve_sub_ulp_progress_and_earliest_arrival() {
        let mut work = PlanningWork::default();
        let small = Distance::new(2f64.powi(-60));
        let cut = Distance::new(1.0);
        let mut curve = Curve::uniform(cut, false, &mut work);
        curve.append(small, true, &mut work);
        assert!(curve.end().cmp(small).is_eq());
        assert!(
            curve
                .arrival(small, &mut work)
                .unwrap()
                .cmp(cut.combine(small))
                .is_eq()
        );
        assert!(curve.at(cut.combine(small), &mut work).cmp(small).is_eq());
        let before = crate::allocation::trajectory_counts();
        let capped = curve.cap(small, &mut work);
        let followed = capped.follow(zero(), &mut work);
        assert_eq!(followed.interval_count(), 2);
        assert_eq!(
            before.buffers,
            crate::allocation::trajectory_counts().buffers
        );
    }
}
