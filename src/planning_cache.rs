//! Topology is retained across frames; only changed queue boundaries refresh seeds.
use crate::item_queue::Distance;
use crate::motion_plan::PlanningWork;
use crate::ports::{EntryPolicy, Output};
use crate::segment_view::SegmentView;
use crate::simulation::{Config, Simulator};
use crate::{Error, SegmentId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

pub(crate) struct Topology {
    pub ids: Rc<Vec<SegmentId>>,
    pub slots: Rc<BTreeMap<SegmentId, usize>>,
    pub ports: Rc<Vec<PortSlots>>,
    pub terminals: Vec<usize>,
    pub frame_duration: Distance,
    pub branch: bool,
    residual: Vec<bool>,
    upstream: Vec<Vec<usize>>,
    bytes: usize,
}

/// Port order is retained, including free and producer ports. These indexes
/// stay valid until the same topology invalidation that retires ids/slots.
#[derive(Clone, Copy, Default)]
pub(crate) struct PortSlots {
    pub inputs: [Option<usize>; 3],
    pub outputs: [Option<usize>; 3],
}

/// Borrowed queue views live only through the read-only planning phase.
/// Build fresh views after edits and center holds, before applying any motion.
pub(crate) struct FrameViews<'a> {
    pub topology: Rc<Topology>,
    pub objects: Vec<SegmentView<'a>>,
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
        self.changed_slot(i);
    }
    /// Motions already carry their index in the current cached topology.
    pub fn changed_slot(&mut self, i: usize) {
        let Some(t) = &self.topology else { return };
        if t.branch {
            return;
        }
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
    pub fn prepare<'a>(
        &mut self,
        sim: &'a Simulator,
        work: &mut PlanningWork,
    ) -> Result<FrameViews<'a>, Error> {
        if self.topology.is_none() {
            let mut ids: Vec<_> = sim.logical_ids().collect();
            // Centerline scheduling uses physical endpoints, never allocated
            // segment/arm identities. Abstract experiments keep explicit keys.
            ids.sort_by_key(|&id| {
                let o = sim.object(id).unwrap();
                let endpoint = o.line_path().map(|p| {
                    let first = p.first().unwrap().arm;
                    let last = p.last().unwrap().arm;
                    (first, last)
                });
                (endpoint.is_none(), endpoint, o.key)
            });
            let ids = Rc::new(ids);
            let slots: Rc<BTreeMap<_, _>> =
                Rc::new(ids.iter().enumerate().map(|(i, &id)| (id, i)).collect());
            let mut terminals = Vec::new();
            let mut upstream = vec![Vec::new(); ids.len()];
            let mut ports = vec![PortSlots::default(); ids.len()];
            let mut steps = Vec::with_capacity(ids.len());
            let mut branch = false;
            for (i, &id) in ids.iter().enumerate() {
                let o = sim.segment_view(id)?;
                steps.push(o.step.units() as u64);
                branch |= o.output_count() > 1
                    || o.input_count() > 2
                    || (o.is_centerline() && o.entry.is_merge());
                if !matches!(o.output, Output::Downstream { .. }) {
                    terminals.push(i);
                }
                for (slot, input) in o.inputs.iter().enumerate() {
                    if let Some((source, _)) = input.source() {
                        let source = *slots.get(&source).ok_or(Error::Invariant)?;
                        ports[i].inputs[slot] = Some(source);
                        upstream[i].push(source);
                    }
                }
                for (slot, output) in ports[i]
                    .outputs
                    .iter_mut()
                    .enumerate()
                    .take(o.output_count())
                {
                    if let Output::Downstream { segment, .. } = o.output_at(slot)? {
                        *output = Some(*slots.get(&segment).ok_or(Error::Invariant)?);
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
                + ports.capacity() * std::mem::size_of::<PortSlots>()
                + terminals.capacity() * std::mem::size_of::<usize>()
                + residual.capacity() * std::mem::size_of::<bool>()
                + upstream.capacity() * std::mem::size_of::<Vec<usize>>()
                + upstream
                    .iter()
                    .map(|v| v.capacity() * std::mem::size_of::<usize>())
                    .sum::<usize>();
            let frame_duration = if steps.is_empty() {
                sim.config().step_distance()
            } else {
                crate::trajectory::frame_duration_for_steps(steps)
            };
            self.topology = Some(Rc::new(Topology {
                ids,
                slots,
                ports: Rc::new(ports),
                terminals,
                frame_duration,
                branch,
                residual,
                upstream,
                bytes,
            }));
            work.cache_rebuilds += 1;
        }
        let t = self.topology.as_ref().unwrap().clone();
        let views: Vec<_> = t
            .ids
            .iter()
            .map(|&id| sim.segment_view(id))
            .collect::<Result<_, _>>()?;
        for i in self.dirty.drain(..) {
            self.marked[i] = false;
            work.candidate_checks += 1;
            let candidate = eligible_views(sim.config(), &t.ports, &views, i)?;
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
        Ok(FrameViews {
            topology: t,
            objects: views,
        })
    }
    pub fn candidates(&self, output: &mut Vec<usize>) {
        output.clear();
        output.extend(self.candidates.iter().copied());
    }
    pub fn ports(&self) -> Rc<Vec<PortSlots>> {
        self.topology.as_ref().unwrap().ports.clone()
    }
}

/// After terminal propagation, every unresolved source has an unresolved
/// downstream. Its first prediction therefore sees a stationary frontier.
/// With no delayed downstream movement, a movable tail starts at time zero.
fn eligible_views(
    config: Config,
    ports: &[PortSlots],
    views: &[SegmentView<'_>],
    i: usize,
) -> Result<bool, Error> {
    let o = views[i];
    if o.queue.is_empty() {
        return Ok(true);
    }
    if o.step == Distance::ZERO {
        return Ok(false);
    }
    let zero = Distance::ZERO;
    let minimum = config.minimum_distance();
    if o.queue.excess_compensated().cmp(zero).is_gt() {
        return Ok(true);
    }
    let head = o.queue.head_compensated().ok_or(Error::Invariant)?;
    Ok(match o.output {
        Output::Downstream { .. } => {
            let target = ports[i].outputs[0].ok_or(Error::Invariant)?;
            let down = views[target];
            if down.entry != EntryPolicy::Single {
                head.cmp(zero).is_gt()
            } else {
                let mut start = down.queue.remaining_distance(down.length_distance());
                if down.queue.is_empty() {
                    start = down.length_distance().combine(minimum);
                    if let Some(next) = ports[target].outputs[0] {
                        let next = views[next];
                        if next.entry == EntryPolicy::Single {
                            start = down.length_distance().combine(if next.queue.is_empty() {
                                next.length_distance()
                            } else {
                                next.queue.remaining_distance(next.length_distance())
                            });
                        }
                    }
                }
                start
                    .minus(zero.minus(head))
                    .minus(minimum)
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

    fn eligible(sim: &Simulator, id: SegmentId) -> Result<bool, Error> {
        let frame = Cache::default().prepare(sim, &mut PlanningWork::default())?;
        eligible_views(
            sim.config(),
            &frame.topology.ports,
            &frame.objects,
            frame.topology.slots[&id],
        )
    }

    #[test]
    fn candidate_condition_matches_complete_static_prediction() {
        let mut rng = 19u64;
        let scale = 60_000u64;
        for minimum in [15_000u64, 20_000, 6_000] {
            for step in [0u64, 6, 600] {
                for _ in 0..2000 {
                    rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let head = [0u64, minimum, minimum - 1, minimum + 1, 1][rng as usize % 5];
                    let config = Config::fixed(scale, step, minimum);
                    let mut s = Simulator::new(config).unwrap();
                    let gaps = if rng & 8 == 0 {
                        vec![]
                    } else {
                        vec![
                            config.units_to_meters(head),
                            config.units_to_meters(minimum + u64::from(rng & 16 != 0)),
                        ]
                    };
                    let a = s.add_segment(4, &gaps).unwrap();
                    let downstream = if rng & 32 == 0 {
                        vec![]
                    } else {
                        vec![config.units_to_meters(minimum)]
                    };
                    let b = s.add_segment(4, &downstream).unwrap();
                    s.link(a, b, 0).unwrap();
                    let o = s.object(a).unwrap();
                    let down = s.object(b).unwrap();
                    let duration = config.step_distance();
                    let len4 = Distance::from_units((4 * scale) as i64);
                    let mut work = PlanningWork::default();
                    let start = if down.queue.is_empty() {
                        len4.combine(config.minimum_distance())
                    } else {
                        down.queue.remaining_distance(len4)
                    };
                    let permit = Permit::Transparent {
                        ahead: Position {
                            start,
                            curve: Curve::uniform(duration, false, &mut work),
                        },
                        down_step: down.step_distance(),
                        split_release: false,
                    };
                    let mut movement = None;
                    segment::predict_with_start(
                        &o.queue,
                        duration,
                        o.step_distance(),
                        config.minimum_distance(),
                        permit,
                        2,
                        &mut work,
                        Some(&mut movement),
                    )
                    .unwrap();
                    assert!(movement.is_none_or(|v| v == Distance::ZERO));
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
        let config = Config::default();
        let minimum = config.minimum;
        let len4 = Distance::from_units((4 * config.units_per_meter) as i64);
        for room in [0u64, 1, minimum, minimum + 1] {
            for head in [0u64, minimum, minimum.saturating_sub(room), minimum + 1] {
                for excess in [0u64, 1, 10] {
                    for empty in [false, true] {
                        let mut s = Simulator::new(config).unwrap();
                        let a = s
                            .add_segment(
                                4,
                                &[
                                    config.units_to_meters(head),
                                    config.units_to_meters(minimum + excess),
                                ],
                            )
                            .unwrap();
                        let distances = if empty {
                            vec![]
                        } else {
                            vec![config.units_to_meters(4 * config.units_per_meter - room)]
                        };
                        let b = s.add_segment(4, &distances).unwrap();
                        let c = s
                            .add_segment(
                                4,
                                &[config.units_to_meters(4 * config.units_per_meter - minimum)],
                            )
                            .unwrap();
                        if s.link(a, b, 0).is_err() {
                            continue;
                        }
                        s.link(b, c, 0).unwrap();
                        let duration = config.step_distance();
                        let mut work = PlanningWork::default();
                        let down = s.object(b).unwrap();
                        let start = if empty {
                            len4.combine(s.object(c).unwrap().queue.remaining_distance(len4))
                        } else {
                            down.queue.remaining_distance(len4)
                        };
                        let mut movement = None;
                        let o = s.object(a).unwrap();
                        segment::predict_with_start(
                            &o.queue,
                            duration,
                            o.step_distance(),
                            config.minimum_distance(),
                            Permit::Transparent {
                                ahead: Position {
                                    start,
                                    curve: Curve::uniform(duration, false, &mut work),
                                },
                                down_step: down.step_distance(),
                                split_release: false,
                            },
                            2,
                            &mut work,
                            Some(&mut movement),
                        )
                        .unwrap();
                        assert!(movement.is_none_or(|v| v == Distance::ZERO));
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
            let mut s =
                Simulator::new(Config::from_metric(1.0, 1.0 / 64.0, 0.2499).unwrap()).unwrap();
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
