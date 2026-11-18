//! Deliberately slow point-by-point model. Independent absolute positions;
//! no tree, lazy covers, distance caches or simulator operations.
use rust_conveyor::ItemId;

/// An open, equal-speed route in absolute coordinates. The storage seams do
/// not participate in movement. This is intentionally O(items) diagnostics.
pub fn continuous_route(
    positions: &[(ItemId, f64)],
    length: f64,
    minimum: f64,
    delta: f64,
) -> Vec<(ItemId, f64)> {
    let mut ahead = length + minimum;
    positions
        .iter()
        .map(|&(id, position)| {
            let next = (position + delta).min(ahead - minimum);
            ahead = next;
            (id, next)
        })
        .collect()
}

pub struct Reference {
    pub queues: Vec<Vec<(ItemId, f64)>>,
    pub lengths: Vec<f64>,
    pub last_id: u64,
    pub produced: u64,
    pub consumed: u64,
}
impl Reference {
    pub fn step(&mut self, producer: bool, consumer: bool, delta: f64) {
        let mut permits = vec![false; self.queues.len()];
        for (i, permit) in permits.iter_mut().enumerate().take(self.queues.len() - 1) {
            let next = &self.queues[i + 1];
            let space = next.last().map_or(self.lengths[i + 1], |x| x.1);
            *permit = space >= 0.25
                && self.queues[i]
                    .first()
                    .is_some_and(|x| x.1 + delta >= self.lengths[i]);
        }
        let last = permits.len() - 1;
        permits[last] = consumer;
        let mut incoming = Vec::new();
        for (i, queue) in self.queues.iter_mut().enumerate() {
            if permits[i]
                && queue
                    .first()
                    .is_some_and(|x| x.1 + delta >= self.lengths[i])
            {
                let item = queue.remove(0).0;
                if i == last {
                    self.consumed += 1;
                } else {
                    incoming.push((i + 1, item));
                }
            }
            let mut ahead = self.lengths[i] + 0.25;
            for item in queue.iter_mut() {
                item.1 = (item.1 + delta).min(ahead - 0.25);
                ahead = item.1;
            }
        }
        for (i, item) in incoming {
            self.queues[i].push((item, 0.0));
        }
        if producer {
            let space = self.queues[0].last().map_or(self.lengths[0], |x| x.1);
            if space >= 0.25 {
                self.last_id += 1;
                self.produced += 1;
                let position = if self.queues[0].is_empty() {
                    0.0
                } else {
                    space - 0.25
                };
                self.queues[0].push((ItemId(self.last_id), position));
            }
        }
    }
}
