use crate::item_queue::Distance;
use crate::item_queue::{ItemQueue, Journal};
use crate::motion_plan::{Curve, PlanningWork, Position};
use crate::ports::Output;
use crate::{Error, ItemId, ItemTag};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
pub(crate) enum Permit {
    Closed,
    Consumer(usize),
    Transparent {
        ahead: Position,
        down_step: Distance,
        split_release: bool,
    },
    /// One crossing, with unreserved followers held at the waiting line.
    Junction {
        ahead: Position,
        down_step: Distance,
    },
    Gate(Option<Curve>),
    Approach(Position),
    StopAt(Distance),
}
#[derive(Clone)]
pub(crate) struct Departure {
    pub item: ItemId,
    pub tag: ItemTag,
    pub time: Distance,
    /// Position relative to the source's outlet, including continuation.
    pub profile: Position,
    pub output_slot: usize,
    pub target: Output,
    pub attempt: usize,
}

type EventBuffer = crate::inline_vec::InlineVec<Departure, 2>;

#[derive(Default)]
struct EventPool {
    // Boxes keep active leases compact and avoid moving event storage on reuse.
    #[allow(clippy::vec_box)]
    available: RefCell<Vec<Box<EventBuffer>>>,
    allocated: Cell<usize>,
}
#[derive(Clone, Default)]
pub(crate) struct DeparturePool(Rc<EventPool>);
impl DeparturePool {
    fn acquire(&self) -> Box<EventBuffer> {
        self.0.available.borrow_mut().pop().unwrap_or_else(|| {
            self.0.allocated.set(self.0.allocated.get() + 1);
            Box::default()
        })
    }
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<EventPool>()
            + self.0.allocated.get() * std::mem::size_of::<EventBuffer>()
            + self.0.available.borrow().capacity() * std::mem::size_of::<Box<EventBuffer>>()
    }
}

/// Empty motions carry no event allocation or pool reference. Each nonempty
/// lease owns its events, drops their curves, and returns only the empty box.
#[derive(Default)]
pub(crate) struct Departures {
    storage: Option<(Box<EventBuffer>, DeparturePool)>,
}
impl Departures {
    pub fn push(&mut self, event: Departure, pool: &DeparturePool) -> Result<(), Error> {
        let (buffer, _) = self
            .storage
            .get_or_insert_with(|| (pool.acquire(), pool.clone()));
        buffer.push(event)
    }
    fn as_slice(&self) -> &[Option<Departure>] {
        self.storage
            .as_ref()
            .map_or(&[], |(buffer, _)| buffer.as_slice())
    }
    fn as_mut_slice(&mut self) -> &mut [Option<Departure>] {
        self.storage
            .as_mut()
            .map_or(&mut [], |(buffer, _)| buffer.as_mut_slice())
    }
    pub fn is_empty(&self) -> bool {
        self.storage
            .as_ref()
            .is_none_or(|(buffer, _)| buffer.is_empty())
    }
    pub fn first(&self) -> Option<&Departure> {
        self.storage.as_ref().and_then(|(buffer, _)| buffer.first())
    }
    pub fn iter(&self) -> std::iter::Flatten<std::slice::Iter<'_, Option<Departure>>> {
        self.as_slice().iter().flatten()
    }
}
impl Clone for Departures {
    fn clone(&self) -> Self {
        let storage = self.storage.as_ref().map(|(source, pool)| {
            let mut buffer = pool.acquire();
            buffer.clone_from(source);
            (buffer, pool.clone())
        });
        Self { storage }
    }
}
impl Drop for Departures {
    fn drop(&mut self) {
        if let Some((mut buffer, pool)) = self.storage.take() {
            buffer.clear();
            pool.0.available.borrow_mut().push(buffer);
        }
    }
}
impl<'a> IntoIterator for &'a Departures {
    type Item = &'a Departure;
    type IntoIter = std::iter::Flatten<std::slice::Iter<'a, Option<Departure>>>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a> IntoIterator for &'a mut Departures {
    type Item = &'a mut Departure;
    type IntoIter = std::iter::Flatten<std::slice::IterMut<'a, Option<Departure>>>;
    fn into_iter(self) -> Self::IntoIter {
        self.as_mut_slice().iter_mut().flatten()
    }
}
#[derive(Clone, Default)]
pub(crate) struct Motion {
    pub departures: Departures,
    pub anchor: Option<Position>,
    pub tail: Option<Position>,
}

/// Only the constant-size output window and a root/prefix excess are read.
/// Δ<=minimum bounds departures by two, including both endpoint events.
#[allow(clippy::too_many_arguments)]
pub(crate) fn predict_pooled(
    queue: &ItemQueue,
    duration: Distance,
    step: Distance,
    minimum: Distance,
    permit: Permit,
    output_limit: usize,
    work: &mut PlanningWork,
    pool: &DeparturePool,
) -> Result<Motion, Error> {
    predict_with_start_pooled(
        queue,
        duration,
        step,
        minimum,
        permit,
        output_limit,
        work,
        None,
        pool,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn predict_with_start(
    queue: &ItemQueue,
    duration: Distance,
    step: Distance,
    minimum: Distance,
    permit: Permit,
    output_limit: usize,
    work: &mut PlanningWork,
    movement_start: Option<&mut Option<Distance>>,
) -> Result<Motion, Error> {
    predict_with_start_pooled(
        queue,
        duration,
        step,
        minimum,
        permit,
        output_limit,
        work,
        movement_start,
        &DeparturePool::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn predict_with_start_pooled(
    queue: &ItemQueue,
    duration: Distance,
    step: Distance,
    minimum: Distance,
    permit: Permit,
    output_limit: usize,
    work: &mut PlanningWork,
    mut movement_start: Option<&mut Option<Distance>>,
    pool: &DeparturePool,
) -> Result<Motion, Error> {
    let mut plan = Motion::default();
    let mut previous: Option<Position> = None;
    let count = queue.len();
    if let Some(start) = movement_start.as_deref_mut() {
        *start = None;
    }
    if count == 0 {
        return Ok(plan);
    }
    let allowance = match &permit {
        Permit::Closed | Permit::Approach(_) | Permit::StopAt(_) => 0,
        Permit::Consumer(quota) => (*quota).min(output_limit),
        Permit::Transparent { .. } => output_limit,
        Permit::Junction { .. } => 1.min(output_limit),
        Permit::Gate(curve) => usize::from(curve.is_some()).min(output_limit),
    };
    let margin = match &permit {
        Permit::StopAt(margin) => *margin,
        Permit::Junction { .. } => minimum,
        _ => Distance::default(),
    };
    let mut head_distance = Distance::default();
    let mut ordinal = 0;
    while ordinal < count {
        work.boundary_queries += 1;
        let distance = queue.prefix_compensated(ordinal + 1)?;
        if ordinal == 0 {
            head_distance = distance;
        }
        let start = Distance::default().minus(distance);
        let mut curve = if let Some(previous) = &previous {
            previous.curve.follow_speed_with_start(
                previous.start.minus(start).minus(minimum),
                step,
                work,
                movement_start.as_deref_mut(),
            )
        } else {
            match &permit {
                Permit::Transparent { ahead, .. }
                | Permit::Junction { ahead, .. }
                | Permit::Approach(ahead) => ahead.curve.follow_speed_with_start(
                    ahead.start.minus(start).minus(minimum),
                    step,
                    work,
                    movement_start.as_deref_mut(),
                ),
                Permit::Gate(Some(curve)) => curve.clone_with_start(movement_start.as_deref_mut()),
                _ => Curve::uniform_speed_with_start(
                    duration,
                    step,
                    work,
                    movement_start.as_deref_mut(),
                ),
            }
        };
        if ordinal >= allowance {
            let maximum = distance.minus(margin).max(Distance::default());
            curve = if let Some(start) = movement_start.as_deref_mut() {
                curve.cap_with_start(maximum, work, Some(start))
            } else {
                curve.cap(maximum, work)
            };
        }
        // No trajectory on this segment can reach farther than `step` in this frame.
        let arrival = if ordinal < allowance && !distance.cmp(step).is_gt() {
            curve.arrival(distance, work)
        } else {
            None
        };
        if let Some(time) = arrival {
            if ordinal >= 2 {
                return Err(Error::Invariant);
            }
            let release_curve = if let Permit::Transparent {
                split_release: true,
                ..
            } = &permit
                && ordinal + 1 < count
            {
                Some(curve.release_after(time, distance, step, work))
            } else {
                None
            };
            if let Permit::Transparent {
                ahead, down_step, ..
            }
            | Permit::Junction { ahead, down_step } = &permit
                && *down_step != step
            {
                let leader = previous.as_ref().unwrap_or(ahead);
                curve = curve.continue_after(time, distance, leader, minimum, *down_step, work);
                if let Some(s) = movement_start.as_deref_mut() {
                    *s = curve.first_movement_start();
                }
            }
            let profile = Position { start, curve };
            let (item, _, tag) = queue.at_tagged(ordinal)?;
            plan.departures.push(
                Departure {
                    item,
                    tag,
                    time,
                    profile: profile.clone(),
                    output_slot: 0,
                    target: Output::Free,
                    attempt: 1,
                },
                pool,
            )?;
            previous = Some(match release_curve {
                Some(released) => Position {
                    start,
                    curve: released,
                },
                None => profile,
            });
            ordinal += 1;
        } else {
            let profile = Position { start, curve };
            let used = distance
                .minus(head_distance)
                .minus(Distance::scaled(ordinal, minimum));
            let gap = queue
                .excess_compensated()
                .minus(used)
                .max(Distance::default());
            plan.tail = Some(Position {
                start: Distance::default().minus(queue.prefix_compensated(count)?),
                curve: profile.curve.follow_speed_with_start(
                    gap,
                    step,
                    work,
                    movement_start.as_deref_mut(),
                ),
            });
            plan.anchor = Some(profile);
            break;
        }
    }
    if plan.tail.is_none() {
        plan.tail = previous;
    }
    Ok(plan)
}

pub(crate) fn apply_motion(
    queue: &mut ItemQueue,
    motion: &Motion,
    duration: Distance,
    step: Distance,
    journal: &mut Journal,
    work: &mut PlanningWork,
) -> Result<(), Error> {
    let mut previous = Distance::ZERO;
    for departure in &motion.departures {
        let before = if previous == Distance::ZERO {
            Distance::ZERO
        } else {
            departure.profile.curve.at(previous, work)
        };
        let head = departure
            .profile
            .curve
            .at(departure.time, work)
            .minus(before);
        queue.subtract_head_compensated(head, journal)?;
        queue.compress_compensated(
            crate::trajectory::desired_travel(step, previous, departure.time, duration)
                .minus(head)
                .max(Distance::ZERO),
            journal,
        )?;
        queue.set_head_distance(0, journal)?;
        if queue.pop(journal)? != Some(departure.item) {
            return Err(Error::Invariant);
        }
        previous = departure.time;
    }
    if let Some(anchor) = &motion.anchor {
        let before = if previous == Distance::ZERO {
            Distance::ZERO
        } else {
            anchor.curve.at(previous, work)
        };
        let head = anchor.curve.end().minus(before);
        queue.subtract_head_compensated(head, journal)?;
        queue.compress_compensated(
            crate::trajectory::desired_travel(step, previous, duration, duration)
                .minus(head)
                .max(Distance::ZERO),
            journal,
        )?;
    }
    Ok(())
}

/// Departure quota is bounded by configuration. A new head spends only the
/// remaining displacement; blocked followers shrink gaps via lazy AVL ranges.
pub fn advance(
    queue: &mut ItemQueue,
    movement: i64,
    quota: usize,
    journal: &mut Journal,
) -> Result<Vec<ItemId>, Error> {
    if movement < 0 {
        return Err(Error::Numerical);
    }
    let mut remaining = movement;
    let mut departed = Vec::with_capacity(quota);
    while let Some(distance) = queue.head_distance() {
        if distance > remaining {
            queue.subtract_head(remaining, journal)?;
            break;
        }
        remaining -= distance;
        queue.set_head_distance(0, journal)?;
        if departed.len() < quota {
            departed.push(queue.pop(journal)?.ok_or(Error::Invariant)?);
        } else {
            queue.compress(remaining, journal)?;
            break;
        }
    }
    Ok(departed)
}
