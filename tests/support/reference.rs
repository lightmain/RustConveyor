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
        let mut offsets = Vec::with_capacity(self.lengths.len() + 1);
        offsets.push(0.0);
        for length in &self.lengths {
            offsets.push(offsets.last().unwrap() + length);
        }
        let length = *offsets.last().unwrap();
        let mut all = Vec::new();
        for i in (0..self.queues.len()).rev() {
            all.extend(self.queues[i].drain(..).map(|(id, p)| (id, p + offsets[i])));
        }
        let mut quota = usize::from(consumer);
        let mut ahead = length + 0.25;
        for (id, position) in all {
            let next = (position + delta).min(ahead - 0.25);
            if quota > 0 && next >= length {
                quota -= 1;
                self.consumed += 1;
                continue;
            }
            let i = (offsets.partition_point(|&o| o <= next) - 1).min(self.queues.len() - 1);
            self.queues[i].push((id, next - offsets[i]));
            ahead = next;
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
