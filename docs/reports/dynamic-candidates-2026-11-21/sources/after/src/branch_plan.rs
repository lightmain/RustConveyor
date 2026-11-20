//! Competition cohorts are planned together. Their dependency graph is
//! condensed into SCCs; cyclic dependencies use unpublished static frontiers.
//! A cohort freezes candidates before proposing, and publishes only winners.
use crate::item_queue::Distance;
use crate::motion_plan::{Curve, FramePlan, PlannedObject, PlanningWork, Position};
use crate::ports::{EntryPolicy, ExitPolicy, Input, Output};
use crate::segment::{self, Motion, Permit};
use crate::simulation::{DepartureId, Diagnostic, Fault, RequestState, Simulator};
use crate::{Error, SegmentId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

#[derive(Clone)]
struct Candidate {
    outlet: usize,
    target: Output,
    time: Distance,
    permit: Permit,
}

fn root(parent: &mut [usize], mut i: usize, visits: &mut u64) -> usize {
    *visits += 1;
    let mut r = i;
    while parent[r] != r {
        *visits += 1;
        r = parent[r];
    }
    while parent[i] != i {
        *visits += 1;
        let next = parent[i];
        parent[i] = r;
        i = next;
    }
    r
}

/// Iterative Kosaraju: graph depth never consumes the Rust call stack.
fn components(edges: &[Vec<usize>], visits: &mut u64) -> (Vec<usize>, Vec<Vec<usize>>) {
    let n = edges.len();
    let mut reverse = vec![Vec::new(); n];
    for (a, neighbors) in edges.iter().enumerate() {
        *visits += 1;
        for &b in neighbors {
            *visits += 1;
            reverse[b].push(a);
        }
    }
    let mut visited = vec![false; n];
    let mut order = Vec::with_capacity(n);
    for seed in 0..n {
        *visits += 1;
        if visited[seed] {
            continue;
        }
        visited[seed] = true;
        let mut stack = vec![(seed, 0)];
        while let Some((a, index)) = stack.last_mut() {
            *visits += 1;
            if *index == edges[*a].len() {
                order.push(*a);
                stack.pop();
            } else {
                let b = edges[*a][*index];
                *index += 1;
                if !visited[b] {
                    visited[b] = true;
                    stack.push((b, 0));
                }
            }
        }
    }
    let mut owner = vec![usize::MAX; n];
    let mut groups = Vec::new();
    for &seed in order.iter().rev() {
        *visits += 1;
        if owner[seed] != usize::MAX {
            continue;
        }
        let label = groups.len();
        let mut members = Vec::new();
        let mut stack = vec![seed];
        owner[seed] = label;
        while let Some(a) = stack.pop() {
            *visits += 1;
            members.push(a);
            for &b in &reverse[a] {
                *visits += 1;
                if owner[b] == usize::MAX {
                    owner[b] = label;
                    stack.push(b);
                }
            }
        }
        members.sort_unstable();
        groups.push(members);
    }
    (owner, groups)
}

struct Planner<'a> {
    sim: &'a Simulator,
    ids: Rc<Vec<SegmentId>>,
    slots: Rc<BTreeMap<SegmentId, usize>>,
    frontiers: Vec<Option<Position>>,
    motions: Vec<Option<Motion>>,
    producers: Vec<Option<usize>>,
    winners: Vec<Option<usize>>,
    duration: Distance,
    minimum: Distance,
    work: PlanningWork,
    diagnostics: Vec<Diagnostic>,
    fault: Option<Fault>,
    base_scratch: usize,
}

impl Planner<'_> {
    fn request(
        &mut self,
        i: usize,
        ordinal: usize,
        attempt: usize,
        target: Output,
        state: RequestState,
    ) {
        if self.sim.diagnostics_enabled() {
            self.diagnostics.push(Diagnostic::Request {
                id: DepartureId {
                    frame: self.sim.stats().frame + 1,
                    source: self.sim.segment_view(self.ids[i]).unwrap().key,
                    ordinal,
                },
                attempt,
                target,
                state,
            });
        }
    }
    fn static_frontier(&mut self, i: usize) -> Result<Position, Error> {
        let o = self.sim.segment_view(self.ids[i])?;
        self.work.boundary_queries += 1;
        Ok(Position {
            start: if o.queue.is_empty() {
                Distance::new(o.metric_length()).combine(self.minimum)
            } else {
                o.queue.remaining_distance(o.metric_length())
            },
            curve: Curve::uniform(self.duration, false, &mut self.work),
        })
    }

    fn frontier(&mut self, i: usize) -> Result<Position, Error> {
        match &self.frontiers[i] {
            Some(p) => Ok(p.clone()),
            None => self.static_frontier(i),
        }
    }

    fn candidates(&mut self, i: usize) -> Result<Vec<Candidate>, Error> {
        let o = self.sim.segment_view(self.ids[i])?;
        let mut result = Vec::new();
        let head = o.queue.head_compensated();
        for outlet in 0..o.output_count() {
            self.work.outlet_probes += 1;
            let target = o.output_at(outlet)?;
            let (time, permit) = match target {
                Output::Free | Output::Consumer { enabled: false, .. } => continue,
                Output::Consumer {
                    enabled: true,
                    quota,
                } => {
                    let Some(head) = head else { continue };
                    if head.cmp(self.duration).is_gt() {
                        continue;
                    }
                    (head, Permit::Consumer(quota))
                }
                Output::Downstream { segment, .. } => {
                    let down = self.slots[&segment];
                    let frontier = self.frontier(down)?;
                    let junction =
                        o.exit.is_split() || self.sim.segment_view(segment)?.entry.is_merge();
                    if o.is_centerline() && junction {
                        if self.sim.segment_view(segment)?.entry.is_merge()
                            && !self.sim.center_input_allowed(segment, self.ids[i])
                        {
                            continue;
                        }
                        let Some(head) = head else { continue };
                        // Keep ownership on the input until positive motion
                        // beyond J is possible. Route choice is still revisable.
                        let curve = frontier.curve.follow(
                            frontier.start.combine(head).minus(self.minimum),
                            &mut self.work,
                        );
                        if head.cmp(self.duration).is_le() && !curve.end().cmp(head).is_gt() {
                            continue;
                        }
                        let time = curve.arrival(head, &mut self.work).unwrap_or(head);
                        (time, Permit::Transparent(frontier))
                    } else if o.exit == ExitPolicy::Single
                        && self.sim.segment_view(segment)?.entry == EntryPolicy::Single
                    {
                        // A transparent seam constrains movement even if the
                        // head cannot leave during this particular frame.
                        (head.unwrap_or(self.duration), Permit::Transparent(frontier))
                    } else {
                        let Some(head) = head else { continue };
                        self.work.boundary_queries += 1;
                        let Some(safe) = frontier
                            .curve
                            .arrival(self.minimum.minus(frontier.start), &mut self.work)
                        else {
                            continue;
                        };
                        let time = head.max(safe);
                        if time.cmp(self.duration).is_gt() {
                            continue;
                        }
                        let curve = Curve::gated(
                            &frontier,
                            Distance::default().minus(head),
                            head,
                            time,
                            self.minimum,
                            &mut self.work,
                        );
                        (time, Permit::Gate(Some(curve)))
                    }
                }
            };
            result.push(Candidate {
                outlet,
                target,
                time,
                permit,
            });
            self.work.candidates += 1;
        }
        let count = o.output_count();
        let priority = o.output_priority;
        result.sort_by(|a, b| {
            a.time.cmp(b.time).then_with(|| {
                ((a.outlet + count - priority) % count)
                    .cmp(&((b.outlet + count - priority) % count))
            })
        });
        Ok(result)
    }

    fn center_fallback(&mut self, i: usize) -> Result<Permit, Error> {
        let o = self.sim.segment_view(self.ids[i])?;
        if !o.is_centerline() {
            return Ok(Permit::Closed);
        }
        let mut best: Option<Position> = None;
        let mut junction = o.exit.is_split();
        for outlet in 0..o.output_count() {
            if let Output::Downstream { segment, .. } = o.output_at(outlet)? {
                let merge = self.sim.segment_view(segment)?.entry.is_merge();
                junction |= merge;
                if merge && !self.sim.center_input_allowed(segment, self.ids[i]) {
                    continue;
                }
                let frontier = self.frontier(self.slots[&segment])?;
                if best
                    .as_ref()
                    .is_none_or(|p| frontier.end().cmp(p.end()).is_gt())
                {
                    best = Some(frontier);
                }
            }
        }
        if !junction {
            return Ok(Permit::Closed);
        }
        if let Some(frontier) = best {
            return Ok(Permit::Approach(frontier));
        }
        Ok(Permit::StopAt(self.minimum))
    }

    fn publish(&mut self, i: usize, motion: Motion) -> Result<(), Error> {
        let o = self.sim.segment_view(self.ids[i])?;
        let frontier = if let Some(tail) = &motion.tail {
            tail.shifted(Distance::new(o.metric_length()))
        } else if o.exit == ExitPolicy::Single {
            match o.output {
                Output::Downstream { segment, .. }
                    if self.sim.segment_view(segment)?.entry == EntryPolicy::Single =>
                {
                    self.frontier(self.slots[&segment])?
                        .shifted(Distance::new(o.metric_length()))
                }
                _ => self.static_frontier(i)?,
            }
        } else {
            self.static_frontier(i)?
        };
        self.frontiers[i] = Some(frontier);
        self.motions[i] = Some(motion);
        self.work.finalizations += 1;
        if self.sim.diagnostics_enabled() {
            self.diagnostics.push(Diagnostic::Planned {
                segment: self.ids[i],
                seed: false,
            });
        }
        Ok(())
    }

    fn batch(&mut self, members: &[usize]) -> Result<(), Error> {
        self.work.competition_batches += 1;
        let mut candidates = Vec::with_capacity(members.len());
        let mut targets = BTreeSet::new();
        for &i in members {
            let list = self.candidates(i)?;
            for candidate in &list {
                if let Output::Downstream { segment, .. } = candidate.target
                    && self.sim.segment_view(segment)?.entry.is_merge()
                {
                    targets.insert(self.slots[&segment]);
                }
            }
            // Even if an upstream is empty or blocked, a direct producer
            // still competes in the same cohort rather than being forgotten.
            let o = self.sim.segment_view(self.ids[i])?;
            for output in 0..o.output_count() {
                if let Output::Downstream { segment, .. } = o.output_at(output)?
                    && self.sim.segment_view(segment)?.entry.is_merge()
                {
                    targets.insert(self.slots[&segment]);
                }
            }
            candidates.push(list);
        }
        let mut held: BTreeMap<usize, (Option<usize>, usize, Distance)> = BTreeMap::new();
        for &target in &targets {
            let o = self.sim.segment_view(self.ids[target])?;
            let frontier = self.frontier(target)?;
            if frontier.end().cmp(self.minimum).is_lt() {
                continue;
            }
            for slot in 0..o.input_count() {
                if matches!(o.inputs[slot], Input::Producer { enabled: true, .. }) {
                    let old = held.get(&target);
                    if old.is_none_or(|(_, old_slot, time)| {
                        self.preferred(target, slot, self.duration, *old_slot, *time)
                    }) {
                        held.insert(target, (None, slot, self.duration));
                    }
                    self.work.candidates += 1;
                    self.work.requests += 1;
                    self.work.tentative_accepts += 1;
                    self.request(
                        target,
                        2 + slot,
                        1,
                        Output::Downstream {
                            segment: self.ids[target],
                            input: slot,
                        },
                        RequestState::Proposed,
                    );
                    if self.fault == Some(Fault::AfterRequest) {
                        return Err(Error::Injected);
                    }
                }
            }
        }
        let mut next = vec![0; members.len()];
        let mut selected = vec![None; members.len()];
        let mut queue: VecDeque<_> = (0..members.len()).collect();
        self.work.enqueues += queue.len() as u64;
        while let Some(local) = queue.pop_front() {
            self.work.dequeues += 1;
            if next[local] == candidates[local].len() {
                continue;
            }
            let choice = next[local];
            next[local] += 1;
            if choice > 0 {
                self.work.retries += 1;
            }
            let candidate = &candidates[local][choice];
            if matches!(candidate.permit, Permit::Transparent(_))
                && self
                    .sim
                    .segment_view(self.ids[members[local]])?
                    .queue
                    .head_compensated()
                    .is_none_or(|head| head.cmp(self.duration).is_gt())
            {
                // A constraint on an ordinary seam is not an item request.
                selected[local] = Some(choice);
                continue;
            }
            self.work.requests += 1;
            self.request(
                members[local],
                0,
                choice + 1,
                candidate.target,
                RequestState::Proposed,
            );
            if self.fault == Some(Fault::AfterRequest) {
                return Err(Error::Injected);
            }
            let Output::Downstream { segment, input } = candidate.target else {
                selected[local] = Some(choice);
                self.work.tentative_accepts += 1;
                self.request(
                    members[local],
                    0,
                    choice + 1,
                    candidate.target,
                    RequestState::Tentative,
                );
                continue;
            };
            let target = self.slots[&segment];
            if !self.sim.segment_view(segment)?.entry.is_merge() {
                selected[local] = Some(choice);
                self.work.tentative_accepts += 1;
                self.request(
                    members[local],
                    0,
                    choice + 1,
                    candidate.target,
                    RequestState::Tentative,
                );
                continue;
            }
            let previous = held.get(&target).copied();
            if previous.is_none_or(|(_, slot, time)| {
                self.preferred(target, input, candidate.time, slot, time)
            }) {
                if let Some((old_source, _, _)) = previous {
                    self.work.tentative_replacements += 1;
                    self.work.rejections += 1;
                    if let Some(old) = old_source {
                        let old_choice = selected[old].ok_or(Error::Invariant)?;
                        self.request(
                            members[old],
                            0,
                            old_choice + 1,
                            candidates[old][old_choice].target,
                            RequestState::Replaced,
                        );
                        selected[old] = None;
                        queue.push_back(old);
                        self.work.enqueues += 1;
                    }
                    if self.fault == Some(Fault::AfterReplacement) {
                        return Err(Error::Injected);
                    }
                }
                held.insert(target, (Some(local), input, candidate.time));
                selected[local] = Some(choice);
                self.work.tentative_accepts += 1;
                self.request(
                    members[local],
                    0,
                    choice + 1,
                    candidate.target,
                    RequestState::Tentative,
                );
            } else {
                self.work.rejections += 1;
                self.request(
                    members[local],
                    0,
                    choice + 1,
                    candidate.target,
                    RequestState::Rejected,
                );
                queue.push_back(local);
                self.work.enqueues += 1;
            }
        }
        let batch_bytes = candidates.capacity() * std::mem::size_of::<Vec<Candidate>>()
            + candidates
                .iter()
                .map(|v| v.capacity() * std::mem::size_of::<Candidate>())
                .sum::<usize>()
            + next.capacity() * std::mem::size_of::<usize>()
            + selected.capacity() * std::mem::size_of::<Option<usize>>()
            + queue.capacity() * std::mem::size_of::<usize>()
            + held.len() * std::mem::size_of::<(usize, (Option<usize>, usize, Distance))>()
            + targets.len() * std::mem::size_of::<usize>()
            + members.len()
                * (std::mem::size_of::<Motion>() + std::mem::size_of::<(usize, usize)>());
        self.work.scratch_bytes = self.work.scratch_bytes.max(self.base_scratch + batch_bytes);
        // All proposals and replacement notifications are drained before
        // changing any frontier, admission quota, or source motion.
        for (&target, &(source, slot, _)) in &held {
            self.winners[target] = Some(slot);
            if source.is_none() {
                self.producers[target] = Some(slot);
                self.work.reservations += 1;
            }
        }
        let mut motions = Vec::with_capacity(members.len());
        for (local, &i) in members.iter().enumerate() {
            let o = self.sim.segment_view(self.ids[i])?;
            let candidate = selected[local].map(|choice| &candidates[local][choice]);
            let permit = if let Some(c) = candidate {
                c.permit.clone()
            } else {
                self.center_fallback(i)?
            };
            let junction_output = o.is_centerline()
                && (o.exit.is_split()
                    || (0..o.output_count()).any(|slot| {
                        matches!(o.output_at(slot), Ok(Output::Downstream { segment, .. })
                        if self.sim.segment_view(segment).unwrap().entry.is_merge())
                    }));
            self.work.predictions += 1;
            let mut motion = segment::predict(
                o.queue,
                self.duration,
                self.minimum,
                permit,
                if o.exit.is_split() || junction_output {
                    1
                } else {
                    2
                },
                &mut self.work,
            )?;
            for event in &mut motion.departures {
                let c = candidate.ok_or(Error::Invariant)?;
                if matches!(c.permit, Permit::Gate(_)) {
                    // Reaching the source outlet precedes admission when the
                    // target opens later. Transfer ownership at admission.
                    event.time = c.time;
                }
                event.output_slot = c.outlet;
                event.target = c.target;
                event.attempt = selected[local].unwrap() + 1;
                self.work.reservations += 1;
            }
            motions.push(motion);
        }
        // Handoff is planned before any frontier is published. Only the next
        // reserved entrance follows the crossing item's remaining trajectory;
        // the previous entrance's follower stays at the waiting line.
        {
            let local_of: BTreeMap<_, _> = members
                .iter()
                .enumerate()
                .map(|(local, &i)| (i, local))
                .collect();
            for &target in &targets {
                let down = self.sim.segment_view(self.ids[target])?;
                if !down.is_centerline() {
                    continue;
                }
                let Some(&(Some(winner), slot, _)) = held.get(&target) else {
                    continue;
                };
                let Some(event) = motions[winner].departures.first().cloned() else {
                    continue;
                };
                if !matches!(event.target, Output::Downstream { segment, .. } if segment == self.ids[target])
                {
                    continue;
                }
                let next_slot = crate::ports::select_merge_input(
                    (0..down.input_count()).filter_map(|input| {
                        let (source, _) = down.inputs[input].source()?;
                        let &local = local_of.get(&self.slots[&source])?;
                        let up = self.sim.segment_view(source).ok()?;
                        let distance = if local == winner {
                            if up.queue.len() < 2 {
                                return None;
                            }
                            up.queue.prefix_compensated(2).ok()?
                        } else {
                            if !motions[local].departures.is_empty() {
                                return None;
                            }
                            up.queue.head_compensated()?
                        };
                        Some((input, distance))
                    }),
                    down.input_count(),
                    (slot + 1) % down.input_count(),
                    down.merge_priorities(),
                    self.minimum,
                    self.duration,
                );
                if next_slot == Some(slot) {
                    continue;
                }
                let candidate = &candidates[winner][selected[winner].ok_or(Error::Invariant)?];
                let Permit::Transparent(frontier) = &candidate.permit else {
                    continue;
                };
                let mut motion = segment::predict(
                    self.sim.segment_view(self.ids[members[winner]])?.queue,
                    self.duration,
                    self.minimum,
                    Permit::Junction(frontier.clone()),
                    1,
                    &mut self.work,
                )?;
                self.work.predictions += 1;
                motion.departures = motions[winner].departures.clone();
                motions[winner] = motion;
                if let Some(input) = next_slot {
                    let (source, _) = down.inputs[input].source().unwrap();
                    let local = local_of[&self.slots[&source]];
                    motions[local] = segment::predict(
                        self.sim.segment_view(source)?.queue,
                        self.duration,
                        self.minimum,
                        Permit::Approach(event.profile),
                        0,
                        &mut self.work,
                    )?;
                    self.work.predictions += 1;
                }
            }
        }
        if self.fault == Some(Fault::AfterReservation)
            && (motions.iter().any(|m| !m.departures.is_empty())
                || held.values().any(|v| v.0.is_none()))
        {
            return Err(Error::Injected);
        }
        for (&i, motion) in members.iter().zip(motions) {
            self.publish(i, motion)?;
        }
        for &i in members {
            for event in &self.motions[i].as_ref().unwrap().departures {
                if let Output::Downstream { segment, .. } = event.target {
                    self.frontiers[self.slots[&segment]] = Some(event.profile.clone());
                    self.work.notifications += 1;
                }
            }
        }
        Ok(())
    }

    fn preferred(
        &self,
        target: usize,
        slot: usize,
        time: Distance,
        old: usize,
        old_time: Distance,
    ) -> bool {
        let o = self.sim.segment_view(self.ids[target]).unwrap();
        time.cmp(old_time)
            .then_with(|| {
                o.merge_priorities()
                    .get(old)
                    .copied()
                    .unwrap_or(0)
                    .cmp(&o.merge_priorities().get(slot).copied().unwrap_or(0))
            })
            .then_with(|| {
                ((slot + o.input_count() - o.priority) % o.input_count())
                    .cmp(&((old + o.input_count() - o.priority) % o.input_count()))
            })
            .is_lt()
    }
}

pub(crate) struct Graph {
    ids: Rc<Vec<SegmentId>>,
    slots: Rc<BTreeMap<SegmentId, usize>>,
    groups: Vec<Vec<usize>>,
    edges: Vec<Vec<usize>>,
    components: Vec<Vec<usize>>,
    dependents: Vec<Vec<usize>>,
    pending: Vec<usize>,
    bytes: usize,
    visits: u64,
}
fn build(sim: &Simulator) -> Result<Graph, Error> {
    let mut cache_work = PlanningWork::default();
    let topology = sim
        .planning_cache
        .borrow_mut()
        .prepare(sim, &mut cache_work)?;
    let ids = topology.ids.clone();
    let count = ids.len();
    let slots = topology.slots.clone();
    let mut parent: Vec<_> = (0..count).collect();
    let mut sizes = vec![1usize; count];
    let mut graph_visits = 0;
    for &id in ids.iter() {
        graph_visits += 1;
        let o = sim.segment_view(id)?;
        if !o.entry.is_merge() {
            continue;
        }
        let sources: Vec<_> = o.inputs.iter().filter_map(|input| input.source()).collect();
        if let Some(&(a, _)) = sources.first() {
            for &(b, _) in &sources[1..] {
                let mut a = root(&mut parent, slots[&a], &mut graph_visits);
                let mut b = root(&mut parent, slots[&b], &mut graph_visits);
                if a != b {
                    if sizes[a] < sizes[b] {
                        std::mem::swap(&mut a, &mut b);
                    }
                    parent[b] = a;
                    sizes[a] += sizes[b];
                }
            }
        }
    }
    let mut group_map = BTreeMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group_of = vec![0; count];
    for (i, group_slot) in group_of.iter_mut().enumerate() {
        let r = root(&mut parent, i, &mut graph_visits);
        let next = groups.len();
        let group = *group_map.entry(r).or_insert(next);
        if group == groups.len() {
            groups.push(Vec::new());
        }
        groups[group].push(i);
        *group_slot = group;
    }
    let mut edges = vec![Vec::new(); groups.len()];
    for (i, &id) in ids.iter().enumerate() {
        let o = sim.segment_view(id)?;
        for outlet in 0..o.output_count() {
            graph_visits += 1;
            if let Output::Downstream { segment, .. } = o.output_at(outlet)? {
                edges[group_of[i]].push(group_of[slots[&segment]]);
            }
        }
    }
    for neighbors in &mut edges {
        neighbors.sort_unstable();
        neighbors.dedup();
    }
    let (component_of, components) = components(&edges, &mut graph_visits);
    let mut dependents = vec![Vec::new(); components.len()];
    let mut pending = vec![0; components.len()];
    let mut unique = BTreeSet::new();
    for (a, neighbors) in edges.iter().enumerate() {
        for &b in neighbors {
            graph_visits += 1;
            let from = component_of[a];
            let to = component_of[b];
            if from != to && unique.insert((from, to)) {
                pending[from] += 1;
                dependents[to].push(from);
            }
        }
    }
    fn nested_bytes(v: &[Vec<usize>]) -> usize {
        std::mem::size_of_val(v)
            + v.iter()
                .map(|a| a.capacity() * std::mem::size_of::<usize>())
                .sum::<usize>()
    }
    // Allocated vector capacity and tree payload, not allocator/BTree overhead.
    // ids/slots are shared with the topology cache and counted there.
    let bytes = nested_bytes(&groups)
        + nested_bytes(&edges)
        + nested_bytes(&components)
        + nested_bytes(&dependents)
        + pending.capacity() * std::mem::size_of::<usize>();
    Ok(Graph {
        ids,
        slots,
        groups,
        edges,
        components,
        dependents,
        pending,
        bytes,
        visits: graph_visits,
    })
}
pub(crate) fn plan(
    sim: &Simulator,
    fault: Option<Fault>,
    work: &mut PlanningWork,
) -> Result<FramePlan, Error> {
    let old = sim.planning_cache.borrow().branch.clone();
    let (graph, visits) = if let Some(graph) = old {
        (graph, 0)
    } else {
        let graph = Rc::new(build(sim)?);
        sim.planning_cache.borrow_mut().branch = Some(graph.clone());
        let visits = graph.visits;
        (graph, visits)
    };
    let count = graph.ids.len();
    let groups = &graph.groups;
    let edges = &graph.edges;
    let components = &graph.components;
    let dependents = &graph.dependents;
    let mut pending = graph.pending.clone();
    let base_scratch = count
        * (std::mem::size_of::<Option<Position>>()
            + std::mem::size_of::<Option<Motion>>()
            + 2 * std::mem::size_of::<Option<usize>>())
        + (pending.capacity() + components.len()) * std::mem::size_of::<usize>();
    let mut p = Planner {
        sim,
        ids: graph.ids.clone(),
        slots: graph.slots.clone(),
        frontiers: vec![None; count],
        motions: vec![None; count],
        producers: vec![None; count],
        winners: vec![None; count],
        duration: Distance::new(sim.config().speed * sim.config().dt),
        minimum: Distance::new(sim.config().minimum),
        work: PlanningWork {
            dependency_edges: edges.iter().map(|e| e.len() as u64).sum(),
            graph_visits: visits,
            scratch_bytes: base_scratch,
            cache_bytes: work.cache_bytes + graph.bytes,
            ..*work
        },
        diagnostics: Vec::new(),
        fault,
        base_scratch,
    };
    let result = (|| {
        let mut ready: VecDeque<_> = pending
            .iter()
            .enumerate()
            .filter_map(|(i, &n)| (n == 0).then_some(i))
            .collect();
        while let Some(component) = ready.pop_front() {
            let cyclic = components[component].len() > 1
                || components[component].iter().any(|&g| edges[g].contains(&g));
            if cyclic {
                p.work.conservative_components += 1;
                p.work.seeds += 1;
            }
            for &group in &components[component] {
                p.batch(&groups[group])?;
                // A merge with only direct producers has no source cohort.
                for &i in &groups[group] {
                    let o = sim.segment_view(p.ids[i])?;
                    if o.entry.is_merge() && o.inputs.iter().all(|input| input.source().is_none()) {
                        let frontier = p.frontier(i)?;
                        if !frontier.end().cmp(p.minimum).is_lt() {
                            for offset in 0..o.input_count() {
                                let slot = (o.priority + offset) % o.input_count();
                                if matches!(o.inputs[slot], Input::Producer { enabled: true, .. }) {
                                    p.work.candidates += 1;
                                    p.work.requests += 1;
                                    p.work.tentative_accepts += 1;
                                    p.request(
                                        i,
                                        2 + slot,
                                        1,
                                        Output::Downstream {
                                            segment: p.ids[i],
                                            input: slot,
                                        },
                                        RequestState::Proposed,
                                    );
                                    if fault == Some(Fault::AfterRequest) {
                                        return Err(Error::Injected);
                                    }
                                    p.winners[i] = Some(slot);
                                    p.producers[i] = Some(slot);
                                    p.work.reservations += 1;
                                    if fault == Some(Fault::AfterReservation) {
                                        return Err(Error::Injected);
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if cyclic && fault == Some(Fault::AfterSeed) {
                return Err(Error::Injected);
            }
            for &source in &dependents[component] {
                pending[source] -= 1;
                p.work.notifications += 1;
                if pending[source] == 0 {
                    ready.push_back(source);
                }
            }
        }
        let mut objects = Vec::with_capacity(count);
        for i in 0..count {
            let motion = p.motions[i].take().ok_or(Error::Invariant)?;
            if sim.diagnostics_enabled() {
                for event in &motion.departures {
                    p.diagnostics.push(Diagnostic::Transfer {
                        item: event.item,
                        from: p.ids[i],
                        to: match event.target {
                            Output::Downstream { segment, .. } => Some(segment),
                            _ => None,
                        },
                        time: if sim.config().speed == 0.0 {
                            0.0
                        } else {
                            event.time.value() / sim.config().speed
                        },
                    });
                }
            }
            objects.push(PlannedObject {
                id: p.ids[i],
                motion,
                producer_slot: p.producers[i],
                winner: p.winners[i],
            });
        }
        Ok(FramePlan {
            objects,
            work: p.work,
            diagnostics: std::mem::take(&mut p.diagnostics),
        })
    })();
    *work = p.work;
    result
}
