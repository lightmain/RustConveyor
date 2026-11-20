//! Frame-local boundary planning with direct stop/move interval trajectories.
use crate::item_queue::Distance;
use crate::ports::{EntryPolicy, Input, Output};
use crate::segment::{self, Motion, Permit};
use crate::simulation::{Fault, Simulator};
pub(crate) use crate::trajectory::Curve;
use crate::{Error, SegmentId};
use std::collections::{BTreeMap, VecDeque};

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
    // #region debug-point A,C: coarse planning phase timing
    #[cfg(long_ring_probe)]
    pub phase_ns: [u64; 8],
    #[cfg(long_ring_probe)]
    pub detail_ns: [u64; 3],
    #[cfg(long_ring_probe)]
    pub planning_cpu_ns: u64,
    #[cfg(long_ring_probe)]
    pub debug_seed_candidates: usize,
    #[cfg(long_ring_probe)]
    pub debug_view_cache_bytes: usize,
    // #endregion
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
    pub motion: Motion,
    pub producer_slot: Option<usize>,
    pub winner: Option<usize>,
}
pub(crate) struct FramePlan {
    pub objects: Vec<PlannedObject>,
    pub work: PlanningWork,
    pub diagnostics: Vec<crate::simulation::Diagnostic>,
}
struct Planner<'a> {
    sim: &'a Simulator,
    ids: Vec<SegmentId>,
    #[cfg(long_ring_cache)]
    views: Vec<crate::segment_view::SegmentView<'a>>,
    slots: BTreeMap<SegmentId, usize>,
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
    // #region debug-point B: isolated read-only view-cache counterfactual
    #[inline]
    fn view(&self, i: usize) -> Result<crate::segment_view::SegmentView<'a>, Error> {
        #[cfg(long_ring_cache)]
        {
            Ok(self.views[i])
        }
        #[cfg(not(long_ring_cache))]
        {
            self.sim.segment_view(self.ids[i])
        }
    }
    #[inline]
    fn view_id(&self, id: SegmentId) -> Result<crate::segment_view::SegmentView<'a>, Error> {
        #[cfg(long_ring_cache)]
        {
            self.view(self.slots[&id])
        }
        #[cfg(not(long_ring_cache))]
        {
            self.sim.segment_view(id)
        }
    }
    // #endregion
    fn static_frontier(&mut self, i: usize) -> Result<Position, Error> {
        self.work.boundary_queries += 1;
        let o = self.view(i)?;
        let mut start = o.queue.remaining_distance(o.metric_length());
        if o.queue.is_empty() {
            start = Distance::new(o.metric_length()).combine(self.minimum);
            if let Output::Downstream { segment, .. } = o.output {
                let down = self.view_id(segment)?;
                if down.entry == EntryPolicy::Single {
                    // Safety horizon <= minimum+Δ < two shortest lengths.
                    // One adjacent boundary suffices; never follow an empty chain.
                    start = Distance::new(o.metric_length()).combine(if down.queue.is_empty() {
                        Distance::new(down.metric_length())
                    } else {
                        down.queue.remaining_distance(down.metric_length())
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
        let o = self.view(i)?;
        Ok(match o.output {
            Output::Free | Output::Consumer { enabled: false, .. } => Permit::Closed,
            Output::Consumer {
                enabled: true,
                quota,
            } => Permit::Consumer(quota),
            Output::Downstream { segment, .. } => {
                let down = self.slots[&segment];
                if self.view(down)?.entry.is_merge() {
                    Permit::Gate(self.gates[i].clone())
                } else {
                    let frontier = match self.frontiers[down].clone() {
                        Some(frontier) => frontier,
                        None => self.static_frontier(down)?,
                    };
                    Permit::Transparent(frontier)
                }
            }
        })
    }
    fn prediction(&mut self, i: usize) -> Result<Motion, Error> {
        self.work.predictions += 1;
        // #region debug-point B: permit lookup and boundary frontier
        #[cfg(long_ring_detail)]
        let detail_start = std::time::Instant::now();
        let permit = self.permit(i)?;
        #[cfg(long_ring_detail)]
        {
            self.work.detail_ns[0] += crate::metrics::nanos(detail_start);
        }
        // #endregion
        // #region debug-point B: source view and queue/curve prediction
        #[cfg(long_ring_detail)]
        let detail_start = std::time::Instant::now();
        let o = self.view(i)?;
        let mut motion = segment::predict(
            o.queue,
            self.duration,
            self.minimum,
            permit,
            2,
            &mut self.work,
        )?;
        for event in &mut motion.departures {
            event.target = o.output;
        }
        #[cfg(long_ring_detail)]
        {
            self.work.detail_ns[1] += crate::metrics::nanos(detail_start);
        }
        // #endregion
        Ok(motion)
    }
    fn candidate(
        &mut self,
        node: usize,
        slot: usize,
    ) -> Result<Option<(Distance, bool, Option<Curve>)>, Error> {
        let o = self.view(node)?;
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
            Input::Upstream(source) => {
                let i = self.slots[&source];
                let Some(head) = self.view(i)?.queue.head_compensated() else {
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
                let time = head.max(safe);
                if time.cmp(self.duration).is_gt() {
                    return Ok(None);
                }
                let curve = Curve::gated(
                    &frontier,
                    Distance::default().minus(head),
                    head,
                    time,
                    self.minimum,
                    &mut self.work,
                );
                Ok(Some((time, false, Some(curve))))
            }
            _ => Ok(None),
        }
    }
    fn arbitrate(&mut self, node: usize) -> Result<(), Error> {
        // All candidates are evaluated before any quota or space is consumed.
        let o = self.view(node)?;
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
        match self.view(node)?.inputs[slot] {
            Input::Producer { .. } => self.producers[node] = Some(slot),
            Input::Upstream(source) => {
                let i = self.slots[&source];
                self.gates[i] = candidate.2;
                if let Some(motion) = &mut self.motions[i] {
                    let profile = motion.anchor.as_ref().ok_or(Error::Invariant)?.clone();
                    let queue = self.sim.segment_view(source)?.queue;
                    let anchor = if queue.len() > 1 {
                        self.work.boundary_queries += 1;
                        let distance = queue.prefix_compensated(2)?;
                        Some(Position {
                            start: zero().minus(distance),
                            curve: profile.curve.follow(
                                distance.combine(profile.start).minus(self.minimum),
                                &mut self.work,
                            ),
                        })
                    } else {
                        None
                    };
                    motion.departures.push(segment::Departure {
                        item: queue.at(0)?.0,
                        time: candidate.0,
                        profile,
                        output_slot: 0,
                        target: self.sim.segment_view(source)?.output,
                        attempt: 1,
                    });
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
        // #region debug-point B: frontier finalization and adjacency lookups
        #[cfg(long_ring_detail)]
        let detail_start = std::time::Instant::now();
        let o = self.view(i)?;
        let frontier = if let Some(tail) = &motion.tail {
            tail.shifted(Distance::new(o.metric_length()))
        } else {
            match o.output {
                Output::Downstream { segment, .. }
                    if self.view_id(segment)?.entry == EntryPolicy::Single =>
                {
                    let down = self.slots[&segment];
                    let frontier = match self.frontiers[down].clone() {
                        Some(frontier) => frontier,
                        None => self.static_frontier(down)?,
                    };
                    frontier.shifted(Distance::new(o.metric_length()))
                }
                _ => Position {
                    start: Distance::new(o.metric_length()).combine(self.minimum),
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
        if let Output::Downstream { segment, .. } = o.output {
            let target = self.slots[&segment];
            for event in &self.motions[i].as_ref().unwrap().departures {
                self.work.reservations += 1;
                self.frontiers[target] = Some(event.profile.clone());
                if self.fault == Some(Fault::AfterReservation) {
                    return Err(Error::Injected);
                }
            }
        }
        for input in o.inputs {
            if let Input::Upstream(source) = input {
                self.work.notifications += 1;
                let source = self.slots[&source];
                if self.motions[source].is_none() {
                    self.ready.push_back(source);
                    self.work.enqueues += 1;
                }
            }
        }
        #[cfg(long_ring_detail)]
        {
            self.work.detail_ns[2] += crate::metrics::nanos(detail_start);
        }
        // #endregion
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
    // #region debug-point C: routing and scratch initialization
    #[cfg(long_ring_probe)]
    let phase_start = std::time::Instant::now();
    // #region debug-point D: compare thread CPU with planner wall clock
    #[cfg(long_ring_cpu)]
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock_id: i32) -> u64;
    }
    #[cfg(long_ring_cpu)]
    let cpu_start = unsafe { clock_gettime_nsec_np(16) };
    // #endregion
    // #endregion
    if sim.logical_ids().any(|id| {
        sim.segment_view(id)
            .is_ok_and(|o| o.is_centerline() || o.output_count() > 1 || o.input_count() > 2)
    }) {
        return crate::branch_plan::plan(sim, fault, work);
    }
    let ids: Vec<_> = sim.logical_ids().collect();
    let count = ids.len();
    // #region debug-point B: isolated per-frame cache setup
    #[cfg(long_ring_cache)]
    let views = ids
        .iter()
        .map(|&id| sim.segment_view(id))
        .collect::<Result<Vec<_>, _>>()?;
    // #endregion
    let mut planner = Planner {
        slots: ids.iter().enumerate().map(|(i, &id)| (id, i)).collect(),
        sim,
        ids,
        #[cfg(long_ring_cache)]
        views,
        motions: vec![None; count],
        frontiers: vec![None; count],
        gates: vec![None; count],
        winners: vec![None; count],
        producers: vec![None; count],
        ready: VecDeque::new(),
        duration: Distance::new(sim.config().speed * sim.config().dt),
        minimum: Distance::new(sim.config().minimum),
        work: PlanningWork::default(),
        fault,
        diagnostics: Vec::new(),
        seed: false,
    };
    #[cfg(long_ring_cache)]
    {
        planner.work.debug_view_cache_bytes =
            planner.views.capacity() * std::mem::size_of::<crate::segment_view::SegmentView>();
    }
    #[cfg(long_ring_probe)]
    {
        planner.work.phase_ns[0] = crate::metrics::nanos(phase_start);
    }
    let result = (|| {
        // #region debug-point A: initial ready scan and drain
        #[cfg(long_ring_probe)]
        let phase_start = std::time::Instant::now();
        for i in 0..count {
            if !matches!(
                planner.view(i)?.output,
                Output::Downstream { .. }
            ) {
                planner.ready.push_back(i);
                planner.work.enqueues += 1;
            }
        }
        planner.drain()?;
        #[cfg(long_ring_probe)]
        {
            planner.work.phase_ns[1] = crate::metrics::nanos(phase_start);
        }
        // #endregion
        // #region debug-point A: initial prediction scan
        #[cfg(long_ring_probe)]
        let phase_start = std::time::Instant::now();
        let mut seeds = Vec::new();
        for i in 0..count {
            if planner.motions[i].is_some() {
                continue;
            }
            planner.work.seed_predictions += 1;
            let prediction = planner.prediction(i)?;
            let o = planner.view(i)?;
            let opportunity = prediction
                .tail
                .as_ref()
                .and_then(|tail| tail.curve.movement_start(&mut planner.work))
                .or_else(|| o.queue.is_empty().then_some(zero()));
            if let Some(time) = opportunity {
                seeds.push((time, o.key, i, prediction));
            }
        }
        #[cfg(long_ring_probe)]
        {
            planner.work.phase_ns[2] = crate::metrics::nanos(phase_start);
            planner.work.debug_seed_candidates = seeds.len();
        }
        // #endregion
        // #region debug-point C: seed sort and size accounting
        #[cfg(long_ring_probe)]
        let phase_start = std::time::Instant::now();
        seeds.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1)));
        planner.work.scratch_bytes = planner.ids.capacity() * std::mem::size_of::<SegmentId>()
            + planner.motions.capacity() * std::mem::size_of::<Option<Motion>>()
            + planner.frontiers.capacity() * std::mem::size_of::<Option<Position>>()
            + planner.gates.capacity() * std::mem::size_of::<Option<Curve>>()
            + (planner.winners.capacity() + planner.producers.capacity())
                * std::mem::size_of::<Option<usize>>()
            + seeds.capacity()
                * std::mem::size_of::<(Distance, crate::LogicalKey, usize, Motion)>();
        #[cfg(long_ring_probe)]
        {
            planner.work.phase_ns[3] = crate::metrics::nanos(phase_start);
        }
        // #endregion
        // #region debug-point A: seed finalization and frontier propagation
        #[cfg(long_ring_probe)]
        let phase_start = std::time::Instant::now();
        for (_, _, i, motion) in seeds {
            if planner.motions[i].is_some() {
                continue;
            }
            planner.work.seeds += 1;
            planner.seed = true;
            planner.finalize(i, motion)?;
            planner.seed = false;
            if fault == Some(Fault::AfterSeed) {
                return Err(Error::Injected);
            }
            planner.drain()?;
        }
        #[cfg(long_ring_probe)]
        {
            planner.work.phase_ns[4] = crate::metrics::nanos(phase_start);
        }
        // #endregion
        // #region debug-point A: fallback scan
        #[cfg(long_ring_probe)]
        let phase_start = std::time::Instant::now();
        for i in 0..count {
            if planner.motions[i].is_none() {
                let prediction = planner.prediction(i)?;
                planner.finalize(i, prediction)?;
                planner.drain()?;
            }
        }
        #[cfg(long_ring_probe)]
        {
            planner.work.phase_ns[5] = crate::metrics::nanos(phase_start);
        }
        // #endregion
        // #region debug-point C: result construction
        #[cfg(long_ring_probe)]
        let phase_start = std::time::Instant::now();
        planner.work.scratch_bytes += planner.ready.capacity() * std::mem::size_of::<usize>();
        let objects: Vec<PlannedObject> = planner
            .ids
            .iter()
            .enumerate()
            .map(|(i, &id)| PlannedObject {
                id,
                motion: planner.motions[i].take().unwrap(),
                producer_slot: planner.producers[i],
                winner: planner.winners[i],
            })
            .collect();
        if sim.diagnostics_enabled() {
            for object in &objects {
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
                            time: if sim.config().speed == 0.0 {
                                0.0
                            } else {
                                event.time.value() / sim.config().speed
                            },
                        });
                }
            }
        }
        #[cfg(long_ring_probe)]
        {
            planner.work.phase_ns[6] = crate::metrics::nanos(phase_start);
        }
        // #endregion
        Ok(FramePlan {
            objects,
            work: planner.work,
            diagnostics: std::mem::take(&mut planner.diagnostics),
        })
    })();
    *work = planner.work;
    // #region debug-point C: planner scratch cleanup at existing return boundary
    #[cfg(long_ring_probe)]
    let result = {
        let phase_start = std::time::Instant::now();
        drop(planner);
        work.phase_ns[7] = crate::metrics::nanos(phase_start);
        #[cfg(long_ring_cpu)]
        {
            work.planning_cpu_ns = unsafe { clock_gettime_nsec_np(16) } - cpu_start;
        }
        result.map(|mut plan| {
            plan.work.phase_ns = work.phase_ns;
            plan.work.planning_cpu_ns = work.planning_cpu_ns;
            plan
        })
    };
    // #endregion
    result
}
