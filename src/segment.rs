use crate::item_queue::Distance;
use crate::item_queue::{ItemQueue, Journal};
use crate::motion_plan::{Curve, PlanningWork, Position};
use crate::ports::Output;
use crate::{Error, ItemId};

#[derive(Clone)]
pub(crate) enum Permit {
    Closed,
    Consumer(usize),
    Transparent(Position),
    /// One crossing, with unreserved followers held at the waiting line.
    Junction(Position),
    Gate(Option<Curve>),
    Approach(Position),
    StopAt(Distance),
}
#[derive(Clone)]
pub(crate) struct Departure {
    pub item: ItemId,
    pub time: Distance,
    /// Position relative to the source's outlet, including continuation.
    pub profile: Position,
    pub output_slot: usize,
    pub target: Output,
    pub attempt: usize,
}
#[derive(Clone, Default)]
pub(crate) struct Motion {
    pub departures: Vec<Departure>,
    pub anchor: Option<Position>,
    pub tail: Option<Position>,
}

/// Only the constant-size output window and a root/prefix excess are read.
/// Δ<=minimum bounds departures by two, including both endpoint events.
pub(crate) fn predict(
    queue: &ItemQueue,
    duration: Distance,
    minimum: Distance,
    permit: Permit,
    output_limit: usize,
    work: &mut PlanningWork,
) -> Result<Motion, Error> {
    predict_with_start(queue, duration, minimum, permit, output_limit, work, None)
}

pub(crate) fn predict_with_start(
    queue: &ItemQueue,
    duration: Distance,
    minimum: Distance,
    permit: Permit,
    output_limit: usize,
    work: &mut PlanningWork,
    mut movement_start: Option<&mut Option<Distance>>,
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
        Permit::Transparent(_) => output_limit,
        Permit::Junction(_) => 1.min(output_limit),
        Permit::Gate(curve) => usize::from(curve.is_some()).min(output_limit),
    };
    let margin = match &permit {
        Permit::StopAt(margin) => *margin,
        Permit::Junction(_) => minimum,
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
            previous.curve.follow_with_start(
                previous.start.minus(start).minus(minimum),
                work,
                movement_start.as_deref_mut(),
            )
        } else {
            match &permit {
                Permit::Transparent(ahead) | Permit::Junction(ahead) | Permit::Approach(ahead) => {
                    ahead.curve.follow_with_start(
                        ahead.start.minus(start).minus(minimum),
                        work,
                        movement_start.as_deref_mut(),
                    )
                }
                Permit::Gate(Some(curve)) => curve.clone_with_start(movement_start.as_deref_mut()),
                _ => Curve::uniform_with_start(duration, true, work, movement_start.as_deref_mut()),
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
        let profile = Position { start, curve };
        // No trajectory can move farther than duration in this frame.
        let arrival = if ordinal < allowance && !distance.cmp(duration).is_gt() {
            profile.curve.arrival(distance, work)
        } else {
            None
        };
        if let Some(time) = arrival {
            if ordinal >= 2 {
                return Err(Error::Invariant);
            }
            plan.departures.push(Departure {
                item: queue.at(ordinal)?.0,
                time,
                profile: profile.clone(),
                output_slot: 0,
                target: Output::Free,
                attempt: 1,
            });
            previous = Some(profile);
            ordinal += 1;
        } else {
            let used = distance
                .minus(head_distance)
                .minus(Distance::scaled(ordinal, minimum.value()));
            let gap = queue
                .excess_compensated()
                .minus(used)
                .max(Distance::default());
            plan.tail = Some(Position {
                start: Distance::default().minus(queue.prefix_compensated(count)?),
                curve: profile
                    .curve
                    .follow_with_start(gap, work, movement_start.as_deref_mut()),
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
    journal: &mut Journal,
    work: &mut PlanningWork,
) -> Result<(), Error> {
    let mut previous = Distance::default();
    for departure in &motion.departures {
        let before = if previous.main == 0.0 && previous.correction == 0.0 {
            Distance::default()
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
            departure
                .time
                .minus(previous)
                .minus(head)
                .max(Distance::default()),
            journal,
        )?;
        queue.set_head_distance(0.0, journal)?;
        if queue.pop(journal)? != Some(departure.item) {
            return Err(Error::Invariant);
        }
        previous = departure.time;
    }
    if let Some(anchor) = &motion.anchor {
        let before = if previous.main == 0.0 && previous.correction == 0.0 {
            Distance::default()
        } else {
            anchor.curve.at(previous, work)
        };
        let head = anchor.curve.end().minus(before);
        queue.subtract_head_compensated(head, journal)?;
        queue.compress_compensated(
            duration
                .minus(previous)
                .minus(head)
                .max(Distance::default()),
            journal,
        )?;
    }
    Ok(())
}

/// Departure quota is bounded by configuration. A new head spends only the
/// remaining displacement; blocked followers shrink gaps via lazy AVL ranges.
pub fn advance(
    queue: &mut ItemQueue,
    movement: f64,
    quota: usize,
    journal: &mut Journal,
) -> Result<Vec<ItemId>, Error> {
    if !movement.is_finite() || movement < 0.0 {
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
        queue.set_head_distance(0.0, journal)?;
        if departed.len() < quota {
            departed.push(queue.pop(journal)?.ok_or(Error::Invariant)?);
        } else {
            queue.compress(remaining, journal)?;
            break;
        }
    }
    Ok(departed)
}
