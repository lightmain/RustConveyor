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
    let mut plan = Motion::default();
    let mut previous: Option<Position> = None;
    let mut ordinal = 0;
    while ordinal < queue.len() {
        work.boundary_queries += 1;
        let distance = queue.prefix_compensated(ordinal + 1)?;
        let start = Distance::default().minus(distance);
        let mut curve = if let Some(previous) = &previous {
            previous
                .curve
                .follow(previous.start.minus(start).minus(minimum), work)
        } else {
            match &permit {
                Permit::Transparent(ahead) | Permit::Junction(ahead) | Permit::Approach(ahead) => {
                    ahead
                        .curve
                        .follow(ahead.start.minus(start).minus(minimum), work)
                }
                Permit::Gate(Some(curve)) => curve.clone(),
                _ => Curve::uniform(duration, true, work),
            }
        };
        let allowance = match &permit {
            Permit::Closed | Permit::Approach(_) | Permit::StopAt(_) => 0,
            Permit::Consumer(quota) => (*quota).min(output_limit),
            Permit::Transparent(_) => output_limit,
            Permit::Junction(_) => 1.min(output_limit),
            Permit::Gate(curve) => usize::from(curve.is_some()).min(output_limit),
        };
        if ordinal >= allowance {
            let margin = match &permit {
                Permit::StopAt(margin) => *margin,
                Permit::Junction(_) => minimum,
                _ => Distance::default(),
            };
            let maximum = distance.minus(margin).max(Distance::default());
            curve = curve.cap(maximum, work);
        }
        let profile = Position { start, curve };
        let arrival = if ordinal < allowance {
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
                .minus(queue.head_compensated().ok_or(Error::Invariant)?)
                .minus(Distance::scaled(ordinal, minimum.value()));
            let gap = queue
                .excess_compensated()
                .minus(used)
                .max(Distance::default());
            plan.tail = Some(Position {
                start: Distance::default().minus(queue.prefix_compensated(queue.len())?),
                curve: profile.curve.follow(gap, work),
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
        let head = departure
            .profile
            .curve
            .at(departure.time, work)
            .minus(departure.profile.curve.at(previous, work));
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
        let head = anchor.curve.end().minus(anchor.curve.at(previous, work));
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
