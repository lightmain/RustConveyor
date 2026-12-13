//! Local centerline operations. Only changed arms, path endpoints, and their
//! fixed-degree port neighbors enter the work set.
use crate::centerline_delta::{CenterlineChangeSet, CenterlineDelta, EditWork};
use crate::core::simulation::{Object, SegmentGeometry, Simulator, Transaction};
use crate::grid::{Cell, CellId};
use crate::grid::{Direction, LineArm};
use crate::item_queue::Distance;
use crate::item_queue::ItemQueue;
use crate::line_path::ArmId;
use crate::line_path::{ArmRecord, LinePath};
use crate::ports::{EntryPolicy, ExitPolicy, Input, Output};
use crate::{Error, LogicalKey, SegmentId};
use std::collections::{BTreeMap, BTreeSet};

fn arms(cell: Cell) -> impl Iterator<Item = LineArm> {
    [(true, cell.inputs), (false, cell.outputs)]
        .into_iter()
        .flat_map(move |(incoming, sides)| {
            sides.into_iter().flatten().map(move |side| LineArm {
                position: cell.position,
                side,
                incoming,
            })
        })
}
fn path(object: &mut Object) -> Result<LinePath, Error> {
    match std::mem::replace(
        &mut object.geometry,
        SegmentGeometry::Abstract { length: 0 },
    ) {
        SegmentGeometry::Centerline(path) => Ok(path),
        _ => Err(Error::UnsupportedObject),
    }
}
#[derive(Clone, Copy)]
pub(crate) struct ObjectSummary {
    items: usize,
    blocks: usize,
    height: usize,
    length: u64,
}
impl ObjectSummary {
    pub(crate) fn of(o: &Object) -> Self {
        Self {
            items: o.queue.len(),
            blocks: o.queue.blocks(),
            height: o.queue.height(),
            length: o.length() as u64,
        }
    }
}
impl Simulator {
    pub fn junction_state(&self, cell: CellId) -> Option<crate::grid::JunctionState> {
        self.grid.junctions.get(&cell).copied()
    }
    /// Explicit diagnostic iteration, never used by the incremental editor.
    pub fn self_edge_guards(&self) -> impl Iterator<Item = (ArmId, ArmId)> + '_ {
        self.grid.guards.iter().map(|(&tail, &head)| (tail, head))
    }
    fn write_guard(
        &mut self,
        tail: ArmId,
        head: Option<ArmId>,
        tx: &mut Transaction,
        work: &mut EditWork,
    ) {
        let old = self.grid.guards.get(&tail).copied();
        if old == head {
            return;
        }
        tx.map_writes += 1;
        if let Some(old) = self.grid.guards.remove(&tail) {
            self.grid.guard_heads.remove(&old);
            work.guards_removed += 1;
        }
        if let Some(head) = head {
            self.grid.guards.insert(tail, head);
            self.grid.guard_heads.insert(head, tail);
            work.guards_created += 1;
        }
    }
    fn guard_neighbors(&self, arm: ArmId, set: &mut BTreeSet<SegmentId>) -> Result<(), Error> {
        for endpoint in [self.grid.guards.get(&arm), self.grid.guard_heads.get(&arm)]
            .into_iter()
            .flatten()
        {
            set.insert(self.locate_arm(*endpoint)?.segment);
        }
        Ok(())
    }
    fn reciprocal(&self, up: SegmentId, down: SegmentId) -> Result<bool, Error> {
        let a = self.object(up)?;
        let b = self.object(down)?;
        Ok(a.inputs.iter().any(|i| i.source().is_some_and(|(s, _)| s == down))
            || (0..b.output_count()).any(|slot| matches!(b.output_at(slot), Ok(Output::Downstream { segment, .. }) if segment == up)))
    }
    pub(crate) fn initialize_guards(&mut self) -> Result<(), Error> {
        let mut guards = Vec::new();
        for id in self.active_ids() {
            let last = self.line_path(id)?.last().unwrap();
            for (arm, _, _, transparent) in self.successor(last.arm)? {
                let head = self.grid.arms[&arm];
                let down = self.locate_arm(head)?.segment;
                if transparent && self.reciprocal(id, down)? {
                    guards.push((last.id, head));
                }
            }
        }
        for (tail, head) in guards {
            self.grid.guards.insert(tail, head);
            self.grid.guard_heads.insert(head, tail);
        }
        Ok(())
    }
    pub(crate) fn validate_compression(&self) -> Result<(), Error> {
        if self.grid.guards.len() != self.grid.guard_heads.len() {
            return Err(Error::Invariant);
        }
        let mut observed = 0;
        for id in self.active_ids() {
            if !self.object(id)?.is_centerline() {
                continue;
            }
            let last = self.line_path(id)?.last().unwrap();
            for (arm, _, _, transparent) in self.successor(last.arm)? {
                let head = self.grid.arms[&arm];
                let down = self.locate_arm(head)?.segment;
                if id == down {
                    return Err(Error::Invariant);
                }
                if transparent {
                    if self.reciprocal(id, down)? {
                        if self.grid.guards.get(&last.id) != Some(&head)
                            || self.grid.guard_heads.get(&head) != Some(&last.id)
                        {
                            return Err(Error::Invariant);
                        }
                        observed += 1;
                    } else if self.grid.guards.contains_key(&last.id) {
                        return Err(Error::Invariant);
                    }
                }
            }
        }
        if observed != self.grid.guards.len() {
            return Err(Error::Invariant);
        }
        Ok(())
    }
    pub(crate) fn sync_junction(
        &mut self,
        id: SegmentId,
        mut tx: Option<&mut Transaction>,
    ) -> Result<(), Error> {
        let o = self
            .objects
            .get(&id)
            .filter(|o| o.active)
            .ok_or(Error::InvalidSegment)?;
        let Some(path) = o.line_path() else {
            return Ok(());
        };
        let endpoints = [(path.first().unwrap(), true), (path.last().unwrap(), false)];
        for (arm, entrance) in endpoints {
            let cell = self.grid.cells[&arm.cell];
            if (entrance && !o.entry.is_merge()) || (!entrance && !o.exit.is_split()) {
                continue;
            }
            let old = self.grid.junctions.get(&arm.cell).copied();
            let mut state = old.unwrap_or_default();
            if entrance {
                state.input_cursor = cell
                    .inputs
                    .get(o.priority)
                    .copied()
                    .flatten()
                    .ok_or(Error::Invariant)?;
                state.hold = o.node_hold.and_then(|(item, slot)| {
                    Some((item, cell.inputs.get(slot).copied().flatten()?))
                });
                for (slot, side) in cell.inputs.into_iter().flatten().enumerate() {
                    state.levels[side as usize] = o.merge_levels.get(slot).copied().unwrap_or(0);
                }
            } else {
                state.output_cursor = cell
                    .outputs
                    .get(o.output_priority)
                    .copied()
                    .flatten()
                    .ok_or(Error::Invariant)?;
            }
            if let Some(tx) = tx.as_deref_mut() {
                tx.map_writes += 1;
            }
            self.grid.junctions.insert(arm.cell, state);
            // Borrow the object again after the map write below.
        }
        Ok(())
    }
    fn project_junction(&mut self, id: SegmentId) -> Result<(), Error> {
        fn cursor(side: Direction, sides: [Option<Direction>; 3]) -> usize {
            (0..4)
                .find_map(|offset| {
                    let direction = (side as usize + offset) % 4;
                    sides
                        .iter()
                        .position(|s| s.is_some_and(|s| s as usize == direction))
                })
                .unwrap_or(0)
        }
        let o = self.object(id)?;
        let first = o.line_path().unwrap().first().unwrap();
        let last = o.line_path().unwrap().last().unwrap();
        let entry = self
            .grid
            .junctions
            .get(&first.cell)
            .copied()
            .unwrap_or_default();
        let exit = self
            .grid
            .junctions
            .get(&last.cell)
            .copied()
            .unwrap_or_default();
        let cell = self.grid.cells[&first.cell];
        let levels: std::rc::Rc<[u32]> = cell
            .inputs
            .into_iter()
            .flatten()
            .map(|s| entry.levels[s as usize])
            .collect::<Vec<_>>()
            .into();
        let min_dist = self.config.minimum_distance();
        let hold = entry.hold.and_then(|(item, side)| {
            let slot = cell.inputs.iter().position(|s| *s == Some(side))?;
            let (owner, distance) = self.index.locate_compensated(item).ok()?;
            let old = self.object(owner).ok()?;
            let near = if owner == id {
                old.length_distance()
                    .minus(distance)
                    .cmp(Distance::ZERO)
                    .is_le()
            } else {
                o.inputs[slot].source().is_some_and(|(s, _)| s == owner)
                    && distance.cmp(min_dist).is_lt()
            };
            near.then_some((item, slot))
        });
        let output_cell = self.grid.cells[&last.cell];
        let o = self.objects.get_mut(&id).unwrap();
        o.priority = if o.entry.is_merge() {
            cursor(entry.input_cursor, cell.inputs)
        } else {
            0
        };
        o.merge_levels = if o.entry.is_merge() {
            levels
        } else {
            std::rc::Rc::from([])
        };
        o.node_hold = if o.entry.is_merge() { hold } else { None };
        o.output_priority = if o.exit.is_split() {
            cursor(exit.output_cursor, output_cell.outputs)
        } else {
            0
        };
        if !o.exit.is_split() || o.split_routing.validate(o.exit).is_err() {
            o.split_routing = crate::ports::SplitRouting::RoundRobin;
            o.ratio_weights = [0; 3];
        }
        Ok(())
    }
    fn line_object(&self, geometry: LinePath, queue: ItemQueue) -> Object {
        let key = LogicalKey((1u128 << 127) | geometry.first().unwrap().id.0 as u128);
        let mut o = Object::ordinary(
            geometry.len().div_ceil(2) as u32,
            queue,
            key,
            self.config.units_per_meter,
            self.config.step,
        );
        o.geometry = SegmentGeometry::Centerline(geometry);
        o
    }
    /// Split strictly inside a path. The old exit (including distance zero)
    /// stays downstream; no split at the original exit is ever performed.
    fn cut_line(
        &mut self,
        id: SegmentId,
        at: usize,
        tx: &mut Transaction,
        work: &mut EditWork,
    ) -> Result<(SegmentId, SegmentId), Error> {
        let old = self.object(id)?;
        let length = old.length_distance();
        let half = (self.config.units_per_meter / 2) as i64;
        let cut = Distance::from_units(at as i64 * half);
        let count = old.line_path().ok_or(Error::UnsupportedObject)?.len();
        if at == 0 || at >= count {
            return Err(Error::InvalidCut);
        }
        work.splits += 1;
        work.boundaries += 1;
        let ordinal = old
            .queue
            .boundary_ordinal_compensated(length, cut, &mut tx.nodes)?;
        let offset = old.queue.prefix_offset(ordinal, length.minus(cut))?;
        let mut old = self.retire(id, tx)?;
        let geometry = path(&mut old)?;
        let (g_up, g_down) = geometry.split_at(at, &mut tx.lines)?;
        let min_dist = self.config.minimum_distance();
        let (q_down, mut q_up) =
            std::mem::replace(&mut old.queue, ItemQueue::with_minimum(min_dist))
                .split_at(ordinal, &mut tx.nodes)?;
        if !q_up.is_empty() {
            q_up.shift_head_compensated(offset, &mut tx.nodes)?;
        }
        let mut up = self.line_object(g_up, q_up);
        let mut down = self.line_object(g_down, q_down);
        up.step = old.step;
        down.step = old.step;
        up.inputs = old.inputs;
        up.entry = old.entry;
        up.priority = old.priority;
        up.merge_levels = old.merge_levels;
        up.producer_tags = old.producer_tags;
        up.node_hold = old.node_hold;
        down.output = old.output;
        down.extra_outputs = old.extra_outputs;
        down.exit = old.exit;
        down.output_priority = old.output_priority;
        down.split_routing = old.split_routing;
        down.ratio_weights = old.ratio_weights;
        let up = self.insert(up, tx)?;
        let down = self.insert(down, tx)?;
        self.replace_links(id, up, down, tx);
        self.objects.get_mut(&up).unwrap().output = Output::Downstream {
            segment: down,
            input: 0,
        };
        self.objects.get_mut(&down).unwrap().inputs[0] = Input::Upstream(up);
        Ok((up, down))
    }
    fn join_line(
        &mut self,
        up: SegmentId,
        down: SegmentId,
        tx: &mut Transaction,
        work: &mut EditWork,
    ) -> Result<SegmentId, Error> {
        work.joins += 1;
        let mut a = self.retire(up, tx)?;
        let mut b = self.retire(down, tx)?;
        let offset = b.queue.remaining_distance(b.length_distance());
        if !a.queue.is_empty() {
            a.queue.shift_head_compensated(offset, &mut tx.nodes)?;
        }
        let geometry = LinePath::join(path(&mut a)?, path(&mut b)?, &mut tx.lines)?;
        let min_dist = self.config.minimum_distance();
        let queue = ItemQueue::join(
            std::mem::replace(&mut b.queue, ItemQueue::with_minimum(min_dist)),
            std::mem::replace(&mut a.queue, ItemQueue::with_minimum(min_dist)),
            &mut tx.nodes,
        )?;
        let mut merged = self.line_object(geometry, queue);
        merged.step = a.step;
        merged.inputs = a.inputs;
        merged.entry = a.entry;
        merged.priority = a.priority;
        merged.merge_levels = a.merge_levels;
        merged.producer_tags = a.producer_tags;
        merged.node_hold = a.node_hold;
        merged.output = b.output;
        merged.extra_outputs = b.extra_outputs;
        merged.exit = b.exit;
        merged.output_priority = b.output_priority;
        merged.split_routing = b.split_routing;
        merged.ratio_weights = b.ratio_weights;
        let id = self.insert(merged, tx)?;
        self.replace_links(up, id, id, tx);
        self.replace_links(down, id, id, tx);
        Ok(id)
    }
    fn port_neighbors(&self, id: SegmentId, set: &mut BTreeSet<SegmentId>) {
        if let Ok(o) = self.object(id) {
            for input in o.inputs {
                if let Some((s, _)) = input.source() {
                    set.insert(s);
                }
            }
            for slot in 0..o.output_count() {
                if let Ok(Output::Downstream { segment, .. }) = o.output_at(slot) {
                    set.insert(segment);
                }
            }
        }
    }
    /// Incoming and outgoing arms meet transparently only at an ordinary
    /// center. The other connections are semantic junction ports.
    fn successor(&self, arm: LineArm) -> Result<Vec<(LineArm, usize, usize, bool)>, Error> {
        let mut edges = Vec::with_capacity(3);
        if arm.incoming {
            let cell = *self.cell_at(arm.position).ok_or(Error::InvalidCell)?.1;
            let input = cell
                .inputs
                .iter()
                .position(|s| *s == Some(arm.side))
                .ok_or(Error::InvalidCell)?;
            for (output, side) in cell.outputs.into_iter().flatten().enumerate() {
                edges.push((
                    LineArm {
                        side,
                        incoming: false,
                        ..arm
                    },
                    output,
                    if cell.is_merge() { input } else { 0 },
                    !cell.is_merge() && !cell.is_split(),
                ));
            }
        } else {
            let target = LineArm {
                position: arm.position.neighbor(arm.side)?,
                side: arm.side.opposite(),
                incoming: true,
            };
            if self.grid.arms.contains_key(&target) {
                edges.push((target, 0, 0, true));
            }
        }
        Ok(edges)
    }
    fn wire_lines(
        &mut self,
        dirty: &BTreeSet<SegmentId>,
        tx: &mut Transaction,
        work: &mut EditWork,
    ) -> Result<(), Error> {
        // Every endpoint of a dirty path is included; reset the old reciprocal
        // slots before deriving the new endpoint connections.
        let mut reset = dirty.clone();
        for &id in dirty {
            self.port_neighbors(id, &mut reset);
        }
        for &id in &reset {
            if self.object(id).is_err() {
                continue;
            }
            let o = self.objects.get_mut(&id).unwrap();
            tx.save(id, o);
            for input in &mut o.inputs {
                if dirty.contains(&id)
                    || input
                        .source()
                        .is_some_and(|(s, _)| dirty.contains(&s) || tx.retired.contains(&s))
                {
                    *input = Input::Free;
                }
            }
            for slot in 0..o.output_count() {
                if dirty.contains(&id)
                    || matches!(o.output_at(slot)?, Output::Downstream { segment, .. } if dirty.contains(&segment) || tx.retired.contains(&segment))
                {
                    o.write_output(slot, Output::Free);
                }
            }
        }
        for &id in dirty {
            if self.object(id).is_err() {
                continue;
            }
            let first = self.line_path(id)?.first().unwrap().arm;
            let last = self.line_path(id)?.last().unwrap().arm;
            let entry = if first.incoming {
                EntryPolicy::Single
            } else {
                self.cell_at(first.position).unwrap().1.entry_policy()
            };
            let exit = if !last.incoming {
                ExitPolicy::Single
            } else {
                self.cell_at(last.position).unwrap().1.exit_policy()
            };
            let o = self.objects.get_mut(&id).unwrap();
            o.entry = entry;
            o.exit = exit;
            o.priority %= o.input_count();
            o.output_priority %= o.output_count();
            if first.incoming
                && self
                    .grid
                    .sources
                    .contains(&first.position.neighbor(first.side)?)
            {
                o.inputs[0] = Input::Producer {
                    enabled: true,
                    quota: 1,
                };
            }
            if !last.incoming
                && self
                    .grid
                    .sources
                    .contains(&last.position.neighbor(last.side)?)
            {
                o.output = Output::Consumer {
                    enabled: true,
                    quota: 64,
                };
            }
        }
        // Outgoing edges of the reset neighbors restore links into dirty paths,
        // while their other slots keep their existing endpoints.
        for id in reset {
            if self.object(id).is_err() {
                continue;
            }
            let last = self.line_path(id)?.last().unwrap().arm;
            for (arm, output, input, _) in self.successor(last)? {
                let down = self.locate_arm(self.grid.arms[&arm])?.segment;
                if !dirty.contains(&id) && !dirty.contains(&down) {
                    continue;
                }
                if id == down {
                    return Err(Error::Cycle);
                }
                let o = self.objects.get_mut(&id).unwrap();
                tx.save(id, o);
                o.write_output(
                    output,
                    Output::Downstream {
                        segment: down,
                        input,
                    },
                );
                let o = self.objects.get_mut(&down).unwrap();
                tx.save(down, o);
                o.inputs[input] = Input::upstream(id, output);
                work.port_writes += 2;
            }
        }
        Ok(())
    }
    pub(crate) fn edit_centerlines(
        &mut self,
        mut delta: CenterlineDelta,
        tx: &mut Transaction,
        work: &mut EditWork,
    ) -> Result<CenterlineChangeSet, Error> {
        if self.grid.arms.is_empty() && !self.objects.is_empty() {
            return Err(Error::UnsupportedObject);
        }
        let half = self.config.half_cell_units()?;
        if self.config.minimum > half || self.config.step >= half {
            return Err(Error::InvalidConfig);
        }
        work.commands = delta.cells.len() + delta.sources.len();
        let mut positions = BTreeSet::new();
        let mut old_arms = BTreeSet::new();
        let mut clear_arms = BTreeSet::new();
        let mut desired = BTreeSet::new();
        let mut dirty = BTreeSet::new();
        for change in &delta.cells {
            if !positions.insert(change.position)
                || self.cell_at(change.position).map(|(_, c)| *c) != change.before
            {
                return Err(Error::InvalidCell);
            }
            for cell in [change.before, change.after].into_iter().flatten() {
                cell.validate()?;
                if cell.position != change.position {
                    return Err(Error::InvalidCell);
                }
                for arm in arms(cell) {
                    arm.position.neighbor(arm.side)?;
                }
            }
            if change.before == change.after {
                continue;
            }
            if let Some(cell) = change.before {
                old_arms.extend(arms(cell));
                if !change.after.is_some_and(|after| cell.same_ports(after)) {
                    clear_arms.extend(arms(cell));
                }
            }
            if let Some(cell) = change.after {
                desired.extend(arms(cell));
            }
        }
        delta.cells.retain(|c| c.before != c.after);
        let mut source_positions = BTreeSet::new();
        for change in &delta.sources {
            if !source_positions.insert(change.position)
                || self.grid.sources.contains(&change.position) != change.before
            {
                return Err(Error::InvalidCell);
            }
            for side in [
                Direction::North,
                Direction::East,
                Direction::South,
                Direction::West,
            ] {
                let p = change.position.neighbor(side)?;
                if let Some((_, cell)) = self.cell_at(p) {
                    for arm in arms(*cell) {
                        dirty.insert(self.locate_arm(self.grid.arms[&arm])?.segment);
                    }
                }
            }
        }
        let after_cells: BTreeMap<_, _> =
            delta.cells.iter().map(|c| (c.position, c.after)).collect();
        let after_sources: BTreeMap<_, _> = delta
            .sources
            .iter()
            .map(|c| (c.position, c.after))
            .collect();
        for p in positions.iter().chain(&source_positions) {
            let has_cell = after_cells
                .get(p)
                .map_or_else(|| self.cell_at(*p).is_some(), Option::is_some);
            let source = after_sources
                .get(p)
                .copied()
                .unwrap_or_else(|| self.grid.sources.contains(p));
            if has_cell && source {
                return Err(Error::OccupiedCell);
            }
        }
        let mut result = CenterlineChangeSet::default();
        // Isolate ALL changed-cell old arms before any topology is changed.
        // Left-to-right cuts keep the original old exit in the last fragment.
        let mut cuts: BTreeMap<SegmentId, BTreeSet<usize>> = BTreeMap::new();
        for arm in &old_arms {
            let arm_id = self.grid.arms[arm];
            self.guard_neighbors(arm_id, &mut dirty)?;
            let at = self.locate_arm(arm_id)?;
            cuts.entry(at.segment)
                .or_default()
                .extend([at.rank, at.rank + 1]);
        }
        for (segment, boundaries) in cuts {
            let count = self.line_path(segment)?.len();
            let mut current = segment;
            let mut base = 0;
            dirty.insert(segment);
            self.port_neighbors(segment, &mut dirty);
            for boundary in boundaries.into_iter().filter(|&q| q > 0 && q < count) {
                let (up, down) = self.cut_line(current, boundary - base, tx, work)?;
                dirty.extend([up, down]);
                current = down;
                base = boundary;
            }
        }
        // Only a physical port change clears items. Clear also the
        // arms that survive the change; geometry identity can still survive.
        for &arm in &clear_arms {
            let id = self.locate_arm(self.grid.arms[&arm])?.segment;
            let o = self.objects.get_mut(&id).ok_or(Error::Invariant)?;
            tx.save(id, o);
            let removed = o.queue.len();
            o.queue.clear(&mut tx.nodes);
            self.scalars.stats.removed += removed as u64;
            result.removed_items += removed;
        }
        for &arm in old_arms.difference(&desired) {
            let arm_id = self.grid.arms[&arm];
            let guard_tail = self.grid.guard_heads.get(&arm_id).copied();
            self.write_guard(arm_id, None, tx, work);
            if let Some(tail) = guard_tail {
                self.write_guard(tail, None, tx, work);
            }
            let id = self.locate_arm(arm_id)?.segment;
            self.port_neighbors(id, &mut dirty);
            let mut o = self.retire(id, tx)?;
            path(&mut o)?.retire(&mut tx.lines);
            result.removed_arms.push(arm_id);
            self.grid.arms.remove(&arm);
            tx.map_writes += 1;
        }
        for change in &delta.cells {
            let old = self.grid.occupied.get(&change.position).copied();
            let id = if let Some(id) = old {
                id
            } else {
                self.grid.last_id = self.grid.last_id.checked_add(1).ok_or(Error::IdExhausted)?;
                CellId(self.grid.last_id)
            };
            result.changed_cells.push(id);
            if let Some(after) = change.after {
                self.grid.cells.insert(id, after);
                self.grid.occupied.insert(change.position, id);
            } else {
                self.grid.cells.remove(&id);
                self.grid.occupied.remove(&change.position);
            }
            self.grid.selected.remove(&id);
            let old_state = self.grid.junctions.get(&id).copied();
            tx.map_writes += 2;
            if change.after.is_some_and(|c| c.is_merge() || c.is_split()) {
                let mut state = old_state.unwrap_or_default();
                if !change.after.unwrap().is_merge() {
                    state.hold = None;
                }
                if let Some(before) = change.before {
                    for side in before.inputs.into_iter().flatten() {
                        if !change.after.unwrap().inputs.contains(&Some(side)) {
                            state.levels[side as usize] = 0;
                        }
                    }
                }
                self.grid.junctions.insert(id, state);
            } else {
                self.grid.junctions.remove(&id);
            }
        }
        for change in &delta.sources {
            tx.map_writes += 1;
            if change.after {
                self.grid.sources.insert(change.position);
            } else {
                self.grid.sources.remove(&change.position);
            }
        }
        for &arm in desired.difference(&old_arms) {
            self.grid.last_arm = self
                .grid
                .last_arm
                .checked_add(1)
                .ok_or(Error::IdExhausted)?;
            let arm_id = ArmId(self.grid.last_arm);
            self.grid.arms.insert(arm, arm_id);
            tx.map_writes += 1;
            let record = ArmRecord {
                id: arm_id,
                cell: self.grid.occupied[&arm.position],
                arm,
            };
            let geometry = LinePath::build(&[record], &mut tx.lines)?;
            let o = self.line_object(
                geometry,
                ItemQueue::with_minimum(self.config.minimum_distance()),
            );
            let id = self.insert(o, tx)?;
            dirty.insert(id);
            result.created_arms.push(arm_id);
            // Existing neighbor endpoints may previously have been open.
            for side in [
                Direction::North,
                Direction::East,
                Direction::South,
                Direction::West,
            ] {
                if let Some((_, cell)) = self.cell_at(arm.position.neighbor(side)?) {
                    for a in arms(*cell) {
                        if let Some(&a) = self.grid.arms.get(&a) {
                            dirty.insert(self.locate_arm(a)?.segment);
                        }
                    }
                }
            }
        }
        for change in &delta.cells {
            if let Some(cell) = change.after {
                let arm = LineArm {
                    position: cell.position,
                    side: if cell.is_merge() {
                        cell.outputs[0].unwrap()
                    } else {
                        cell.inputs[0].unwrap()
                    },
                    incoming: !cell.is_merge(),
                };
                self.grid
                    .selected
                    .insert(self.grid.occupied[&cell.position], self.grid.arms[&arm]);
            }
        }
        dirty.retain(|id| self.object(*id).is_ok());
        // A preserved guard can lie far away on the same old path. Endpoint
        // identities find its partner in constant map lookups, not a walk.
        let candidates: Vec<_> = dirty.iter().copied().collect();
        for id in candidates {
            let line = self.line_path(id)?;
            for arm in [line.first().unwrap().id, line.last().unwrap().id] {
                self.guard_neighbors(arm, &mut dirty)?;
            }
        }
        // A changed center can remove the only semantic break in a cycle.
        // Linear fragments already have at least one changed-arm split, so
        // direct self-links are handled by a single rank cut.
        let candidates: Vec<_> = dirty.iter().copied().collect();
        for id in candidates {
            let last = self.line_path(id)?.last().unwrap().arm;
            if self.successor(last)?.iter().any(|(a, _, _, _)| {
                self.grid
                    .arms
                    .get(a)
                    .is_some_and(|&a| self.locate_arm(a).is_ok_and(|at| at.segment == id))
            }) {
                let count = self.line_path(id)?.len();
                let (up, down) = self.cut_line(id, count / 2, tx, work)?;
                dirty.remove(&id);
                dirty.extend([up, down]);
            }
        }
        self.wire_lines(&dirty, tx, work)?;
        self.compress_transparent_seams(&mut dirty, tx, work)?;
        self.sync_junction_cell_speeds(&mut dirty, tx, work)?;
        self.compress_transparent_seams(&mut dirty, tx, work)?;
        dirty.retain(|id| self.object(*id).is_ok());
        for &id in &dirty {
            self.project_junction(id)?;
            self.check_line_endpoint(id)?;
            self.sync_junction(id, Some(tx))?;
        }
        result.retired_segments = tx
            .retired
            .iter()
            .filter(|id| tx.original.get(id).is_some_and(Option::is_some))
            .copied()
            .collect();
        result.created_segments = tx
            .original
            .iter()
            .filter(|(id, old)| old.is_none() && self.object(**id).is_ok())
            .map(|(&id, _)| id)
            .collect();
        work.arms = old_arms.len() + result.created_arms.len();
        Ok(result)
    }
    fn compress_transparent_seams(
        &mut self,
        dirty: &mut BTreeSet<SegmentId>,
        tx: &mut Transaction,
        work: &mut EditWork,
    ) -> Result<(), Error> {
        let mut pending = BTreeSet::new();
        for &id in dirty.iter() {
            if self.object(id).is_err() {
                continue;
            }
            pending.insert(id);
            self.port_neighbors(id, &mut pending);
            let line = self.line_path(id)?;
            for arm in [line.first().unwrap().id, line.last().unwrap().id] {
                self.guard_neighbors(arm, &mut pending)?;
            }
        }
        while let Some(id) = pending.pop_first() {
            if self.object(id).is_err() {
                continue;
            }
            let last = self.line_path(id)?.last().unwrap().arm;
            for (arm, _, _, transparent) in self.successor(last)? {
                if !transparent {
                    continue;
                }
                let down = self.locate_arm(self.grid.arms[&arm])?.segment;
                work.self_edge_checks += 1;
                let tail = self.line_path(id)?.last().unwrap().id;
                let head = self.grid.arms[&arm];
                if id == down {
                    return Err(Error::Cycle);
                }
                if self.reciprocal(id, down)? {
                    self.write_guard(tail, Some(head), tx, work);
                    continue;
                }
                if self.object(id)?.step != self.object(down)?.step {
                    self.write_guard(tail, None, tx, work);
                    continue;
                }
                self.write_guard(tail, None, tx, work);
                let merged = self.join_line(id, down, tx, work)?;
                dirty.extend([down, merged]);
                pending.insert(merged);
                // The predecessor can become mergeable after a protected
                // two-path cycle was opened by this edit.
                self.port_neighbors(merged, &mut pending);
                break;
            }
        }
        Ok(())
    }
    /// Unified cell-edge speed boundary for junction cells (merge, split, and
    /// merge+split): every half-arm inside a junction cell runs at that cell's
    /// anchor speed (`selected[cell]`), cutting mismatched incoming arms at
    /// `len - 1` and mismatched outgoing arms at `1` so all speed transitions
    /// occur strictly at cell edges.
    fn sync_junction_cell_speeds(
        &mut self,
        dirty: &mut BTreeSet<SegmentId>,
        tx: &mut Transaction,
        work: &mut EditWork,
    ) -> Result<(), Error> {
        let mut junction_cells = BTreeSet::new();
        for &id in dirty.iter() {
            if self.object(id).is_err() {
                continue;
            }
            let line = self.line_path(id)?;
            for cell_id in [line.first().unwrap().cell, line.last().unwrap().cell] {
                if self
                    .grid
                    .cells
                    .get(&cell_id)
                    .is_some_and(|cell| cell.is_merge() || cell.is_split())
                {
                    junction_cells.insert(cell_id);
                }
            }
        }
        for cell_id in junction_cells {
            let Some(&cell) = self.grid.cells.get(&cell_id) else {
                continue;
            };
            let Some(&anchor_arm_id) = self.grid.selected.get(&cell_id) else {
                continue;
            };
            let anchor_seg = self.locate_arm(anchor_arm_id)?.segment;
            let target_step = self.object(anchor_seg)?.step;
            dirty.insert(anchor_seg);

            for side in cell.inputs.into_iter().flatten() {
                let in_arm = LineArm {
                    position: cell.position,
                    side,
                    incoming: true,
                };
                let Some(&in_arm_id) = self.grid.arms.get(&in_arm) else {
                    continue;
                };
                if in_arm_id == anchor_arm_id {
                    continue;
                }
                let in_seg = self.locate_arm(in_arm_id)?.segment;
                let seg_len = self.line_path(in_seg)?.len();
                let cur_step = self.object(in_seg)?.step;
                if cur_step == target_step {
                    dirty.insert(in_seg);
                    continue;
                }
                if seg_len > 1 {
                    let first_arm_id = self.line_path(in_seg)?.first().unwrap().id;
                    self.guard_neighbors(first_arm_id, dirty)?;
                    let (up, down) = self.cut_line(in_seg, seg_len - 1, tx, work)?;
                    self.objects.get_mut(&down).unwrap().step = target_step;
                    dirty.extend([up, down]);
                } else {
                    let o = self.objects.get_mut(&in_seg).unwrap();
                    tx.save(in_seg, o);
                    o.step = target_step;
                    dirty.insert(in_seg);
                    self.port_neighbors(in_seg, dirty);
                }
            }

            for side in cell.outputs.into_iter().flatten() {
                let out_arm = LineArm {
                    position: cell.position,
                    side,
                    incoming: false,
                };
                let Some(&out_arm_id) = self.grid.arms.get(&out_arm) else {
                    continue;
                };
                if out_arm_id == anchor_arm_id {
                    continue;
                }
                let out_seg = self.locate_arm(out_arm_id)?.segment;
                let seg_len = self.line_path(out_seg)?.len();
                let cur_step = self.object(out_seg)?.step;
                if cur_step == target_step {
                    dirty.insert(out_seg);
                    continue;
                }
                if seg_len > 1 {
                    let last_arm_id = self.line_path(out_seg)?.last().unwrap().id;
                    self.guard_neighbors(last_arm_id, dirty)?;
                    let (up, down) = self.cut_line(out_seg, 1, tx, work)?;
                    self.objects.get_mut(&up).unwrap().step = target_step;
                    dirty.extend([up, down]);
                } else {
                    let o = self.objects.get_mut(&out_seg).unwrap();
                    tx.save(out_seg, o);
                    o.step = target_step;
                    dirty.insert(out_seg);
                    self.port_neighbors(out_seg, dirty);
                }
            }
        }
        Ok(())
    }
    pub(crate) fn sync_centerline_speed_boundaries(&mut self, id: SegmentId) -> Result<(), Error> {
        let mut tx = Transaction {
            nodes: crate::item_queue::Journal::new(self.index.clone()),
            geometry: crate::item_queue::Journal::new(self.grid.index.clone()),
            retired: BTreeSet::new(),
            retired_neighbors: BTreeMap::new(),
            keys: std::collections::VecDeque::new(),
            neighbors: 0,
            lines: crate::line_path::GeometryJournal::new(self.grid.arm_index.clone()),
            map_writes: 0,
            original: BTreeMap::new(),
            editing: true,
            changed: false,
            metric_boundary: None,
        };
        let mut work = EditWork::default();
        let mut dirty = BTreeSet::new();
        dirty.insert(id);
        self.port_neighbors(id, &mut dirty);
        let result: Result<(), Error> = (|| {
            self.sync_junction_cell_speeds(&mut dirty, &mut tx, &mut work)?;
            self.compress_transparent_seams(&mut dirty, &mut tx, &mut work)?;
            dirty.retain(|seg| self.object(*seg).is_ok());
            for &seg in &dirty {
                self.project_junction(seg)?;
                self.check_line_endpoint(seg)?;
                self.sync_junction(seg, Some(&mut tx))?;
            }
            self.update_edit_stats(&tx)?;
            Ok(())
        })();
        for rid in tx.retired {
            self.objects.remove(&rid);
        }
        tx.nodes.commit();
        tx.geometry.commit();
        tx.lines.commit();
        if let Err(error) = result {
            self.failure = Some(error.clone());
            return Err(error);
        }
        Ok(())
    }
    fn check_line_endpoint(&self, id: SegmentId) -> Result<(), Error> {
        let o = self.object(id)?;
        let min_dist = self.config.minimum_distance();
        if o.queue.distance_sum() > o.length_distance().units() || o.queue.excess() < 0 {
            return Err(Error::Numerical);
        }
        let mut inner = 0;
        for (slot, input) in o.inputs.iter().enumerate() {
            if let Some((source, output)) = input.source() {
                let source = self.object(source)?;
                if source.output_at(output)?
                    != (Output::Downstream {
                        segment: id,
                        input: slot,
                    })
                {
                    return Err(Error::Invariant);
                }
                inner += usize::from(
                    source
                        .queue
                        .head_compensated()
                        .is_some_and(|head| head.cmp(min_dist).is_lt()),
                );
            }
        }
        if o.entry.is_merge() && inner > 1 {
            return Err(Error::InsufficientSpace);
        }
        for slot in 0..o.output_count() {
            if let Output::Downstream { segment, input } = o.output_at(slot)? {
                let down = self.object(segment)?;
                if down.inputs[input].source() != Some((id, slot)) {
                    return Err(Error::Invariant);
                }
                if (down.entry.is_merge() || !o.exit.is_split())
                    && !down.queue.is_empty()
                    && o.queue.head_compensated().is_some_and(|head| {
                        head.combine(down.queue.remaining_distance(down.length_distance()))
                            .cmp(min_dist)
                            .is_lt()
                    })
                {
                    return Err(Error::InsufficientSpace);
                }
            }
        }
        Ok(())
    }
    pub(crate) fn update_edit_stats(&mut self, tx: &Transaction) -> Result<(), Error> {
        for (&id, old) in &tx.original {
            let after = self
                .objects
                .get(&id)
                .filter(|o| o.active)
                .map(ObjectSummary::of);
            for (summary, add) in [(old, false), (&after, true)] {
                if let Some(s) = summary {
                    let stats = &mut self.scalars.stats;
                    if add {
                        stats.items += s.items;
                        stats.storage_blocks += s.blocks;
                        stats.objects += 1;
                        stats.segments += 1;
                        stats.blocks += s.length;
                        *self.heights.entry(s.height).or_default() += 1;
                    } else {
                        stats.items -= s.items;
                        stats.storage_blocks -= s.blocks;
                        stats.objects -= 1;
                        stats.segments -= 1;
                        stats.blocks -= s.length.min(stats.blocks);
                        let count = self.heights.get_mut(&s.height).ok_or(Error::Invariant)?;
                        *count -= 1;
                        if *count == 0 {
                            self.heights.remove(&s.height);
                        }
                    }
                }
            }
        }
        if !self.grid.arms.is_empty() {
            self.scalars.stats.blocks = self.grid.cells.len() as u64;
        }
        self.scalars.stats.height = self.heights.last_key_value().map_or(0, |(&h, _)| h);
        if self.scalars.stats.items as u64
            != self.scalars.stats.initial + self.scalars.stats.produced
                - self.scalars.stats.consumed
                - self.scalars.stats.removed
        {
            return Err(Error::Invariant);
        }
        Ok(())
    }
}
