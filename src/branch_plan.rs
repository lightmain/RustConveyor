//! Competition cohorts are planned together. Their dependency graph is
//! condensed into SCCs; cyclic dependencies use unpublished static frontiers.
//! A cohort freezes candidates before proposing, and publishes only winners.
use crate::item_queue::Distance;
use crate::motion_plan::{Curve, FramePlan, PlannedObject, PlanningWork, Position};
use crate::planning_cache::{PortSlots, Topology};
use crate::ports::{EntryPolicy, ExitPolicy, Input, Output};
use crate::segment::{self, Motion, Permit};
use crate::segment_view::SegmentView;
use crate::simulation::{DepartureId, Diagnostic, Fault, RequestState, Simulator};
use crate::{Error, SegmentId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

#[derive(Clone)]
struct Candidate {
    outlet: usize,
    rank: i64,
    target: Output,
    downstream: Option<usize>,
    time: Distance,
    permit: Permit,
    crossing: bool,
}
type Candidates = crate::inline_vec::InlineVec<Candidate, 3>;
type Held = (Option<usize>, usize, Distance);

#[derive(Default)]
pub(crate) struct BatchBuffers {
    candidates: Vec<Candidates>,
    next: Vec<usize>,
    selected: Vec<Option<usize>>,
    queue: VecDeque<usize>,
    held: Vec<Option<Held>>,
    motions: Vec<Motion>,
}
impl BatchBuffers {
    pub fn clear(&mut self) {
        self.candidates.clear();
        self.next.clear();
        self.selected.clear();
        self.queue.clear();
        // Every batch resets its target slots before using them. Held entries
        // contain only scalar indexes and need no frame-end lifetime cleanup.
        self.motions.clear();
    }
    pub(crate) fn bytes(&self) -> usize {
        self.candidates.capacity() * std::mem::size_of::<Candidates>()
            + self.next.capacity() * std::mem::size_of::<usize>()
            + self.selected.capacity() * std::mem::size_of::<Option<usize>>()
            + self.queue.capacity() * std::mem::size_of::<usize>()
            + self.held.capacity() * std::mem::size_of::<Option<Held>>()
            + self.motions.capacity() * std::mem::size_of::<Motion>()
    }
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
    ports: Rc<Vec<PortSlots>>,
    views: Vec<SegmentView<'a>>,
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
    batch_buffers: BatchBuffers,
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
                    source: self.views[i].key,
                    ordinal,
                },
                attempt,
                target,
                state,
            });
        }
    }
    fn static_frontier(&mut self, i: usize) -> Result<Position, Error> {
        let o = self.views[i];
        self.work.boundary_queries += 1;
        let mut start = if o.queue.is_empty() {
            o.length_distance().combine(self.minimum)
        } else {
            o.queue.remaining_distance(o.length_distance())
        };
        if o.queue.is_empty()
            && o.exit == ExitPolicy::Single
            && let Some(down) = self.ports[i].outputs[0]
        {
            let down = self.views[down];
            if down.entry == EntryPolicy::Single {
                start = o.length_distance().combine(if down.queue.is_empty() {
                    down.length_distance()
                } else {
                    down.queue.remaining_distance(down.length_distance())
                });
            }
        }
        Ok(Position {
            start,
            curve: Curve::uniform(self.duration, false, &mut self.work),
        })
    }

    fn frontier(&mut self, i: usize) -> Result<Position, Error> {
        match &self.frontiers[i] {
            Some(p) => Ok(p.clone()),
            None => self.static_frontier(i),
        }
    }

    fn input_allowed(&self, target: usize, source: usize) -> bool {
        self.sim
            .center_input_allowed(self.views[target].node_reservation(), self.ids[source])
    }

    fn candidates(&mut self, i: usize) -> Result<Candidates, Error> {
        let o = self.views[i];
        let mut result = Candidates::default();
        let head = o.queue.head_compensated();
        let head_tag = if o.exit.is_split() {
            o.queue.head_tag().unwrap_or_default()
        } else {
            crate::ItemTag::DEFAULT
        };
        let count = o.output_count();
        let priority = o.output_priority;
        for outlet in 0..count {
            self.work.outlet_probes += 1;
            let rank = if o.exit.is_split() {
                let Some(rank) =
                    o.split_routing
                        .outlet_rank(outlet, count, priority, o.ratio_weights, head_tag)
                else {
                    continue;
                };
                rank
            } else {
                0
            };
            let target = o.output_at(outlet)?;
            let mut crossing = false;
            let (time, permit) = match target {
                Output::Free | Output::Consumer { enabled: false, .. } => continue,
                Output::Consumer {
                    enabled: true,
                    quota,
                } => {
                    let Some(head) = head else { continue };
                    let Some(time) =
                        crate::trajectory::arrival_time_for_speed(head, o.step, self.duration)
                    else {
                        continue;
                    };
                    (time, Permit::Consumer(quota))
                }
                Output::Downstream { .. } => {
                    let down = self.ports[i].outputs[outlet].ok_or(Error::Invariant)?;
                    let frontier = self.frontier(down)?;
                    let entry = self.views[down].entry;
                    let down_step = self.views[down].step;
                    let junction = o.exit.is_split() || entry.is_merge();
                    if o.is_centerline() && junction {
                        if entry.is_merge() && !self.input_allowed(down, i) {
                            continue;
                        }
                        if !o.step.cmp(Distance::ZERO).is_gt() {
                            continue;
                        }
                        let Some(head) = head else { continue };
                        // Keep ownership on the input until positive motion
                        // beyond J is possible. Route choice is still revisable.
                        let curve = frontier.curve.follow_speed(
                            frontier.start.combine(head).minus(self.minimum),
                            o.step,
                            &mut self.work,
                        );
                        let Some(time) = curve.arrival(head, &mut self.work) else {
                            continue;
                        };
                        let continued = if down_step != o.step {
                            curve.continue_after(
                                time,
                                head,
                                &frontier,
                                self.minimum,
                                down_step,
                                &mut self.work,
                            )
                        } else {
                            curve
                        };
                        if !continued.end().cmp(head).is_gt() {
                            continue;
                        }
                        crossing = true;
                        (
                            time,
                            Permit::Transparent {
                                ahead: frontier,
                                down_step,
                                split_release: o.exit.is_split() && !entry.is_merge(),
                            },
                        )
                    } else if o.exit == ExitPolicy::Single && entry == EntryPolicy::Single {
                        // A transparent seam constrains movement even if the
                        // head cannot leave during this particular frame.
                        let time = head
                            .and_then(|h| {
                                crate::trajectory::arrival_time_for_speed(h, o.step, self.duration)
                            })
                            .unwrap_or(self.duration);
                        (
                            time,
                            Permit::Transparent {
                                ahead: frontier,
                                down_step,
                                split_release: false,
                            },
                        )
                    } else {
                        let Some(head) = head else { continue };
                        self.work.boundary_queries += 1;
                        let Some(safe) = frontier
                            .curve
                            .arrival(self.minimum.minus(frontier.start), &mut self.work)
                        else {
                            continue;
                        };
                        let Some(head_time) =
                            crate::trajectory::arrival_time_for_speed(head, o.step, self.duration)
                        else {
                            continue;
                        };
                        let time = head_time.max(safe);
                        if time.cmp(self.duration).is_gt() {
                            continue;
                        }
                        let curve = Curve::gated(
                            &frontier,
                            Distance::default().minus(head),
                            head,
                            time,
                            self.minimum,
                            o.step,
                            down_step,
                            &mut self.work,
                        );
                        (time, Permit::Gate(Some(curve)))
                    }
                }
            };
            result.push(Candidate {
                outlet,
                rank,
                target,
                downstream: self.ports[i].outputs[outlet],
                time,
                permit,
                crossing,
            })?;
            self.work.candidates += 1;
        }
        result.sort_by(|a, b| {
            a.rank
                .cmp(&b.rank)
                .then_with(|| a.time.cmp(b.time))
                .then_with(|| {
                    ((a.outlet + count - priority) % count)
                        .cmp(&((b.outlet + count - priority) % count))
                })
        });
        Ok(result)
    }

    fn center_fallback(&mut self, i: usize) -> Result<Permit, Error> {
        let o = self.views[i];
        if !o.is_centerline() {
            return Ok(Permit::Closed);
        }
        let mut best: Option<Position> = None;
        let mut best_motion = Distance::default();
        let head = o.queue.head_compensated().unwrap_or_default();
        let head_tag = if o.exit.is_split() {
            o.queue.head_tag().unwrap_or_default()
        } else {
            crate::ItemTag::DEFAULT
        };
        let count = o.output_count();
        let mut junction = o.exit.is_split();
        for outlet in 0..count {
            if o.exit.is_split()
                && o.split_routing
                    .outlet_rank(outlet, count, o.output_priority, o.ratio_weights, head_tag)
                    .is_none()
            {
                continue;
            }
            if matches!(
                o.output_at(outlet),
                Ok(Output::Consumer {
                    enabled: true,
                    quota,
                }) if quota > 0
            ) {
                return Ok(Permit::Closed);
            }
            if let Some(down) = self.ports[i].outputs[outlet] {
                let merge = self.views[down].entry.is_merge();
                junction |= merge;
                if merge && !self.input_allowed(down, i) {
                    continue;
                }
                let frontier = self.frontier(down)?;
                let movement = frontier
                    .curve
                    .follow_speed(
                        frontier.start.combine(head).minus(self.minimum),
                        o.step,
                        &mut self.work,
                    )
                    .end()
                    .min(head);
                if best.is_none() || movement.cmp(best_motion).is_gt() {
                    best_motion = movement;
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
        let o = self.views[i];
        let frontier = if let Some(tail) = &motion.tail {
            tail.shifted(o.length_distance())
        } else if o.exit == ExitPolicy::Single {
            match self.ports[i].outputs[0] {
                Some(down) if self.views[down].entry == EntryPolicy::Single => {
                    self.frontier(down)?.shifted(o.length_distance())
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

    fn batch(&mut self, group: usize, graph: &Graph) -> Result<(), Error> {
        let mut buffers = std::mem::take(&mut self.batch_buffers);
        let result = self.batch_with(group, graph, &mut buffers);
        self.work.scratch_bytes = self
            .work
            .scratch_bytes
            .max(self.base_scratch + buffers.bytes());
        buffers.candidates.clear();
        buffers.motions.clear();
        self.batch_buffers = buffers;
        result
    }

    fn batch_with(
        &mut self,
        group: usize,
        graph: &Graph,
        buffers: &mut BatchBuffers,
    ) -> Result<(), Error> {
        let members = &graph.groups[group];
        let targets = &graph.targets[group];
        let BatchBuffers {
            candidates,
            next,
            selected,
            queue,
            held,
            motions,
        } = buffers;
        self.work.competition_batches += 1;
        candidates.reserve(members.len());
        motions.reserve(members.len());
        held.resize(graph.ids.len(), None);
        for &target in targets {
            held[target] = None;
        }
        for &i in members {
            let list = self.candidates(i)?;
            candidates.push(list);
        }
        for &target in targets {
            let o = self.views[target];
            let frontier = self.frontier(target)?;
            if frontier.end().cmp(self.minimum).is_lt() {
                continue;
            }
            for (slot, input) in o.inputs.iter().enumerate().take(o.input_count()) {
                if matches!(input, Input::Producer { enabled: true, .. }) {
                    let old = held[target].as_ref();
                    if old.is_none_or(|(_, old_slot, time)| {
                        self.preferred(target, slot, self.duration, *old_slot, *time)
                    }) {
                        held[target] = Some((None, slot, self.duration));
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
        next.clear();
        next.resize(members.len(), 0);
        selected.clear();
        selected.resize(members.len(), None);
        queue.clear();
        queue.extend(0..members.len());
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
            let source_view = self.views[members[local]];
            if matches!(candidate.permit, Permit::Transparent { .. })
                && !candidate.crossing
                && source_view
                    .queue
                    .head_compensated()
                    .is_none_or(|head| head.cmp(source_view.step).is_gt())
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
            let Output::Downstream { input, .. } = candidate.target else {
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
            let target = candidate.downstream.ok_or(Error::Invariant)?;
            if !self.views[target].entry.is_merge() {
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
            let previous = held[target];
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
                held[target] = Some((Some(local), input, candidate.time));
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
        // All proposals and replacement notifications are drained before
        // changing any frontier, admission quota, or source motion.
        for &target in targets {
            let Some((source, slot, _)) = held[target] else {
                continue;
            };
            self.winners[target] = Some(slot);
            if source.is_none() {
                self.producers[target] = Some(slot);
                self.work.reservations += 1;
            }
        }
        for (local, &i) in members.iter().enumerate() {
            let o = self.views[i];
            let candidate = selected[local].map(|choice| &candidates[local][choice]);
            let permit = if let Some(c) = candidate {
                c.permit.clone()
            } else {
                self.center_fallback(i)?
            };
            let junction_output = o.is_centerline()
                && (o.exit.is_split()
                    || (0..o.output_count()).any(|slot| {
                        self.ports[i].outputs[slot]
                            .is_some_and(|down| self.views[down].entry.is_merge())
                    }));
            self.work.predictions += 1;
            let mut motion = segment::predict_pooled(
                o.queue,
                self.duration,
                o.step,
                self.minimum,
                permit,
                if o.exit.is_split() || junction_output {
                    1
                } else {
                    2
                },
                &mut self.work,
                &self.sim.departure_pool,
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
            for &target in targets {
                let down = self.views[target];
                if !down.is_centerline() {
                    continue;
                }
                let Some((Some(winner), slot, _)) = held[target] else {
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
                        let source = self.ports[target].inputs[input]?;
                        if graph.group_of[source] != group {
                            return None;
                        }
                        let local = graph.local_of[source];
                        let up = self.views[source];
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
                        Some((input, distance, up.step))
                    }),
                    down.input_count(),
                    (slot + 1) % down.input_count(),
                    down.merge_priorities(),
                    self.minimum,
                );
                if next_slot == Some(slot) {
                    continue;
                }
                let candidate = &candidates[winner][selected[winner].ok_or(Error::Invariant)?];
                let Permit::Transparent {
                    ahead: frontier,
                    down_step,
                    ..
                } = &candidate.permit
                else {
                    continue;
                };
                let mut motion = segment::predict_pooled(
                    self.views[members[winner]].queue,
                    self.duration,
                    self.views[members[winner]].step,
                    self.minimum,
                    Permit::Junction {
                        ahead: frontier.clone(),
                        down_step: *down_step,
                    },
                    1,
                    &mut self.work,
                    &self.sim.departure_pool,
                )?;
                self.work.predictions += 1;
                motion.departures = std::mem::take(&mut motions[winner].departures);
                motions[winner] = motion;
                if let Some(input) = next_slot {
                    let source = self.ports[target].inputs[input].ok_or(Error::Invariant)?;
                    let local = graph.local_of[source];
                    motions[local] = segment::predict_pooled(
                        self.views[source].queue,
                        self.duration,
                        self.views[source].step,
                        self.minimum,
                        Permit::Approach(event.profile),
                        0,
                        &mut self.work,
                        &self.sim.departure_pool,
                    )?;
                    self.work.predictions += 1;
                }
            }
        }
        if self.fault == Some(Fault::AfterReservation)
            && (motions.iter().any(|m| !m.departures.is_empty())
                || targets
                    .iter()
                    .any(|&target| held[target].is_some_and(|v| v.0.is_none())))
        {
            return Err(Error::Injected);
        }
        for (&i, motion) in members.iter().zip(motions.drain(..)) {
            self.publish(i, motion)?;
        }
        for &i in members {
            for event in &self.motions[i].as_ref().unwrap().departures {
                if let Some(down) = self.ports[i].outputs[event.output_slot] {
                    self.frontiers[down] = Some(event.profile.clone());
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
        let o = self.views[target];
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
    ports: Rc<Vec<PortSlots>>,
    groups: Vec<Vec<usize>>,
    targets: Vec<Vec<usize>>,
    group_of: Vec<usize>,
    local_of: Vec<usize>,
    edges: Vec<Vec<usize>>,
    components: Vec<Vec<usize>>,
    dependents: Vec<Vec<usize>>,
    pending: Vec<usize>,
    bytes: usize,
    visits: u64,
}
fn build(topology: &Topology, views: &[SegmentView<'_>]) -> Graph {
    let ids = topology.ids.clone();
    let count = ids.len();
    let mut parent: Vec<_> = (0..count).collect();
    let mut sizes = vec![1usize; count];
    let mut graph_visits = 0;
    for (i, o) in views.iter().enumerate() {
        graph_visits += 1;
        if !o.entry.is_merge() {
            continue;
        }
        let sources: Vec<_> = topology.ports[i].inputs.into_iter().flatten().collect();
        if let Some(&a) = sources.first() {
            for &b in &sources[1..] {
                let mut a = root(&mut parent, a, &mut graph_visits);
                let mut b = root(&mut parent, b, &mut graph_visits);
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
    let mut targets = vec![Vec::new(); groups.len()];
    let mut local_of = vec![0; count];
    for members in &groups {
        for (local, &i) in members.iter().enumerate() {
            local_of[i] = local;
        }
    }
    for (i, o) in views.iter().enumerate() {
        for down in topology.ports[i].outputs.iter().take(o.output_count()) {
            graph_visits += 1;
            if let Some(down) = *down {
                edges[group_of[i]].push(group_of[down]);
                // Include empty/blocked sources so direct producers still
                // compete in their cohort. Order matches the old BTreeSet.
                if views[down].entry.is_merge() {
                    targets[group_of[i]].push(down);
                }
            }
        }
    }
    for neighbors in &mut edges {
        neighbors.sort_unstable();
        neighbors.dedup();
    }
    for list in &mut targets {
        list.sort_unstable();
        list.dedup();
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
    // ids/ports are shared with the topology cache and counted there.
    let bytes = nested_bytes(&groups)
        + nested_bytes(&targets)
        + nested_bytes(&edges)
        + nested_bytes(&components)
        + nested_bytes(&dependents)
        + (pending.capacity() + group_of.capacity() + local_of.capacity())
            * std::mem::size_of::<usize>();
    Graph {
        ids,
        ports: topology.ports.clone(),
        groups,
        targets,
        group_of,
        local_of,
        edges,
        components,
        dependents,
        pending,
        bytes,
        visits: graph_visits,
    }
}
pub(crate) fn plan<'a>(
    sim: &'a Simulator,
    fault: Option<Fault>,
    work: &mut PlanningWork,
    topology: Rc<Topology>,
    views: Vec<SegmentView<'a>>,
) -> Result<FramePlan, Error> {
    let old = sim.planning_cache.borrow().branch.clone();
    let (graph, visits) = if let Some(graph) = old {
        (graph, 0)
    } else {
        let graph = Rc::new(build(&topology, &views));
        sim.planning_cache.borrow_mut().branch = Some(graph.clone());
        let visits = graph.visits;
        (graph, visits)
    };
    let count = graph.ids.len();
    let groups = &graph.groups;
    let edges = &graph.edges;
    let components = &graph.components;
    let dependents = &graph.dependents;
    let mut buffers = std::mem::take(&mut *sim.planning_buffers.borrow_mut());
    buffers.prepare(count);
    buffers.pending.extend_from_slice(&graph.pending);
    let mut pending = std::mem::take(&mut buffers.pending);
    let mut ready = std::mem::take(&mut buffers.ready);
    ready.extend(
        pending
            .iter()
            .enumerate()
            .filter_map(|(i, &n)| (n == 0).then_some(i)),
    );
    let ready_capacity = ready.capacity();
    let base_scratch = views.capacity() * std::mem::size_of::<SegmentView<'_>>()
        + buffers.frontiers.capacity() * std::mem::size_of::<Option<Position>>()
        + buffers.motions.capacity() * std::mem::size_of::<Option<Motion>>()
        + (buffers.producers.capacity() + buffers.winners.capacity())
            * std::mem::size_of::<Option<usize>>()
        + buffers.gates.capacity() * std::mem::size_of::<Option<Curve>>()
        + buffers.seeds.capacity() * std::mem::size_of::<usize>()
        + (pending.capacity() + ready.capacity()) * std::mem::size_of::<usize>();
    let mut p = Planner {
        sim,
        ids: graph.ids.clone(),
        ports: graph.ports.clone(),
        views,
        frontiers: std::mem::take(&mut buffers.frontiers),
        motions: std::mem::take(&mut buffers.motions),
        producers: std::mem::take(&mut buffers.producers),
        winners: std::mem::take(&mut buffers.winners),
        duration: topology.frame_duration,
        minimum: sim.config().minimum_distance(),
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
        batch_buffers: std::mem::take(&mut buffers.batch),
    };
    let result = (|| {
        while let Some(component) = ready.pop_front() {
            let cyclic = components[component].len() > 1
                || components[component].iter().any(|&g| edges[g].contains(&g));
            if cyclic {
                p.work.conservative_components += 1;
                p.work.seeds += 1;
            }
            let ordinary_cycle = cyclic
                && components[component].iter().all(|&g| {
                    groups[g].len() == 1 && {
                        let o = p.views[groups[g][0]];
                        o.is_centerline()
                            && o.entry == EntryPolicy::Single
                            && o.exit == ExitPolicy::Single
                    }
                });
            if ordinary_cycle {
                // Choose a physically movable seed, then propagate backwards
                // around transparent seams. A storage cut must not delay the
                // release of an existing gap by one frame.
                let members: Vec<_> = components[component]
                    .iter()
                    .map(|&g| groups[g][0])
                    .collect();
                let mut seed = members[0];
                for &i in &members {
                    let o = p.views[i];
                    let down = p.ports[i].outputs[0].ok_or(Error::Invariant)?;
                    let frontier = p.static_frontier(down)?;
                    if o.queue.is_empty()
                        || (o.step.cmp(Distance::ZERO).is_gt()
                            && (o
                                .queue
                                .excess_compensated()
                                .cmp(Distance::default())
                                .is_gt()
                                || frontier
                                    .start
                                    .combine(o.queue.head_compensated().unwrap_or_default())
                                    .minus(p.minimum)
                                    .cmp(Distance::default())
                                    .is_gt()))
                    {
                        seed = i;
                        break;
                    }
                }
                let mut current = seed;
                loop {
                    p.batch(graph.group_of[current], &graph)?;
                    current = p.ports[current].inputs[0].ok_or(Error::Invariant)?;
                    if current == seed {
                        break;
                    }
                }
            }
            for &group in &components[component] {
                if ordinary_cycle {
                    continue;
                }
                p.batch(group, &graph)?;
                // A merge with only direct producers has no source cohort.
                for &i in &groups[group] {
                    let o = p.views[i];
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
        buffers.objects.reserve(count);
        for i in 0..count {
            let motion = p.motions[i].take().ok_or(Error::Invariant)?;
            p.frontiers[i] = None;
            if sim.diagnostics_enabled() {
                for event in &motion.departures {
                    p.diagnostics.push(Diagnostic::Transfer {
                        item: event.item,
                        from: p.ids[i],
                        to: match event.target {
                            Output::Downstream { segment, .. } => Some(segment),
                            _ => None,
                        },
                        time: if p.duration.units() == 0 {
                            0.0
                        } else {
                            event.time.units() as f64 / p.duration.units() as f64
                        },
                    });
                }
            }
            buffers.objects.push(PlannedObject {
                id: p.ids[i],
                slot: i,
                motion,
                producer_slot: p.producers[i].take(),
                winner: p.winners[i].take(),
            });
        }
        p.work.scratch_bytes += buffers.objects.capacity() * std::mem::size_of::<PlannedObject>();
        p.work.scratch_bytes += (ready.capacity() - ready_capacity) * std::mem::size_of::<usize>();
        p.work.scratch_bytes += sim.departure_pool.bytes();
        Ok(FramePlan {
            objects: std::mem::take(&mut buffers.objects),
            duration: p.duration,
            work: p.work,
            diagnostics: std::mem::take(&mut p.diagnostics),
            recycle: sim.planning_buffers.clone(),
        })
    })();
    *work = p.work;
    buffers.frontiers = p.frontiers;
    buffers.motions = p.motions;
    buffers.producers = p.producers;
    buffers.winners = p.winners;
    buffers.batch = p.batch_buffers;
    buffers.pending = pending;
    buffers.ready = ready;
    buffers.clear(result.is_ok());
    *sim.planning_buffers.borrow_mut() = buffers;
    result
}
