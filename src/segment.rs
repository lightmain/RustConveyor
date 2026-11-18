use crate::item_queue::{ItemQueue, Journal};
use crate::{Error, ItemId};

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
