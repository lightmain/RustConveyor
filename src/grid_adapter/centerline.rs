//! Full construction for initialization/import and explicit reference tests.
//! Half-cell identities preserve physical positions through path split/join.
use crate::core::simulation::{Object, SegmentGeometry, Simulator, Transaction};
use crate::grid::LineArm;
use crate::grid::{Cell, CellId, Coord};
use crate::item_queue::Distance;
use crate::item_queue::ItemQueue;
use crate::line_path::{ArmId, ArmLocation, ArmRecord, GeometryJournal, LinePath};
use crate::ports::{Input, Output};
use crate::{Error, ItemId, LogicalKey, SegmentId};
use std::collections::{BTreeMap, BTreeSet};

impl Simulator {
    pub(crate) fn validate_centerlines(&self) -> Result<(), Error> {
        let mut total = 0;
        for (&id, o) in &self.objects {
            if let Some(path) = o.line_path() {
                path.validate()?;
                if path.is_empty() || self.config.minimum > o.length_units() {
                    return Err(Error::Invariant);
                }
                total += path.len();
                for (rank, record) in path.iter().enumerate() {
                    let arm = record.arm;
                    if self.grid.arms.get(&arm) != Some(&record.id)
                        || self.grid.arm_index.locate(record.id)?
                            != (ArmLocation { segment: id, rank })
                        || self.grid.occupied.get(&arm.position) != Some(&record.cell)
                    {
                        return Err(Error::Invariant);
                    }
                    let cell = self.cell_at(arm.position).ok_or(Error::Invariant)?.1;
                    let sides = if arm.incoming {
                        cell.inputs
                    } else {
                        cell.outputs
                    };
                    if !sides.contains(&Some(arm.side)) {
                        return Err(Error::Invariant);
                    }
                    if rank + 1 < path.len()
                        && arm.point(0.5) != path.arm_at(rank + 1)?.arm.point(0.0)
                    {
                        return Err(Error::Invariant);
                    }
                }
            }
        }
        if total != self.grid.arms.len()
            || total != self.grid.arm_index.len()
            || self.grid.selected.len() != self.grid.cells.len()
        {
            return Err(Error::Invariant);
        }
        self.check_center_spacing(|id| self.objects.get(&id).map(|o| &o.queue))
            .map_err(|_| Error::Invariant)?;
        self.validate_compression()?;
        Ok(())
    }

    /// Check transparent seams and merge approaches before publishing queues.
    /// Split arms intentionally do not constrain unrelated output routes.
    pub(crate) fn check_center_spacing<'a>(
        &self,
        queue: impl Fn(SegmentId) -> Option<&'a ItemQueue>,
    ) -> Result<(), Error> {
        let minimum = self.config.minimum_distance();
        for (&id, o) in &self.objects {
            if !o.is_centerline() {
                continue;
            }
            let mut approaching = 0;
            if o.entry.is_merge() {
                for input in o.inputs {
                    if let Some((source, _)) = input.source()
                        && let Some(head) = queue(source).and_then(ItemQueue::head_compensated)
                        && head.cmp(minimum).is_lt()
                    {
                        approaching += 1;
                    }
                }
                if approaching > 1 {
                    return Err(Error::InsufficientSpace);
                }
            }
            let Some(head) = queue(id).and_then(ItemQueue::head_compensated) else {
                continue;
            };
            for slot in 0..o.output_count() {
                if let Output::Downstream { segment, .. } = o.output_at(slot)? {
                    let down = self.object(segment)?;
                    if (down.entry.is_merge() || !o.exit.is_split())
                        && let Some(tail) = queue(segment).filter(|q| !q.is_empty())
                        && head
                            .combine(tail.remaining_distance(down.length_distance()))
                            .cmp(minimum)
                            .is_lt()
                    {
                        return Err(Error::InsufficientSpace);
                    }
                }
            }
        }
        Ok(())
    }
    pub fn line_path(&self, segment: SegmentId) -> Result<&LinePath, Error> {
        self.object(segment)?.line_path().ok_or(Error::InvalidCell)
    }
    /// Full diagnostic export; linear in the number of arms.
    pub fn export_line_path(&self, segment: SegmentId) -> Result<Vec<ArmRecord>, Error> {
        Ok(self.line_path(segment)?.iter().collect())
    }
    pub fn locate_arm(&self, arm: ArmId) -> Result<ArmLocation, Error> {
        let at = self.grid.arm_index.locate(arm)?;
        self.object(at.segment)?;
        Ok(at)
    }
    pub fn arm_id(&self, arm: LineArm) -> Option<ArmId> {
        self.grid.arms.get(&arm).copied()
    }

    pub(crate) fn line_position(o: &Object, distance: Distance) -> (Distance, usize) {
        let total = o.length_distance();
        let position = total.minus(distance).max(Distance::ZERO).min(total);
        let count = o.line_path().unwrap().len();
        let half = (o.units_per_meter / 2) as i64;
        let rank = ((position.units() / half) as usize).min(count - 1);
        (position, rank)
    }

    pub fn grid_point(&self, item: ItemId) -> Result<[f64; 2], Error> {
        let (owner, distance) = self.index.locate_compensated(item)?;
        let o = self.object(owner)?;
        let lines = o.line_path().ok_or(Error::InvalidCell)?;
        let (position, rank) = Self::line_position(o, distance);
        let half = (o.units_per_meter / 2) as i64;
        let local = (position.units() - rank as i64 * half) as f64 / o.units_per_meter as f64;
        Ok(lines.arm_at(rank)?.arm.point(local))
    }

    /// Explicit initialization/import/reference reconstruction. Linear or
    /// higher cost in the full input; never used by production edit gestures.
    /// Preserves surviving arm and item identities when importing a new world.
    pub fn rebuild_centerlines(&mut self, cells: &[Cell], sources: &[Coord]) -> Result<(), Error> {
        self.ensure_running()?;
        let half = self.config.half_cell_units()?;
        if self.objects.values().any(|o| !o.is_centerline())
            || self.config.minimum > half
            || self.config.step >= half
        {
            return Err(Error::InvalidConfig);
        }
        let mut next = Simulator::new(self.config)?;
        next.capture = self.capture;
        next.scalars.last_item = self.scalars.last_item;
        next.scalars.last_segment = self.scalars.last_segment;
        next.grid.last_id = self.grid.last_id;
        next.grid.last_arm = self.grid.last_arm;
        let sources: BTreeSet<_> = sources.iter().copied().collect();
        next.grid.sources = sources.clone();
        let mut arms = BTreeSet::new();
        for &cell in cells {
            cell.validate()?;
            if sources.contains(&cell.position) || next.grid.occupied.contains_key(&cell.position) {
                return Err(Error::OccupiedCell);
            }
            let id = if let Some(&id) = self.grid.occupied.get(&cell.position) {
                id
            } else {
                next.grid.last_id = next.grid.last_id.checked_add(1).ok_or(Error::IdExhausted)?;
                CellId(next.grid.last_id)
            };
            next.grid.cells.insert(id, cell);
            next.grid.occupied.insert(cell.position, id);
            for (incoming, sides) in [(true, cell.inputs), (false, cell.outputs)] {
                for side in sides.into_iter().flatten() {
                    arms.insert(LineArm {
                        position: cell.position,
                        side,
                        incoming,
                    });
                }
            }
        }
        let mut successor = BTreeMap::new();
        let mut predecessor = BTreeMap::new();
        for &arm in &arms {
            let cell = next.cell_at(arm.position).unwrap().1;
            let target = if arm.incoming {
                if cell.is_merge() || cell.is_split() {
                    None
                } else {
                    Some(LineArm {
                        side: cell.outputs[0].unwrap(),
                        incoming: false,
                        ..arm
                    })
                }
            } else {
                Some(LineArm {
                    position: arm.position.neighbor(arm.side)?,
                    side: arm.side.opposite(),
                    incoming: true,
                })
                .filter(|a| arms.contains(a))
            };
            if let Some(target) = target {
                successor.insert(arm, target);
                predecessor.insert(target, arm);
            }
        }
        let mut visited = BTreeSet::new();
        let mut paths = Vec::new();
        for &start in arms.iter().filter(|a| !predecessor.contains_key(a)) {
            let mut path = Vec::new();
            let mut arm = start;
            while visited.insert(arm) {
                path.push(arm);
                let Some(&target) = successor.get(&arm) else {
                    break;
                };
                arm = target;
            }
            // One junction in a loop can create a positive self-edge. Keep a
            // second ordinary seam so the existing event planner stays bounded.
            if path.first().unwrap().position == path.last().unwrap().position
                && !path.first().unwrap().incoming
                && path.last().unwrap().incoming
            {
                let half = path.len() / 2;
                paths.push(path[..half].to_vec());
                paths.push(path[half..].to_vec());
            } else {
                paths.push(path);
            }
        }
        for &start in &arms {
            if visited.contains(&start) {
                continue;
            }
            let mut path = Vec::new();
            let mut arm = start;
            while visited.insert(arm) {
                path.push(arm);
                arm = successor[&arm];
            }
            let half = path.len() / 2;
            if half == 0 {
                return Err(Error::InvalidCell);
            }
            paths.push(path[..half].to_vec());
            paths.push(path[half..].to_vec());
        }
        for path in paths {
            let id = next.segment_id()?;
            let mut o = Object::ordinary(
                path.len().div_ceil(2) as u32,
                ItemQueue::with_minimum(self.config.minimum_distance()),
                LogicalKey(id.0 as u128),
                self.config.units_per_meter,
                self.config.step,
            );
            let head = path[0];
            let tail = *path.last().unwrap();
            if !head.incoming {
                o.entry = next.cell_at(head.position).unwrap().1.entry_policy();
            }
            if tail.incoming {
                o.exit = next.cell_at(tail.position).unwrap().1.exit_policy();
            }
            let mut records = Vec::with_capacity(path.len());
            for &arm in &path {
                let cell = next.grid.occupied[&arm.position];
                let arm_id = if self.grid.occupied.get(&arm.position) == Some(&cell)
                    && let Some(&arm_id) = self.grid.arms.get(&arm)
                {
                    arm_id
                } else {
                    next.grid.last_arm = next
                        .grid
                        .last_arm
                        .checked_add(1)
                        .ok_or(Error::IdExhausted)?;
                    ArmId(next.grid.last_arm)
                };
                next.grid.arms.insert(arm, arm_id);
                records.push(ArmRecord {
                    id: arm_id,
                    cell,
                    arm,
                });
            }
            let mut tx = GeometryJournal::new(next.grid.arm_index.clone());
            let mut geometry = LinePath::build(&records, &mut tx)?;
            geometry.bind_owner(id, &mut tx);
            tx.commit();
            o.geometry = SegmentGeometry::Centerline(geometry);
            next.keys.insert(o.key, id);
            next.objects.insert(id, o);
        }
        let ids: Vec<_> = next.active_ids().collect();
        for &id in &ids {
            let path = next.line_path(id)?;
            let head = path.first().unwrap().arm;
            let tail = path.last().unwrap().arm;
            if head.incoming && sources.contains(&head.position.neighbor(head.side)?) {
                next.set_input_derived(
                    id,
                    0,
                    Input::Producer {
                        enabled: true,
                        quota: 1,
                    },
                )?;
            }
            if !tail.incoming {
                let target = LineArm {
                    position: tail.position.neighbor(tail.side)?,
                    side: tail.side.opposite(),
                    incoming: true,
                };
                if sources.contains(&target.position) {
                    next.set_port_output_derived(
                        id,
                        0,
                        Output::Consumer {
                            enabled: true,
                            quota: 64,
                        },
                    )?;
                } else if let Some(&arm_id) = next.grid.arms.get(&target) {
                    let down = next.locate_arm(arm_id)?.segment;
                    next.link_ports_derived(id, 0, down, 0)?;
                }
            } else {
                let cell = *next.cell_at(tail.position).unwrap().1;
                for (output, side) in cell.outputs.into_iter().flatten().enumerate() {
                    let target = LineArm {
                        side,
                        incoming: false,
                        ..tail
                    };
                    let down = next.locate_arm(next.grid.arms[&target])?.segment;
                    let input = cell
                        .inputs
                        .iter()
                        .position(|&d| d == Some(tail.side))
                        .unwrap();
                    next.link_ports_derived(
                        id,
                        output,
                        down,
                        if cell.is_merge() { input } else { 0 },
                    )?;
                }
            }
        }
        for (&cell_id, cell) in &next.grid.cells {
            let arm = LineArm {
                position: cell.position,
                side: if cell.is_merge() {
                    cell.outputs[0].unwrap()
                } else {
                    cell.inputs[0].unwrap()
                },
                incoming: !cell.is_merge(),
            };
            next.grid.selected.insert(cell_id, next.grid.arms[&arm]);
        }
        let mut items = Vec::new();
        for o in self.objects.values() {
            for ordinal in 0..o.queue.len() {
                let (item, _, tag) = o.queue.at_tagged(ordinal)?;
                let (position, rank) =
                    Self::line_position(o, o.queue.prefix_compensated(ordinal + 1)?);
                let arm = o.line_path().unwrap().arm_at(rank)?.arm;
                if !self
                    .cell_at(arm.position)
                    .zip(next.cell_at(arm.position))
                    .is_some_and(|((_, before), (_, after))| before.same_ports(*after))
                {
                    continue;
                }
                if let Some(&arm_id) = next.grid.arms.get(&arm) {
                    let ArmLocation {
                        segment,
                        rank: new_rank,
                    } = next.locate_arm(arm_id)?;
                    let mut translated = position;
                    translated.add((new_rank as i64 - rank as i64) * half as i64);
                    items.push((item, tag, segment, translated));
                }
            }
        }
        next.load_positioned_items(&items)?;
        // Cursors and holds belong to the junction center, independent of how
        // surrounding ordinary arms are compressed after an edit.
        for &id in &ids {
            let path = next.line_path(id)?;
            let endpoints = [
                (path.first().unwrap().arm, true),
                (path.last().unwrap().arm, false),
            ];
            for (arm, entrance) in endpoints {
                if let Some(&arm_id) = self.grid.arms.get(&arm) {
                    let old = self.object(self.locate_arm(arm_id)?.segment)?;
                    let before = self.cell_at(arm.position).unwrap().1;
                    let after = *next.cell_at(arm.position).unwrap().1;
                    let remap =
                        |hold: Option<(ItemId, usize)>,
                         before: [Option<crate::grid::Direction>; 3],
                         after: [Option<crate::grid::Direction>; 3]| {
                            let (item, slot) = hold?;
                            let side = before.get(slot).copied().flatten()?;
                            let slot = after.iter().position(|&s| s == Some(side))?;
                            next.index.locate(item).ok()?;
                            Some((item, slot))
                        };
                    let input_hold = remap(old.node_hold, before.inputs, after.inputs);
                    let o = next.objects.get_mut(&id).unwrap();
                    if entrance {
                        o.priority = before
                            .inputs
                            .get(old.priority)
                            .and_then(|side| after.inputs.iter().position(|s| s == side))
                            .unwrap_or(0)
                            % o.input_count();
                        if o.entry.is_merge() && !old.merge_levels.is_empty() {
                            o.merge_levels = (0..o.input_count())
                                .map(|slot| {
                                    before
                                        .inputs
                                        .iter()
                                        .position(|side| *side == after.inputs[slot])
                                        .and_then(|slot| old.merge_levels.get(slot).copied())
                                        .unwrap_or(0)
                                })
                                .collect::<Vec<_>>()
                                .into();
                        }
                    } else {
                        o.output_priority = before
                            .outputs
                            .get(old.output_priority)
                            .and_then(|side| after.outputs.iter().position(|s| s == side))
                            .unwrap_or(0)
                            % o.output_count();
                    }
                    if entrance && o.entry.is_merge() {
                        o.node_hold = input_hold;
                    }
                }
            }
        }
        next.scalars.stats = self.stats();
        next.scalars.stats.removed += (self.stats().items - items.len()) as u64;
        next.collect_stats()?;
        for id in ids {
            next.sync_junction(id, None)?;
        }
        next.initialize_guards()?;
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub(crate) fn seed_line_position(
        &self,
        coord: Coord,
        progress: f64,
    ) -> Result<(SegmentId, Distance), Error> {
        let cell = self.cell_at(coord).ok_or(Error::InvalidCell)?.1;
        let half = self.config.half_cell_units()? as i64;
        let progress_units = self
            .config
            .meters_to_units(progress)
            .map_err(|_| Error::InvalidCell)? as i64;
        let incoming = progress_units < half;
        let side = if incoming {
            cell.inputs[0]
        } else {
            cell.outputs[0]
        }
        .unwrap();
        let arm = self.grid.arms[&LineArm {
            position: coord,
            side,
            incoming,
        }];
        let ArmLocation { segment, rank } = self.locate_arm(arm)?;
        let position = Distance::from_units(
            rank as i64 * half
                + if incoming {
                    progress_units
                } else {
                    progress_units - half
                },
        );
        Ok((segment, position))
    }

    /// Explicit physical import into an empty initial world. The half-cell
    /// identity is required so junction items do not switch sides on loading.
    pub fn seed_arm_items(&mut self, items: &[(LineArm, f64)]) -> Result<(), Error> {
        self.ensure_running()?;
        if self.stats().frame != 0 || self.stats().items != 0 || self.stats().initial != 0 {
            return Err(Error::InvalidConfig);
        }
        let half = self.config.half_cell_units()?;
        let last = self
            .scalars
            .last_item
            .checked_add(items.len() as u64)
            .ok_or(Error::IdExhausted)?;
        let mut positioned = Vec::new();
        for (i, &(arm, progress)) in items.iter().enumerate() {
            if !progress.is_finite() || !(0.0..=0.5).contains(&progress) {
                return Err(Error::InvalidCell);
            }
            let progress_units = self
                .config
                .meters_to_units(progress)
                .map_err(|_| Error::InvalidCell)?;
            if progress_units > half {
                return Err(Error::InvalidCell);
            }
            let arm_id = *self.grid.arms.get(&arm).ok_or(Error::InvalidCell)?;
            let at = self.locate_arm(arm_id)?;
            let position =
                Distance::from_units(at.rank as i64 * half as i64 + progress_units as i64);
            positioned.push((
                ItemId(self.scalars.last_item + i as u64 + 1),
                crate::ItemTag::DEFAULT,
                at.segment,
                position,
            ));
        }
        self.load_positioned_items(&positioned)?;
        self.scalars.last_item = last;
        self.scalars.stats.initial = items.len() as u64;
        self.planning_cache.get_mut().invalidate();
        self.collect_stats()?;
        self.validate()
    }

    pub(crate) fn center_input_allowed(
        &self,
        hold: Option<(ItemId, usize)>,
        source: SegmentId,
    ) -> bool {
        hold.is_some_and(|(item, _)| {
            self.index
                .locate(item)
                .is_ok_and(|(owner, _)| owner == source)
        })
    }

    pub(crate) fn prepare_center_holds(&mut self, tx: &mut Transaction) -> Result<(), Error> {
        let min_dist = self.config.minimum_distance();
        let ids: Vec<_> = self
            .active_ids()
            .filter(|&id| {
                let o = self.objects.get(&id).unwrap();
                (o.is_centerline() || matches!(o.geometry, SegmentGeometry::Metric { .. }))
                    && o.entry.is_merge()
            })
            .collect();
        for id in ids {
            let o = self.object(id)?;
            let old = o.node_hold;
            let mut hold = old.filter(|&(item, slot)| {
                self.index
                    .locate_compensated(item)
                    .is_ok_and(|(owner, distance)| {
                        if o.inputs
                            .get(slot)
                            .and_then(|i| i.source())
                            .is_some_and(|(s, _)| s == owner)
                        {
                            return distance.cmp(min_dist).is_lt();
                        }
                        owner == id
                            && o.length_distance()
                                .minus(distance)
                                .cmp(Distance::ZERO)
                                .is_le()
                    })
            });
            if hold.is_none() {
                let slot = crate::ports::select_merge_input(
                    (0..o.input_count()).filter_map(|slot| {
                        let (source, _) = o.inputs[slot].source()?;
                        let src = self.object(source).ok()?;
                        Some((slot, src.queue.head_compensated()?, src.step_distance()))
                    }),
                    o.input_count(),
                    o.priority,
                    &o.merge_levels,
                    min_dist,
                );
                if let Some(slot) = slot {
                    let (source, _) = o.inputs[slot].source().unwrap();
                    hold = Some((self.object(source)?.queue.at(0)?.0, slot));
                }
            }
            if hold != old {
                let o = self.objects.get_mut(&id).unwrap();
                tx.save(id, o);
                o.node_hold = hold;
            }
        }
        Ok(())
    }
}
