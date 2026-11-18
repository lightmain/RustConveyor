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

/// Small-world, per-item conservative ring oracle. Explicit flat interval
/// lists deliberately copy curves. No production queues, planners, topology
/// algorithms, tiny time steps or maximum synchronous ring solve are used.
#[derive(Clone)]
struct Trace {
    spans: Vec<(f64, bool)>,
}
impl Trace {
    fn uniform(dt: f64, moving: bool) -> Self {
        Self {
            spans: vec![(dt, moving)],
        }
    }
    fn end(&self) -> f64 {
        self.spans.iter().filter(|x| x.1).map(|x| x.0).sum()
    }
    fn arrival(&self, amount: f64) -> Option<f64> {
        if amount <= 0.0 {
            return Some(0.0);
        }
        let mut movement = 0.0;
        let mut time = 0.0;
        for &(duration, moving) in &self.spans {
            if moving && movement + duration >= amount {
                return Some(time + amount - movement);
            }
            if moving {
                movement += duration;
            }
            time += duration;
        }
        None
    }
    fn follow(&self, gap: f64) -> Self {
        let mut stopped_budget = gap.max(0.0);
        let mut spans = Vec::new();
        for &(duration, moving) in &self.spans {
            if moving {
                spans.push((duration, true));
            } else {
                let used = duration.min(stopped_budget);
                if used > 0.0 {
                    spans.push((used, true));
                }
                if duration > used {
                    spans.push((duration - used, false));
                }
                stopped_budget -= used;
            }
        }
        Self { spans }
    }
    fn cap(&self, amount: f64) -> Self {
        let Some(cut) = self.arrival(amount.max(0.0)) else {
            return self.clone();
        };
        let mut time = 0.0;
        let mut spans = Vec::new();
        for &(duration, moving) in &self.spans {
            let keep = (cut - time).clamp(0.0, duration);
            if keep > 0.0 {
                spans.push((keep, moving));
            }
            if keep < duration {
                spans.push((duration - keep, false));
            }
            time += duration;
        }
        Self { spans }
    }
    fn movement_start(&self) -> Option<f64> {
        let mut time = 0.0;
        for &(duration, moving) in &self.spans {
            if duration > 0.0 && moving {
                return Some(time);
            }
            time += duration;
        }
        None
    }
}
#[derive(Clone)]
struct Point {
    start: f64,
    trace: Trace,
}
#[derive(Clone)]
struct RingPrediction {
    points: Vec<(ItemId, Point, bool)>,
    tail: Point,
}
pub struct RingReference {
    /// Logical order along the ring is also fixed key order.
    pub queues: Vec<Vec<(ItemId, f64)>>,
    pub lengths: Vec<f64>,
    pub minimum: f64,
}
impl RingReference {
    fn predict(&self, i: usize, dt: f64, frontiers: &[Option<Point>]) -> RingPrediction {
        let down = (i + 1) % self.queues.len();
        let mut ahead = frontiers[down].clone().unwrap_or_else(|| Point {
            start: self.queues[down]
                .last()
                .expect("oracle uses occupied rings")
                .1,
            trace: Trace::uniform(dt, false),
        });
        let mut points = Vec::new();
        let mut departures = 0;
        for &(item, position) in &self.queues[i] {
            let start = position - self.lengths[i];
            let mut trace = ahead.trace.follow(ahead.start - start - self.minimum);
            if departures == 2 {
                trace = trace.cap(-start);
            }
            let leaves = departures < 2 && trace.arrival(-start).is_some();
            departures += usize::from(leaves);
            let point = Point { start, trace };
            points.push((item, point.clone(), leaves));
            ahead = point;
        }
        let tail = Point {
            start: ahead.start + self.lengths[i],
            trace: ahead.trace,
        };
        RingPrediction { points, tail }
    }
    fn finalize(
        &self,
        i: usize,
        prediction: RingPrediction,
        plans: &mut [Option<RingPrediction>],
        frontiers: &mut [Option<Point>],
        ready: &mut std::collections::VecDeque<usize>,
    ) {
        frontiers[i] = Some(prediction.tail.clone());
        for (_, point, leaves) in &prediction.points {
            if *leaves {
                frontiers[(i + 1) % plans.len()] = Some(point.clone());
            }
        }
        plans[i] = Some(prediction);
        let up = (i + plans.len() - 1) % plans.len();
        if plans[up].is_none() {
            ready.push_back(up);
        }
    }
    pub fn step(&mut self, dt: f64) {
        let count = self.queues.len();
        let mut plans = vec![None; count];
        let mut frontiers = vec![None; count];
        let mut ready = std::collections::VecDeque::new();
        let mut seeds = Vec::new();
        for i in 0..count {
            let prediction = self.predict(i, dt, &frontiers);
            if let Some(time) = prediction.tail.trace.movement_start() {
                seeds.push((time, i, prediction));
            }
        }
        seeds.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (_, i, prediction) in seeds {
            if plans[i].is_some() {
                continue;
            }
            self.finalize(i, prediction, &mut plans, &mut frontiers, &mut ready);
            while let Some(i) = ready.pop_front() {
                if plans[i].is_none() {
                    let prediction = self.predict(i, dt, &frontiers);
                    self.finalize(i, prediction, &mut plans, &mut frontiers, &mut ready);
                }
            }
        }
        for i in 0..count {
            if plans[i].is_none() {
                let prediction = self.predict(i, dt, &frontiers);
                self.finalize(i, prediction, &mut plans, &mut frontiers, &mut ready);
            }
        }
        let mut queues = vec![Vec::new(); count];
        for (i, plan) in plans.into_iter().enumerate() {
            for (item, point, leaves) in plan.unwrap().points {
                let position = point.start + point.trace.end();
                if leaves {
                    queues[(i + 1) % count].push((item, position));
                } else {
                    queues[i].push((item, position + self.lengths[i]));
                }
            }
        }
        for queue in &mut queues {
            queue.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        self.queues = queues;
    }
}
