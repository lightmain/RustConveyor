//! Topology is retained across frames; only changed queue boundaries refresh seeds.
use crate::item_queue::Distance;
use crate::motion_plan::PlanningWork;
use crate::ports::{EntryPolicy, Output};
use crate::simulation::Simulator;
use crate::{Error, SegmentId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

pub(crate) struct Topology {
    pub ids: Rc<Vec<SegmentId>>,
    pub slots: Rc<BTreeMap<SegmentId, usize>>,
    pub terminals: Vec<usize>,
    pub branch: bool,
    residual: Vec<bool>,
    upstream: Vec<Vec<usize>>,
    bytes: usize,
}

#[derive(Default)]
pub(crate) struct Cache {
    topology: Option<Rc<Topology>>,
    pub branch: Option<Rc<crate::branch_plan::Graph>>,
    candidates: BTreeSet<usize>,
    dirty: Vec<usize>,
    marked: Vec<bool>,
}
impl Cache {
    pub fn invalidate(&mut self) {
        *self = Self::default();
    }
    pub fn changed(&mut self, id: SegmentId) {
        let Some(t) = &self.topology else { return };
        if t.branch {
            return;
        }
        let Some(&i) = t.slots.get(&id) else { return };
        let mut mark = |i: usize| {
            if t.residual[i] && !self.marked[i] {
                self.marked[i] = true;
                self.dirty.push(i);
            }
        };
        mark(i);
        // An empty downstream's static frontier includes one adjacent segment.
        for &a in &t.upstream[i] {
            mark(a);
            for &b in &t.upstream[a] {
                mark(b);
            }
        }
    }
    pub fn prepare(
        &mut self,
        sim: &Simulator,
        work: &mut PlanningWork,
    ) -> Result<Rc<Topology>, Error> {
        if self.topology.is_none() {
            let ids: Rc<Vec<_>> = Rc::new(sim.logical_ids().collect());
            let slots: Rc<BTreeMap<_, _>> =
                Rc::new(ids.iter().enumerate().map(|(i, &id)| (id, i)).collect());
            let mut terminals = Vec::new();
            let mut upstream = vec![Vec::new(); ids.len()];
            let mut branch = false;
            for (i, &id) in ids.iter().enumerate() {
                let o = sim.segment_view(id)?;
                branch |= o.is_centerline() || o.output_count() > 1 || o.input_count() > 2;
                if !matches!(o.output, Output::Downstream { .. }) {
                    terminals.push(i);
                }
                for input in o.inputs {
                    if let Some((source, _)) = input.source() {
                        upstream[i].push(*slots.get(&source).ok_or(Error::Invariant)?);
                    }
                }
            }
            let mut residual = vec![true; ids.len()];
            if !branch {
                let mut ready: VecDeque<_> = terminals.iter().copied().collect();
                while let Some(i) = ready.pop_front() {
                    if !residual[i] {
                        continue;
                    }
                    residual[i] = false;
                    ready.extend(upstream[i].iter().copied());
                }
                self.dirty.extend((0..ids.len()).filter(|&i| residual[i]));
                self.marked = residual.clone();
            } else {
                self.marked = vec![false; ids.len()];
            }
            let bytes = ids.capacity() * std::mem::size_of::<SegmentId>()
                + slots.len() * std::mem::size_of::<(SegmentId, usize)>()
                + terminals.capacity() * std::mem::size_of::<usize>()
                + residual.capacity() * std::mem::size_of::<bool>()
                + upstream.capacity() * std::mem::size_of::<Vec<usize>>()
                + upstream
                    .iter()
                    .map(|v| v.capacity() * std::mem::size_of::<usize>())
                    .sum::<usize>();
            self.topology = Some(Rc::new(Topology {
                ids,
                slots,
                terminals,
                branch,
                residual,
                upstream,
                bytes,
            }));
            work.cache_rebuilds += 1;
        }
        let t = self.topology.as_ref().unwrap().clone();
        for i in self.dirty.drain(..) {
            self.marked[i] = false;
            work.candidate_checks += 1;
            let candidate = eligible(sim, t.ids[i])?;
            let changed = if candidate {
                self.candidates.insert(i)
            } else {
                self.candidates.remove(&i)
            };
            work.candidate_updates += u64::from(changed);
        }
        work.cache_bytes = t.bytes
            + (self.candidates.len() + self.dirty.capacity()) * std::mem::size_of::<usize>()
            + self.marked.capacity() * std::mem::size_of::<bool>();
        Ok(t)
    }
    pub fn candidates(&self) -> Vec<usize> {
        self.candidates.iter().copied().collect()
    }
}

/// After terminal propagation, every unresolved source has an unresolved
/// downstream. Its first prediction therefore sees a stationary frontier.
/// With no delayed downstream movement, a movable tail starts at time zero.
fn eligible(sim: &Simulator, id: SegmentId) -> Result<bool, Error> {
    let o = sim.segment_view(id)?;
    if o.queue.is_empty() {
        return Ok(true);
    }
    if sim.config().speed == 0.0 {
        return Ok(false);
    }
    let zero = Distance::default();
    if o.queue.excess_compensated().cmp(zero).is_gt() {
        return Ok(true);
    }
    let head = o.queue.head_compensated().ok_or(Error::Invariant)?;
    Ok(match o.output {
        Output::Downstream { segment, .. } => {
            let down = sim.segment_view(segment)?;
            if down.entry != EntryPolicy::Single {
                head.cmp(zero).is_gt()
            } else {
                let mut start = down.queue.remaining_distance(down.metric_length());
                if down.queue.is_empty() {
                    start = Distance::new(down.metric_length())
                        .combine(Distance::new(sim.config().minimum));
                    if let Output::Downstream { segment, .. } = down.output {
                        let next = sim.segment_view(segment)?;
                        if next.entry == EntryPolicy::Single {
                            start = Distance::new(down.metric_length()).combine(
                                if next.queue.is_empty() {
                                    Distance::new(next.metric_length())
                                } else {
                                    next.queue.remaining_distance(next.metric_length())
                                },
                            );
                        }
                    }
                }
                start
                    .minus(zero.minus(head))
                    .minus(Distance::new(sim.config().minimum))
                    .cmp(zero)
                    .is_gt()
            }
        }
        Output::Consumer {
            enabled: true,
            quota,
        } if quota > 0 => true,
        _ => head.cmp(zero).is_gt(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_plan::{Curve, Position};
    use crate::segment::{self, Permit};
    use crate::simulation::Config;

    #[test]
    fn candidate_condition_matches_complete_static_prediction() {
        let mut rng = 19u64;
        for minimum in [0.25f64, 1.0 / 3.0, 0.1] {
            for speed in [0.0, 0.01, 1.0] {
                for _ in 0..2000 {
                    rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let head = [
                        0.0,
                        minimum,
                        f64::from_bits(minimum.to_bits() - 1),
                        f64::from_bits(minimum.to_bits() + 1),
                        1e-30,
                    ][rng as usize % 5];
                    let mut s = Simulator::new(Config {
                        minimum,
                        speed,
                        dt: 0.01,
                    })
                    .unwrap();
                    let gaps = if rng & 8 == 0 {
                        vec![]
                    } else {
                        vec![head, minimum + if rng & 16 == 0 { 0.0 } else { 1e-14 }]
                    };
                    let a = s.add_segment(4, &gaps).unwrap();
                    let downstream = if rng & 32 == 0 { vec![] } else { vec![minimum] };
                    let b = s.add_segment(4, &downstream).unwrap();
                    s.link(a, b, 0).unwrap();
                    let o = s.object(a).unwrap();
                    let down = s.object(b).unwrap();
                    let duration = Distance::new(speed * 0.01);
                    let mut work = PlanningWork::default();
                    let start = if down.queue.is_empty() {
                        Distance::new(4.0).combine(Distance::new(minimum))
                    } else {
                        down.queue.remaining_distance(4.0)
                    };
                    let permit = Permit::Transparent(Position {
                        start,
                        curve: Curve::uniform(duration, false, &mut work),
                    });
                    let mut movement = None;
                    segment::predict_with_start(
                        &o.queue,
                        duration,
                        Distance::new(minimum),
                        permit,
                        2,
                        &mut work,
                        Some(&mut movement),
                    )
                    .unwrap();
                    assert!(movement.is_none_or(|v| v.cmp(Distance::default()).is_eq()));
                    assert_eq!(
                        eligible(&s, a).unwrap(),
                        movement.is_some() || o.queue.is_empty()
                    );
                }
            }
        }
    }

    #[test]
    fn tight_boundaries_and_empty_neighbor_match_complete_seed_prediction() {
        let minimum = 0.25f64;
        for room in [0.0, 1e-30, minimum, f64::from_bits(minimum.to_bits() + 1)] {
            for head in [0.0, minimum, minimum - room, minimum + 1e-14] {
                for excess in [0.0, 1e-30, 1e-14] {
                    for empty in [false, true] {
                        let mut s = Simulator::new(Config::default()).unwrap();
                        let a = s
                            .add_segment(4, &[head.max(0.0), minimum + excess])
                            .unwrap();
                        let distances = if empty { vec![] } else { vec![4.0 - room] };
                        let b = s.add_segment(4, &distances).unwrap();
                        let c = s.add_segment(4, &[4.0 - minimum]).unwrap();
                        if s.link(a, b, 0).is_err() {
                            continue;
                        }
                        s.link(b, c, 0).unwrap();
                        let duration = Distance::new(s.config().speed * s.config().dt);
                        let mut work = PlanningWork::default();
                        let down = s.object(b).unwrap();
                        let start = if empty {
                            Distance::new(4.0)
                                .combine(s.object(c).unwrap().queue.remaining_distance(4.0))
                        } else {
                            down.queue.remaining_distance(4.0)
                        };
                        let mut movement = None;
                        let o = s.object(a).unwrap();
                        segment::predict_with_start(
                            &o.queue,
                            duration,
                            Distance::new(minimum),
                            Permit::Transparent(Position {
                                start,
                                curve: Curve::uniform(duration, false, &mut work),
                            }),
                            2,
                            &mut work,
                            Some(&mut movement),
                        )
                        .unwrap();
                        assert!(movement.is_none_or(|v| v.cmp(Distance::default()).is_eq()));
                        assert_eq!(
                            eligible(&s, a).unwrap(),
                            movement.is_some(),
                            "room={room} head={head} excess={excess} empty={empty}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn incremental_candidates_match_rebuilt_candidates_through_motion_and_edits() {
        use crate::topology::Edit;
        use crate::{ItemId, LogicalKey};
        let setup = || {
            let mut s = Simulator::new(Config {
                dt: 1.0 / 64.0,
                minimum: 0.2499,
                ..Config::default()
            })
            .unwrap();
            s.capture_diagnostics(true);
            for ring in 0..3u128 {
                let ids: Vec<_> = (0..7)
                    .map(|i| {
                        s.add_segment_with_key(
                            LogicalKey(ring * 10 + i + 1),
                            1,
                            &[
                                0.125,
                                if i % 3 == 0 { 0.25 } else { 0.2499 },
                                0.2499,
                                0.2499,
                            ],
                        )
                        .unwrap()
                    })
                    .collect();
                for i in 0..ids.len() {
                    s.link(ids[i], ids[(i + 1) % ids.len()], 0).unwrap();
                }
            }
            let a = s.add_segment_with_key(LogicalKey(100), 2, &[]).unwrap();
            let b = s.add_segment_with_key(LogicalKey(101), 2, &[1.0]).unwrap();
            s.link(a, b, 0).unwrap();
            s
        };
        let mut cached = setup();
        let mut rebuilt = setup();
        for tick in 0..1500 {
            let edit = match tick {
                400 => Some(Edit::Unlink {
                    upstream: SegmentId(7),
                }),
                800 => Some(Edit::Link {
                    upstream: SegmentId(7),
                    downstream: SegmentId(1),
                    input: 0,
                }),
                _ => None,
            };
            rebuilt.planning_cache.get_mut().invalidate();
            let a = cached.step(edit, None).unwrap();
            let b = rebuilt.step(edit, None).unwrap();
            assert_eq!(a.stats, b.stats);
            assert_eq!(
                a.reservations
                    .iter()
                    .map(|r| (r.item, r.source, r.target, r.time.to_bits()))
                    .collect::<Vec<_>>(),
                b.reservations
                    .iter()
                    .map(|r| (r.item, r.source, r.target, r.time.to_bits()))
                    .collect::<Vec<_>>()
            );
            let exact = |s: &Simulator| {
                s.export()
                    .unwrap()
                    .into_iter()
                    .map(|(id, segment, position)| (id, segment, position.to_bits()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(exact(&cached), exact(&rebuilt), "{tick}");
            assert_eq!(
                cached.locate(ItemId(1)).unwrap(),
                rebuilt.locate(ItemId(1)).unwrap()
            );
            if tick != 0 && edit.is_none() {
                assert_eq!(a.planning.cache_rebuilds, 0);
            }
            cached.validate().unwrap();
        }
    }
}
