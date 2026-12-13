//! Frame-local boundary planning with direct stop/move interval trajectories.
use crate::item_queue::Distance;
use crate::planning_cache::PortSlots;
use crate::ports::{EntryPolicy, Input, Output};
use crate::segment::{self, Motion, Permit};
use crate::segment_view::SegmentView;
use crate::simulation::{Fault, Simulator};
pub(crate) use crate::trajectory::Curve;
use crate::{Error, SegmentId};
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default)]
pub struct PlanningWork {
    pub outlet_probes: u64,
    pub candidates: u64,
    pub requests: u64,
    pub tentative_accepts: u64,
    pub tentative_replacements: u64,
    pub rejections: u64,
    pub retries: u64,
    pub competition_batches: u64,
    pub dependency_edges: u64,
    pub graph_visits: u64,
    pub conservative_components: u64,
    pub predictions: u64,
    pub trajectory_released: u64,
    pub trajectory_bytes: u64,
    pub trajectory_buffers: u64,
    pub trajectory_buffers_released: u64,
    pub max_trajectory_intervals: usize,
    pub scratch_bytes: usize,
    pub seed_predictions: u64,
    pub seeds: u64,
    pub finalizations: u64,
    pub notifications: u64,
    pub enqueues: u64,
    pub dequeues: u64,
    pub reservations: u64,
    pub trajectory_nodes: u64,
    pub trajectory_queries: u64,
    pub query_depth: usize,
    pub boundary_queries: u64,
    pub cache_rebuilds: u64,
    pub candidate_checks: u64,
    pub candidate_updates: u64,
    pub cache_bytes: usize,
}

fn zero() -> Distance {
    Distance::default()
}

#[derive(Clone)]
pub(crate) struct Position {
    pub start: Distance,
    pub curve: Curve,
}
impl Position {
    pub(crate) fn at(&self, time: Distance, work: &mut PlanningWork) -> Distance {
        self.start.combine(self.curve.at(time, work))
    }
    pub(crate) fn end(&self) -> Distance {
        self.start.combine(self.curve.end())
    }
    pub(crate) fn shifted(&self, offset: Distance) -> Self {
        Self {
            start: self.start.combine(offset),
            curve: self.curve.clone(),
        }
    }
}

pub(crate) struct PlannedObject {
    pub id: SegmentId,
    pub slot: usize,
    pub motion: Motion,
    pub producer_slot: Option<usize>,
    pub winner: Option<usize>,
}
pub(crate) struct FramePlan {
    pub objects: Vec<PlannedObject>,
    pub duration: Distance,
    pub work: PlanningWork,
    pub diagnostics: Vec<crate::simulation::Diagnostic>,
    pub(crate) recycle: Rc<std::cell::RefCell<Buffers>>,
}
impl Drop for FramePlan {
    fn drop(&mut self) {
        self.objects.clear();
        self.recycle.borrow_mut().objects = std::mem::take(&mut self.objects);
    }
}

/// Non-borrowed frame storage. Curves and motions are dropped before retention.
#[derive(Default)]
pub(crate) struct Buffers {
    pub motions: Vec<Option<Motion>>,
    pub frontiers: Vec<Option<Position>>,
    pub gates: Vec<Option<Curve>>,
    pub winners: Vec<Option<usize>>,
    pub producers: Vec<Option<usize>>,
    pub ready: VecDeque<usize>,
    pub pending: Vec<usize>,
    pub seeds: Vec<usize>,
    pub objects: Vec<PlannedObject>,
    pub batch: crate::branch_plan::BatchBuffers,
}
impl Buffers {
    /// Retained entries are already empty; initialize only newly grown slots.
    pub fn prepare(&mut self, count: usize) {
        self.motions.resize_with(count, || None);
        self.frontiers.resize_with(count, || None);
        self.winners.resize(count, None);
        self.producers.resize(count, None);
    }
    pub fn clear(&mut self, complete: bool) {
        // Successful plans clear each slot while extracting its final object.
        if !complete {
            self.motions.fill(None);
            self.frontiers.fill(None);
            self.gates.fill(None);
            self.winners.fill(None);
            self.producers.fill(None);
        }
        self.ready.clear();
        self.pending.clear();
        self.seeds.clear();
        self.objects.clear();
        self.batch.clear();
    }
}
struct Planner<'a> {
    sim: &'a Simulator,
    ids: Rc<Vec<SegmentId>>,
    ports: Rc<Vec<PortSlots>>,
    views: Vec<SegmentView<'a>>,
    motions: Vec<Option<Motion>>,
    frontiers: Vec<Option<Position>>,
    gates: Vec<Option<Curve>>,
    winners: Vec<Option<usize>>,
    producers: Vec<Option<usize>>,
    ready: VecDeque<usize>,
    duration: Distance,
    minimum: Distance,
    work: PlanningWork,
    fault: Option<Fault>,
    diagnostics: Vec<crate::simulation::Diagnostic>,
    seed: bool,
}
impl<'a> Planner<'a> {
    fn static_frontier(&mut self, i: usize) -> Result<Position, Error> {
        self.work.boundary_queries += 1;
        let o = self.views[i];
        let mut start = o.queue.remaining_distance(o.length_distance());
        if o.queue.is_empty() {
            start = o.length_distance().combine(self.minimum);
            if let Some(down) = self.ports[i].outputs[0] {
                let down = self.views[down];
                if down.entry == EntryPolicy::Single {
                    // Safety horizon <= minimum+Δ < two shortest lengths.
                    // One adjacent boundary suffices; never follow an empty chain.
                    start = o.length_distance().combine(if down.queue.is_empty() {
                        down.length_distance()
                    } else {
                        down.queue.remaining_distance(down.length_distance())
                    });
                }
            }
        }
        Ok(Position {
            start,
            curve: Curve::uniform(self.duration, false, &mut self.work),
        })
    }
    fn permit(&mut self, i: usize) -> Result<Permit, Error> {
        let o = self.views[i];
        Ok(match o.output {
            Output::Free | Output::Consumer { enabled: false, .. } => Permit::Closed,
            Output::Consumer {
                enabled: true,
                quota,
            } => Permit::Consumer(quota),
            Output::Downstream { .. } => {
                let down = self.ports[i].outputs[0].ok_or(Error::Invariant)?;
                if self.views[down].entry.is_merge() {
                    Permit::Gate(self.gates[i].clone())
                } else {
                    let frontier = match self.frontiers[down].clone() {
                        Some(frontier) => frontier,
                        None => self.static_frontier(down)?,
                    };
                    Permit::Transparent {
                        ahead: frontier,
                        down_step: self.views[down].step,
                        split_release: false,
                    }
                }
            }
        })
    }
    fn prediction(&mut self, i: usize) -> Result<Motion, Error> {
        self.prediction_with_start(i, None)
    }
    fn prediction_with_start(
        &mut self,
        i: usize,
        movement_start: Option<&mut Option<Distance>>,
    ) -> Result<Motion, Error> {
        self.work.predictions += 1;
        let permit = self.permit(i)?;
        let o = self.views[i];
        let mut motion = segment::predict_with_start_pooled(
            o.queue,
            self.duration,
            o.step,
            self.minimum,
            permit,
            2,
            &mut self.work,
            movement_start,
            &self.sim.departure_pool,
        )?;
        for event in &mut motion.departures {
            event.target = o.output;
        }
        Ok(motion)
    }
    fn candidate(
        &mut self,
        node: usize,
        slot: usize,
    ) -> Result<Option<(Distance, bool, Option<Curve>)>, Error> {
        let o = self.views[node];
        let frontier = self.frontiers[node]
            .as_ref()
            .ok_or(Error::Invariant)?
            .clone();
        match o.inputs[slot] {
            Input::Producer { enabled: true, .. } => {
                if !frontier.end().cmp(self.minimum).is_lt() {
                    Ok(Some((self.duration, true, None)))
                } else {
                    Ok(None)
                }
            }
            Input::Upstream(_) => {
                let i = self.ports[node].inputs[slot].ok_or(Error::Invariant)?;
                let Some(head) = self.views[i].queue.head_compensated() else {
                    return Ok(None);
                };
                self.work.boundary_queries += 1;
                let safe = frontier
                    .curve
                    .arrival(self.minimum.minus(frontier.start), &mut self.work);
                let Some(safe) = safe else { return Ok(None) };
                if let Some(motion) = &self.motions[i] {
                    // Already fixed seed: admission may change ownership only;
                    // the old head's published motion must remain unchanged.
                    let profile = motion.anchor.as_ref().ok_or(Error::Invariant)?;
                    let Some(arrival) = profile.curve.arrival(head, &mut self.work) else {
                        return Ok(None);
                    };
                    return Ok(Some((
                        arrival.max(safe),
                        false,
                        Some(profile.curve.clone()),
                    )));
                }
                let up_step = self.views[i].step;
                let Some(head_time) =
                    crate::trajectory::arrival_time_for_speed(head, up_step, self.duration)
                else {
                    return Ok(None);
                };
                let time = head_time.max(safe);
                if time.cmp(self.duration).is_gt() {
                    return Ok(None);
                }
                let curve = Curve::gated(
                    &frontier,
                    Distance::default().minus(head),
                    head,
                    time,
                    self.minimum,
                    up_step,
                    self.views[node].step,
                    &mut self.work,
                );
                Ok(Some((time, false, Some(curve))))
            }
            _ => Ok(None),
        }
    }
    fn arbitrate(&mut self, node: usize) -> Result<(), Error> {
        // All candidates are evaluated before any quota or space is consumed.
        let o = self.views[node];
        let count = o.input_count();
        let priority = o.priority;
        let mut candidates: [Option<(Distance, bool, Option<Curve>)>; 3] =
            std::array::from_fn(|_| None);
        for (slot, candidate) in candidates.iter_mut().enumerate().take(count) {
            *candidate = self.candidate(node, slot)?;
        }
        let selected = (0..count)
            .filter(|&slot| candidates[slot].is_some())
            .min_by(|&a, &b| {
                candidates[a]
                    .as_ref()
                    .unwrap()
                    .0
                    .cmp(candidates[b].as_ref().unwrap().0)
                    .then_with(|| {
                        o.merge_priorities()
                            .get(b)
                            .copied()
                            .unwrap_or(0)
                            .cmp(&o.merge_priorities().get(a).copied().unwrap_or(0))
                    })
                    .then_with(|| {
                        ((a + count - priority) % count).cmp(&((b + count - priority) % count))
                    })
            });
        let Some(slot) = selected else { return Ok(()) };
        self.work.reservations += 1;
        let candidate = candidates[slot].take().unwrap();
        self.winners[node] = Some(slot);
        match o.inputs[slot] {
            Input::Producer { .. } => self.producers[node] = Some(slot),
            Input::Upstream(_) => {
                let i = self.ports[node].inputs[slot].ok_or(Error::Invariant)?;
                self.gates[i] = candidate.2;
                if let Some(motion) = &mut self.motions[i] {
                    let profile = motion.anchor.as_ref().ok_or(Error::Invariant)?.clone();
                    let queue = self.views[i].queue;
                    let anchor = if queue.len() > 1 {
                        self.work.boundary_queries += 1;
                        let distance = queue.prefix_compensated(2)?;
                        Some(Position {
                            start: zero().minus(distance),
                            curve: profile.curve.follow_speed(
                                distance.combine(profile.start).minus(self.minimum),
                                self.views[i].step,
                                &mut self.work,
                            ),
                        })
                    } else {
                        None
                    };
                    let (item, _, tag) = queue.at_tagged(0)?;
                    motion.departures.push(
                        segment::Departure {
                            item,
                            tag,
                            time: candidate.0,
                            profile,
                            output_slot: 0,
                            target: self.views[i].output,
                            attempt: 1,
                        },
                        &self.sim.departure_pool,
                    )?;
                    // Keep every published movement; only the application
                    // anchor changes to the initial second item's trajectory.
                    motion.anchor = anchor;
                }
            }
            _ => return Err(Error::Invariant),
        }
        Ok(())
    }
    fn finalize(&mut self, i: usize, motion: Motion) -> Result<(), Error> {
        let o = self.views[i];
        let frontier = if let Some(tail) = &motion.tail {
            tail.shifted(o.length_distance())
        } else {
            match self.ports[i].outputs[0] {
                Some(down) if self.views[down].entry == EntryPolicy::Single => {
                    let frontier = match self.frontiers[down].clone() {
                        Some(frontier) => frontier,
                        None => self.static_frontier(down)?,
                    };
                    frontier.shifted(o.length_distance())
                }
                _ => Position {
                    start: o.length_distance().combine(self.minimum),
                    curve: Curve::uniform(self.duration, false, &mut self.work),
                },
            }
        };
        self.frontiers[i] = Some(frontier);
        self.motions[i] = Some(motion);
        self.work.finalizations += 1;
        if self.sim.diagnostics_enabled() {
            self.diagnostics
                .push(crate::simulation::Diagnostic::Planned {
                    segment: self.ids[i],
                    seed: self.seed,
                });
        }
        if o.entry.is_merge() {
            self.arbitrate(i)?;
            if self.fault == Some(Fault::AfterReservation) && self.winners[i].is_some() {
                return Err(Error::Injected);
            }
        }
        if let Some(target) = self.ports[i].outputs[0] {
            for event in &self.motions[i].as_ref().unwrap().departures {
                self.work.reservations += 1;
                self.frontiers[target] = Some(event.profile.clone());
                if self.fault == Some(Fault::AfterReservation) {
                    return Err(Error::Injected);
                }
            }
        }
        for source in self.ports[i].inputs.into_iter().flatten() {
            self.work.notifications += 1;
            if self.motions[source].is_none() {
                self.ready.push_back(source);
                self.work.enqueues += 1;
            }
        }
        Ok(())
    }
    fn drain(&mut self) -> Result<(), Error> {
        while let Some(i) = self.ready.pop_front() {
            self.work.dequeues += 1;
            if self.motions[i].is_some() {
                continue;
            }
            let motion = self.prediction(i)?;
            self.finalize(i, motion)?;
        }
        Ok(())
    }
}
pub(crate) fn plan(
    sim: &Simulator,
    fault: Option<Fault>,
    work: &mut PlanningWork,
) -> Result<FramePlan, Error> {
    let mut cache_work = PlanningWork::default();
    let frame_views = sim
        .planning_cache
        .borrow_mut()
        .prepare(sim, &mut cache_work)?;
    let topology = frame_views.topology;
    if topology.branch {
        *work = cache_work;
        return crate::branch_plan::plan(sim, fault, work, topology, frame_views.objects);
    }
    let count = topology.ids.len();
    let mut buffers = std::mem::take(&mut *sim.planning_buffers.borrow_mut());
    buffers.prepare(count);
    buffers.gates.resize_with(count, || None);
    sim.planning_cache.borrow().candidates(&mut buffers.seeds);
    let mut planner = Planner {
        ports: topology.ports.clone(),
        views: frame_views.objects,
        sim,
        ids: topology.ids.clone(),
        motions: std::mem::take(&mut buffers.motions),
        frontiers: std::mem::take(&mut buffers.frontiers),
        gates: std::mem::take(&mut buffers.gates),
        winners: std::mem::take(&mut buffers.winners),
        producers: std::mem::take(&mut buffers.producers),
        ready: std::mem::take(&mut buffers.ready),
        duration: topology.frame_duration,
        minimum: sim.config().minimum_distance(),
        work: cache_work,
        fault,
        diagnostics: Vec::new(),
        seed: false,
    };
    let result = (|| {
        for &i in &topology.terminals {
            planner.ready.push_back(i);
            planner.work.enqueues += 1;
        }
        planner.drain()?;
        planner.work.scratch_bytes = planner.ids.capacity() * std::mem::size_of::<SegmentId>()
            + planner.views.capacity() * std::mem::size_of::<SegmentView<'_>>()
            + planner.motions.capacity() * std::mem::size_of::<Option<Motion>>()
            + planner.frontiers.capacity() * std::mem::size_of::<Option<Position>>()
            + planner.gates.capacity() * std::mem::size_of::<Option<Curve>>()
            + (planner.winners.capacity() + planner.producers.capacity())
                * std::mem::size_of::<Option<usize>>()
            + buffers.seeds.capacity() * std::mem::size_of::<usize>();
        planner.work.scratch_bytes +=
            buffers.batch.bytes() + buffers.pending.capacity() * std::mem::size_of::<usize>();
        for &i in &buffers.seeds {
            if planner.motions[i].is_some() {
                continue;
            }
            planner.work.seeds += 1;
            planner.work.seed_predictions += 1;
            let motion = planner.prediction(i)?;
            planner.seed = true;
            planner.finalize(i, motion)?;
            planner.seed = false;
            if fault == Some(Fault::AfterSeed) {
                return Err(Error::Injected);
            }
            planner.drain()?;
        }
        for i in 0..count {
            if planner.motions[i].is_none() {
                let prediction = planner.prediction(i)?;
                planner.finalize(i, prediction)?;
                planner.drain()?;
            }
        }
        planner.work.scratch_bytes += planner.ready.capacity() * std::mem::size_of::<usize>();
        buffers
            .objects
            .extend(planner.ids.iter().enumerate().map(|(i, &id)| {
                planner.frontiers[i] = None;
                planner.gates[i] = None;
                PlannedObject {
                    id,
                    slot: i,
                    motion: planner.motions[i].take().unwrap(),
                    producer_slot: planner.producers[i].take(),
                    winner: planner.winners[i].take(),
                }
            }));
        planner.work.scratch_bytes +=
            buffers.objects.capacity() * std::mem::size_of::<PlannedObject>();
        planner.work.scratch_bytes += sim.departure_pool.bytes();
        if sim.diagnostics_enabled() {
            for object in &buffers.objects {
                for event in &object.motion.departures {
                    let to = match event.target {
                        Output::Downstream { segment, .. } => Some(segment),
                        _ => None,
                    };
                    planner
                        .diagnostics
                        .push(crate::simulation::Diagnostic::Transfer {
                            item: event.item,
                            from: object.id,
                            to,
                            time: if planner.duration.units() == 0 {
                                0.0
                            } else {
                                event.time.units() as f64 / planner.duration.units() as f64
                            },
                        });
                }
            }
        }
        Ok(FramePlan {
            objects: std::mem::take(&mut buffers.objects),
            duration: planner.duration,
            work: planner.work,
            diagnostics: std::mem::take(&mut planner.diagnostics),
            recycle: sim.planning_buffers.clone(),
        })
    })();
    *work = planner.work;
    buffers.motions = planner.motions;
    buffers.frontiers = planner.frontiers;
    buffers.gates = planner.gates;
    buffers.winners = planner.winners;
    buffers.producers = planner.producers;
    buffers.ready = planner.ready;
    buffers.clear(result.is_ok());
    *sim.planning_buffers.borrow_mut() = buffers;
    result
}
