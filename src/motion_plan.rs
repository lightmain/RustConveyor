//! Frame-local persistent AVL ropes of stop/move intervals. Follow transforms
//! replace a prefix, sharing the suffix; queries never chase segment references.
use crate::item_queue::Distance;
use crate::ports::{EntryPolicy, Input, Output};
use crate::segment::{self, Motion, Permit};
use crate::simulation::{Fault, Simulator};
use crate::{Error, SegmentId};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

type Root = Option<Rc<Span>>;

#[derive(Clone)]
enum Kind {
    Run(bool),
    Branch(Rc<Span>, Rc<Span>),
}
struct Span {
    kind: Kind,
    duration: Distance,
    moving: Distance,
    height: usize,
}
impl Drop for Span {
    fn drop(&mut self) {
        crate::allocation::trajectory_released();
    }
}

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
}

#[derive(Clone, Default)]
pub(crate) struct Curve(Root);

fn zero() -> Distance {
    Distance::default()
}
fn height(root: &Rc<Span>) -> usize {
    root.height
}
fn run(duration: Distance, moving: bool, work: &mut PlanningWork) -> Root {
    if !duration.cmp(zero()).is_gt() {
        return None;
    }
    work.trajectory_nodes += 1;
    crate::allocation::trajectory_created(
        std::mem::size_of::<Span>() + 2 * std::mem::size_of::<usize>(),
    );
    Some(Rc::new(Span {
        kind: Kind::Run(moving),
        duration,
        moving: if moving { duration } else { zero() },
        height: 1,
    }))
}
fn branch(a: Rc<Span>, b: Rc<Span>, work: &mut PlanningWork) -> Rc<Span> {
    let duration = a.duration.combine(b.duration);
    let moving = a.moving.combine(b.moving);
    if moving.cmp(zero()).is_eq() || moving.cmp(duration).is_eq() {
        return run(duration, moving.cmp(duration).is_eq(), work).unwrap();
    }
    work.trajectory_nodes += 1;
    crate::allocation::trajectory_created(
        std::mem::size_of::<Span>() + 2 * std::mem::size_of::<usize>(),
    );
    Rc::new(Span {
        height: 1 + height(&a).max(height(&b)),
        kind: Kind::Branch(a, b),
        duration,
        moving,
    })
}
fn balanced(a: Rc<Span>, b: Rc<Span>, work: &mut PlanningWork) -> Rc<Span> {
    if height(&a) > height(&b) + 1 {
        let Kind::Branch(al, ar) = &a.kind else {
            unreachable!()
        };
        if height(al) >= height(ar) {
            return branch(al.clone(), branch(ar.clone(), b, work), work);
        }
        let Kind::Branch(arl, arr) = &ar.kind else {
            unreachable!()
        };
        return branch(
            branch(al.clone(), arl.clone(), work),
            branch(arr.clone(), b, work),
            work,
        );
    }
    if height(&b) > height(&a) + 1 {
        let Kind::Branch(bl, br) = &b.kind else {
            unreachable!()
        };
        if height(br) >= height(bl) {
            return branch(branch(a, bl.clone(), work), br.clone(), work);
        }
        let Kind::Branch(bll, blr) = &bl.kind else {
            unreachable!()
        };
        return branch(
            branch(a, bll.clone(), work),
            branch(blr.clone(), br.clone(), work),
            work,
        );
    }
    branch(a, b, work)
}
fn join(a: Root, b: Root, work: &mut PlanningWork) -> Root {
    work.trajectory_queries += 1;
    work.query_depth = work.query_depth.max(
        a.as_ref()
            .map_or(0, |r| r.height)
            .max(b.as_ref().map_or(0, |r| r.height)),
    );
    match (a, b) {
        (None, root) | (root, None) => root,
        (Some(a), Some(b)) => {
            if height(&a) > height(&b) + 1 {
                let Kind::Branch(al, ar) = &a.kind else {
                    unreachable!()
                };
                Some(balanced(
                    al.clone(),
                    join(Some(ar.clone()), Some(b), work).unwrap(),
                    work,
                ))
            } else if height(&b) > height(&a) + 1 {
                let Kind::Branch(bl, br) = &b.kind else {
                    unreachable!()
                };
                Some(balanced(
                    join(Some(a), Some(bl.clone()), work).unwrap(),
                    br.clone(),
                    work,
                ))
            } else {
                Some(branch(a, b, work))
            }
        }
    }
}
fn split(root: Root, at: Distance, work: &mut PlanningWork) -> (Root, Root) {
    work.trajectory_queries += 1;
    work.query_depth = work.query_depth.max(root.as_ref().map_or(0, |r| r.height));
    let Some(root) = root else {
        return (None, None);
    };
    if !at.cmp(zero()).is_gt() {
        return (None, Some(root));
    }
    if !at.cmp(root.duration).is_lt() {
        return (Some(root), None);
    }
    match &root.kind {
        Kind::Run(moving) => (
            run(at, *moving, work),
            run(root.duration.minus(at), *moving, work),
        ),
        Kind::Branch(a, b) => {
            if at.cmp(a.duration).is_lt() {
                let (left, right) = split(Some(a.clone()), at, work);
                (left, join(right, Some(b.clone()), work))
            } else {
                let (left, right) = split(Some(b.clone()), at.minus(a.duration), work);
                (join(Some(a.clone()), left, work), right)
            }
        }
    }
}
fn evaluate(root: &Rc<Span>, at: Distance, depth: usize, work: &mut PlanningWork) -> Distance {
    work.trajectory_queries += 1;
    work.query_depth = work.query_depth.max(depth);
    if !at.cmp(zero()).is_gt() {
        return zero();
    }
    if !at.cmp(root.duration).is_lt() {
        return root.moving;
    }
    match &root.kind {
        Kind::Run(moving) => {
            if *moving {
                at
            } else {
                zero()
            }
        }
        Kind::Branch(a, b) => {
            if at.cmp(a.duration).is_lt() {
                evaluate(a, at, depth + 1, work)
            } else {
                a.moving
                    .combine(evaluate(b, at.minus(a.duration), depth + 1, work))
            }
        }
    }
}
// First time at which cumulative movement (or stopped time) reaches amount.
fn inverse(
    root: &Rc<Span>,
    amount: Distance,
    moving: bool,
    depth: usize,
    work: &mut PlanningWork,
) -> Option<Distance> {
    work.trajectory_queries += 1;
    work.query_depth = work.query_depth.max(depth);
    if !amount.cmp(zero()).is_gt() {
        return Some(zero());
    }
    let capacity = if moving {
        root.moving
    } else {
        root.duration.minus(root.moving)
    };
    if amount.cmp(capacity).is_gt() {
        return None;
    }
    match &root.kind {
        Kind::Run(state) => {
            if *state == moving {
                Some(amount)
            } else {
                None
            }
        }
        Kind::Branch(a, b) => {
            let first = if moving {
                a.moving
            } else {
                a.duration.minus(a.moving)
            };
            if !amount.cmp(first).is_gt() {
                inverse(a, amount, moving, depth + 1, work)
            } else {
                inverse(b, amount.minus(first), moving, depth + 1, work)
                    .map(|time| a.duration.combine(time))
            }
        }
    }
}
impl Curve {
    fn movement_start(&self, work: &mut PlanningWork) -> Option<Distance> {
        fn first(root: &Span, depth: usize, work: &mut PlanningWork) -> Option<Distance> {
            work.trajectory_queries += 1;
            work.query_depth = work.query_depth.max(depth);
            if !root.moving.cmp(zero()).is_gt() {
                return None;
            }
            match &root.kind {
                Kind::Run(_) => Some(zero()),
                Kind::Branch(a, b) => first(a, depth + 1, work)
                    .or_else(|| first(b, depth + 1, work).map(|t| a.duration.combine(t))),
            }
        }
        self.0.as_ref().and_then(|r| first(r, 1, work))
    }
    pub(crate) fn uniform(duration: Distance, moving: bool, work: &mut PlanningWork) -> Self {
        Self(run(duration, moving, work))
    }
    pub(crate) fn duration(&self) -> Distance {
        self.0.as_ref().map_or(zero(), |r| r.duration)
    }
    pub(crate) fn end(&self) -> Distance {
        self.0.as_ref().map_or(zero(), |r| r.moving)
    }
    pub(crate) fn at(&self, time: Distance, work: &mut PlanningWork) -> Distance {
        self.0
            .as_ref()
            .map_or(zero(), |r| evaluate(r, time, 1, work))
    }
    pub(crate) fn arrival(&self, movement: Distance, work: &mut PlanningWork) -> Option<Distance> {
        if !movement.cmp(zero()).is_gt() {
            return Some(zero());
        }
        self.0
            .as_ref()
            .and_then(|r| inverse(r, movement, true, 1, work))
    }
    /// follower movement = min(time, max(0, leader movement + excess gap)).
    /// A negative gap delays a newly reserved merge arm until the old item
    /// has crossed J, retaining the remaining movement within this frame.
    pub(crate) fn follow(&self, gap: Distance, work: &mut PlanningWork) -> Self {
        if gap.cmp(zero()).is_lt() {
            let Some(cut) = self.arrival(zero().minus(gap), work) else {
                return Self::uniform(self.duration(), false, work);
            };
            let (_, suffix) = split(self.0.clone(), cut, work);
            return Self(join(run(cut, false, work), suffix, work));
        }
        let cut = self
            .0
            .as_ref()
            .and_then(|r| inverse(r, gap, false, 1, work));
        let Some(cut) = cut else {
            return Self::uniform(self.duration(), true, work);
        };
        let (_, suffix) = split(self.0.clone(), cut, work);
        Self(join(run(cut, true, work), suffix, work))
    }
    pub(crate) fn cap(&self, maximum: Distance, work: &mut PlanningWork) -> Self {
        let Some(cut) = self.arrival(maximum.max(zero()), work) else {
            return self.clone();
        };
        let (prefix, _) = split(self.0.clone(), cut, work);
        Self(join(
            prefix,
            run(self.duration().minus(cut), false, work),
            work,
        ))
    }
    /// Isolated machine gate: approach boundary, wait for safe admission, then
    /// follow the leader. All pieces stay in the same displacement clock.
    pub(crate) fn gated(
        leader: &Position,
        start: Distance,
        boundary: Distance,
        admission: Distance,
        minimum: Distance,
        work: &mut PlanningWork,
    ) -> Self {
        let approach = boundary.min(admission);
        let prefix = join(
            run(approach, true, work),
            run(admission.minus(approach), false, work),
            work,
        );
        let (_, suffix) = split(leader.curve.0.clone(), admission, work);
        let gap = leader
            .at(admission, work)
            .minus(start.combine(boundary))
            .minus(minimum);
        let continuation = Self(suffix).follow(gap, work);
        Self(join(prefix, continuation.0, work))
    }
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
    fn static_frontier(&mut self, i: usize) -> Result<Position, Error> {
        self.work.boundary_queries += 1;
        let o = self.sim.object(self.ids[i])?;
        let mut start = o.queue.remaining_distance(o.length as f64);
        if o.queue.is_empty() {
            start = Distance::new(o.length as f64).combine(self.minimum);
            if let Output::Downstream { segment, .. } = o.output {
                let down = self.sim.object(segment)?;
                if down.entry == EntryPolicy::Single {
                    // Safety horizon <= minimum+Δ < two shortest lengths.
                    // One adjacent boundary suffices; never follow an empty chain.
                    start = Distance::new(o.length as f64).combine(if down.queue.is_empty() {
                        Distance::new(down.length as f64)
                    } else {
                        down.queue.remaining_distance(down.length as f64)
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
        let o = self.sim.object(self.ids[i])?;
        Ok(match o.output {
            Output::Free | Output::Consumer { enabled: false, .. } => Permit::Closed,
            Output::Consumer {
                enabled: true,
                quota,
            } => Permit::Consumer(quota),
            Output::Downstream { segment, .. } => {
                let down = self.slots[&segment];
                if self.sim.object(segment)?.entry.is_merge() {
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
        let permit = self.permit(i)?;
        let o = self.sim.object(self.ids[i])?;
        let mut motion = segment::predict(
            &o.queue,
            self.duration,
            self.minimum,
            permit,
            2,
            &mut self.work,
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
        let o = self.sim.object(self.ids[node])?;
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
                let Some(head) = self.sim.object(source)?.queue.head_compensated() else {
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
        let o = self.sim.object(self.ids[node])?;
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
        match self.sim.object(self.ids[node])?.inputs[slot] {
            Input::Producer { .. } => self.producers[node] = Some(slot),
            Input::Upstream(source) => {
                let i = self.slots[&source];
                self.gates[i] = candidate.2;
                if let Some(motion) = &mut self.motions[i] {
                    let profile = motion.anchor.as_ref().ok_or(Error::Invariant)?.clone();
                    let queue = &self.sim.object(source)?.queue;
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
                        target: self.sim.object(source)?.output,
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
        let o = self.sim.object(self.ids[i])?;
        let frontier = if let Some(tail) = &motion.tail {
            tail.shifted(Distance::new(o.length as f64))
        } else {
            match o.output {
                Output::Downstream { segment, .. }
                    if self.sim.object(segment)?.entry == EntryPolicy::Single =>
                {
                    let down = self.slots[&segment];
                    let frontier = match self.frontiers[down].clone() {
                        Some(frontier) => frontier,
                        None => self.static_frontier(down)?,
                    };
                    frontier.shifted(Distance::new(o.length as f64))
                }
                _ => Position {
                    start: Distance::new(o.length as f64).combine(self.minimum),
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
    if sim.logical_ids().any(|id| {
        sim.object(id)
            .is_ok_and(|o| o.lines.is_some() || o.output_count() > 1 || o.input_count() > 2)
    }) {
        return crate::branch_plan::plan(sim, fault, work);
    }
    let ids: Vec<_> = sim.logical_ids().collect();
    let count = ids.len();
    let mut planner = Planner {
        slots: ids.iter().enumerate().map(|(i, &id)| (id, i)).collect(),
        sim,
        ids,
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
    let result = (|| {
        for i in 0..count {
            if !matches!(
                sim.object(planner.ids[i])?.output,
                Output::Downstream { .. }
            ) {
                planner.ready.push_back(i);
                planner.work.enqueues += 1;
            }
        }
        planner.drain()?;
        let mut seeds = Vec::new();
        for i in 0..count {
            if planner.motions[i].is_some() {
                continue;
            }
            planner.work.seed_predictions += 1;
            let prediction = planner.prediction(i)?;
            let o = sim.object(planner.ids[i])?;
            let opportunity = prediction
                .tail
                .as_ref()
                .and_then(|tail| tail.curve.movement_start(&mut planner.work))
                .or_else(|| o.queue.is_empty().then_some(zero()));
            if let Some(time) = opportunity {
                seeds.push((time, o.key, i, prediction));
            }
        }
        seeds.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1)));
        planner.work.scratch_bytes = planner.ids.capacity() * std::mem::size_of::<SegmentId>()
            + planner.motions.capacity() * std::mem::size_of::<Option<Motion>>()
            + planner.frontiers.capacity() * std::mem::size_of::<Option<Position>>()
            + planner.gates.capacity() * std::mem::size_of::<Option<Curve>>()
            + (planner.winners.capacity() + planner.producers.capacity())
                * std::mem::size_of::<Option<usize>>()
            + seeds.capacity()
                * std::mem::size_of::<(Distance, crate::LogicalKey, usize, Motion)>();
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
        for i in 0..count {
            if planner.motions[i].is_none() {
                let prediction = planner.prediction(i)?;
                planner.finalize(i, prediction)?;
                planner.drain()?;
            }
        }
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
        Ok(FramePlan {
            objects,
            work: planner.work,
            diagnostics: std::mem::take(&mut planner.diagnostics),
        })
    })();
    *work = planner.work;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stop_move_sharing_matches_pointwise_follow_and_stays_balanced() {
        let mut work = PlanningWork::default();
        let mut root = None;
        for i in 0..1024 {
            root = join(
                root,
                run(Distance::new(1.0 / 1024.0), i % 2 == 0, &mut work),
                &mut work,
            );
        }
        let curve = Curve(root);
        assert!(curve.0.as_ref().unwrap().height < 20);
        let next = curve.follow(Distance::new(0.125), &mut work);
        for i in 0..=2048 {
            let time = Distance::new(i as f64 / 2048.0);
            let expected = time.min(curve.at(time, &mut work).combine(Distance::new(0.125)));
            assert!(next.at(time, &mut work).minus(expected).value().abs() < 1e-14);
        }
        assert!(work.query_depth < 20);
        assert_eq!(next.cap(Distance::new(0.1), &mut work).end().value(), 0.1);
    }
}
