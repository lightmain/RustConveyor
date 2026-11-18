//! Competition cohorts are planned together. Their dependency graph is
//! condensed into SCCs; cyclic dependencies use unpublished static frontiers.
//! A cohort freezes candidates before proposing, and publishes only winners.
use crate::item_queue::Distance;
use crate::motion_plan::{Curve, FramePlan, PlannedObject, PlanningWork, Position};
use crate::ports::{EntryPolicy, ExitPolicy, Input, Output};
use crate::segment::{self, Motion, Permit};
use crate::simulation::{Diagnostic, Fault, Simulator};
use crate::{Error, SegmentId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone)]
struct Candidate {
    outlet: usize,
    target: Output,
    time: Distance,
    permit: Permit,
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    let mut r = i;
    while parent[r] != r {
        r = parent[r];
    }
    while parent[i] != i {
        let next = parent[i];
        parent[i] = r;
        i = next;
    }
    r
}

/// Iterative Kosaraju: graph depth never consumes the Rust call stack.
fn components(edges: &[Vec<usize>]) -> (Vec<usize>, Vec<Vec<usize>>) {
    let n = edges.len();
    let mut reverse = vec![Vec::new(); n];
    for (a, neighbors) in edges.iter().enumerate() {
        for &b in neighbors {
            reverse[b].push(a);
        }
    }
    let mut visited = vec![false; n];
    let mut order = Vec::with_capacity(n);
    for seed in 0..n {
        if visited[seed] {
            continue;
        }
        visited[seed] = true;
        let mut stack = vec![(seed, 0)];
        while let Some((a, index)) = stack.last_mut() {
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
        if owner[seed] != usize::MAX {
            continue;
        }
        let label = groups.len();
        let mut members = Vec::new();
        let mut stack = vec![seed];
        owner[seed] = label;
        while let Some(a) = stack.pop() {
            members.push(a);
            for &b in &reverse[a] {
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
    ids: Vec<SegmentId>,
    slots: BTreeMap<SegmentId, usize>,
    frontiers: Vec<Option<Position>>,
    motions: Vec<Option<Motion>>,
    producers: Vec<Option<usize>>,
    winners: Vec<Option<usize>>,
    duration: Distance,
    minimum: Distance,
    work: PlanningWork,
    diagnostics: Vec<Diagnostic>,
    fault: Option<Fault>,
}

impl Planner<'_> {
    fn static_frontier(&mut self, i: usize) -> Result<Position, Error> {
        let o = self.sim.object(self.ids[i])?;
        self.work.boundary_queries += 1;
        Ok(Position {
            start: if o.queue.is_empty() {
                Distance::new(o.length as f64).combine(self.minimum)
            } else {
                o.queue.remaining_distance(o.length as f64)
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
        let o = self.sim.object(self.ids[i])?;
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
                    if o.exit == ExitPolicy::Single
                        && self.sim.object(segment)?.entry == EntryPolicy::Single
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

    fn publish(&mut self, i: usize, motion: Motion) -> Result<(), Error> {
        let o = self.sim.object(self.ids[i])?;
        let frontier = if let Some(tail) = &motion.tail {
            tail.shifted(Distance::new(o.length as f64))
        } else if o.exit == ExitPolicy::Single {
            match o.output {
                Output::Downstream { segment, .. }
                    if self.sim.object(segment)?.entry == EntryPolicy::Single =>
                {
                    self.frontier(self.slots[&segment])?
                        .shifted(Distance::new(o.length as f64))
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
                    && self.sim.object(segment)?.entry == EntryPolicy::Merge
                {
                    targets.insert(self.slots[&segment]);
                }
            }
            // Even if an upstream is empty or blocked, a direct producer
            // still competes in the same cohort rather than being forgotten.
            let o = self.sim.object(self.ids[i])?;
            for output in 0..o.output_count() {
                if let Output::Downstream { segment, .. } = o.output_at(output)?
                    && self.sim.object(segment)?.entry == EntryPolicy::Merge
                {
                    targets.insert(self.slots[&segment]);
                }
            }
            candidates.push(list);
        }
        let mut held: BTreeMap<usize, (Option<usize>, usize, Distance)> = BTreeMap::new();
        for &target in &targets {
            let o = self.sim.object(self.ids[target])?;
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
            self.work.requests += 1;
            let Output::Downstream { segment, input } = candidate.target else {
                selected[local] = Some(choice);
                continue;
            };
            let target = self.slots[&segment];
            if self.sim.object(segment)?.entry != EntryPolicy::Merge {
                selected[local] = Some(choice);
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
                        selected[old] = None;
                        queue.push_back(old);
                        self.work.enqueues += 1;
                    }
                }
                held.insert(target, (Some(local), input, candidate.time));
                selected[local] = Some(choice);
            } else {
                self.work.rejections += 1;
                queue.push_back(local);
                self.work.enqueues += 1;
            }
        }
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
            let o = self.sim.object(self.ids[i])?;
            let candidate = selected[local].map(|choice| &candidates[local][choice]);
            let permit = candidate.map_or(Permit::Closed, |c| c.permit.clone());
            self.work.predictions += 1;
            let mut motion = segment::predict(
                &o.queue,
                self.duration,
                self.minimum,
                permit,
                if o.exit == ExitPolicy::Split { 1 } else { 2 },
                &mut self.work,
            )?;
            for event in &mut motion.departures {
                let c = candidate.ok_or(Error::Invariant)?;
                event.output_slot = c.outlet;
                event.target = c.target;
                self.work.reservations += 1;
            }
            motions.push(motion);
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
        let o = self.sim.object(self.ids[target]).unwrap();
        time.cmp(old_time)
            .then_with(|| {
                ((slot + o.input_count() - o.priority) % o.input_count())
                    .cmp(&((old + o.input_count() - o.priority) % o.input_count()))
            })
            .is_lt()
    }
}

pub(crate) fn plan(
    sim: &Simulator,
    fault: Option<Fault>,
    work: &mut PlanningWork,
) -> Result<FramePlan, Error> {
    let ids: Vec<_> = sim.logical_ids().collect();
    let count = ids.len();
    let slots: BTreeMap<_, _> = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let mut parent: Vec<_> = (0..count).collect();
    for &id in &ids {
        let o = sim.object(id)?;
        if o.entry != EntryPolicy::Merge {
            continue;
        }
        let sources: Vec<_> = o.inputs.iter().filter_map(|input| input.source()).collect();
        if let Some(&(a, _)) = sources.first() {
            for &(b, _) in &sources[1..] {
                let a = root(&mut parent, slots[&a]);
                let b = root(&mut parent, slots[&b]);
                parent[b] = a;
            }
        }
    }
    let mut group_map = BTreeMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group_of = vec![0; count];
    for (i, group_slot) in group_of.iter_mut().enumerate() {
        let r = root(&mut parent, i);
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
        let o = sim.object(id)?;
        for outlet in 0..o.output_count() {
            if let Output::Downstream { segment, .. } = o.output_at(outlet)? {
                edges[group_of[i]].push(group_of[slots[&segment]]);
            }
        }
    }
    for neighbors in &mut edges {
        neighbors.sort_unstable();
        neighbors.dedup();
    }
    let (component_of, components) = components(&edges);
    let mut dependents = vec![Vec::new(); components.len()];
    let mut pending = vec![0; components.len()];
    let mut unique = BTreeSet::new();
    for (a, neighbors) in edges.iter().enumerate() {
        for &b in neighbors {
            let from = component_of[a];
            let to = component_of[b];
            if from != to && unique.insert((from, to)) {
                pending[from] += 1;
                dependents[to].push(from);
            }
        }
    }
    let mut p = Planner {
        sim,
        ids,
        slots,
        frontiers: vec![None; count],
        motions: vec![None; count],
        producers: vec![None; count],
        winners: vec![None; count],
        duration: Distance::new(sim.config().speed * sim.config().dt),
        minimum: Distance::new(sim.config().minimum),
        work: PlanningWork {
            dependency_edges: edges.iter().map(|e| e.len() as u64).sum(),
            ..PlanningWork::default()
        },
        diagnostics: Vec::new(),
        fault,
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
                    let o = sim.object(p.ids[i])?;
                    if o.entry == EntryPolicy::Merge
                        && o.inputs.iter().all(|input| input.source().is_none())
                    {
                        let frontier = p.frontier(i)?;
                        if !frontier.end().cmp(p.minimum).is_lt() {
                            for offset in 0..o.input_count() {
                                let slot = (o.priority + offset) % o.input_count();
                                if matches!(o.inputs[slot], Input::Producer { enabled: true, .. }) {
                                    p.winners[i] = Some(slot);
                                    p.producers[i] = Some(slot);
                                    p.work.reservations += 1;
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
