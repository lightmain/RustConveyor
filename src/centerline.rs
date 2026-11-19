//! Grid centerline construction runs only when the editor publishes a world.
//! Half-cell identities preserve physical positions through path split/join.
use super::*;
use crate::grid::LineArm;
use crate::item_queue::Distance;

impl Simulator {
    pub(super) fn validate_centerlines(&self) -> Result<(), Error> {
        let mut total = 0;
        for (&id, o) in &self.objects {
            if let Some(path) = &o.lines {
                if path.is_empty() || self.config.minimum > o.metric_length() {
                    return Err(Error::Invariant);
                }
                total += path.len();
                for (rank, &arm) in path.iter().enumerate() {
                    if self.grid.arms.get(&arm) != Some(&(id, rank)) {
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
                    if rank + 1 < path.len() && arm.point(0.5) != path[rank + 1].point(0.0) {
                        return Err(Error::Invariant);
                    }
                }
            }
        }
        if total != self.grid.arms.len() || self.grid.selected.len() != self.grid.cells.len() {
            return Err(Error::Invariant);
        }
        self.check_center_spacing(|id| self.objects.get(&id).map(|o| &o.queue))
            .map_err(|_| Error::Invariant)?;
        Ok(())
    }

    /// Check transparent seams and merge approaches before publishing queues.
    /// C-1 split arms intentionally do not constrain unrelated output routes.
    pub(super) fn check_center_spacing<'a>(
        &self,
        queue: impl Fn(SegmentId) -> Option<&'a ItemQueue>,
    ) -> Result<(), Error> {
        let minimum = Distance::new(self.config.minimum);
        for (&id, o) in &self.objects {
            if o.lines.is_none() {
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
                            .combine(tail.remaining_distance(down.metric_length()))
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
    pub fn line_path(&self, segment: SegmentId) -> Result<&[LineArm], Error> {
        self.object(segment)?
            .lines
            .as_deref()
            .ok_or(Error::InvalidCell)
    }

    pub(super) fn line_position(o: &Object, distance: Distance) -> (Distance, usize) {
        let position = Distance::new(o.metric_length())
            .minus(distance)
            .max(Distance::default())
            .min(Distance::new(o.metric_length()));
        let count = o.lines.as_ref().unwrap().len();
        let mut rank = ((position.value() * 2.0).floor() as usize).min(count - 1);
        if position.cmp(Distance::new(rank as f64 * 0.5)).is_lt() {
            rank = rank.saturating_sub(1);
        }
        (position, rank)
    }

    pub fn grid_point(&self, item: ItemId) -> Result<[f64; 2], Error> {
        let (owner, distance) = self.index.locate_compensated(item)?;
        let o = self.object(owner)?;
        let lines = o.lines.as_ref().ok_or(Error::InvalidCell)?;
        let (position, rank) = Self::line_position(o, distance);
        Ok(lines[rank].point(position.minus(Distance::new(rank as f64 * 0.5)).value()))
    }

    /// Replace the editor world atomically, keeping surviving arms and ItemIds.
    /// Ordinary centers and shared cell borders compress into positive segments.
    pub fn rebuild_centerlines(&mut self, cells: &[Cell], sources: &[Coord]) -> Result<(), Error> {
        if self.objects.values().any(|o| o.lines.is_none())
            || self.config.minimum > 0.5
            || self.config.speed * self.config.dt >= 0.5
        {
            return Err(Error::InvalidConfig);
        }
        let mut next = Simulator::new(self.config)?;
        next.mode = self.mode;
        next.capture = self.capture;
        next.scalars.last_item = self.scalars.last_item;
        next.scalars.last_segment = self.scalars.last_segment;
        next.grid.last_id = self.grid.last_id;
        let sources: BTreeSet<_> = sources.iter().copied().collect();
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
                ItemQueue::new(self.config.minimum),
                LogicalKey(id.0 as u128),
            );
            let head = path[0];
            let tail = *path.last().unwrap();
            if !head.incoming {
                o.entry = next.cell_at(head.position).unwrap().1.entry_policy();
            }
            if tail.incoming {
                o.exit = next.cell_at(tail.position).unwrap().1.exit_policy();
            }
            for (rank, &arm) in path.iter().enumerate() {
                next.grid.arms.insert(arm, (id, rank));
            }
            o.lines = Some(path.into());
            next.keys.insert(o.key, id);
            next.objects.insert(id, o);
        }
        let ids: Vec<_> = next.active_ids().collect();
        for &id in &ids {
            let path = next.line_path(id)?;
            let head = path[0];
            let tail = *path.last().unwrap();
            if head.incoming && sources.contains(&head.position.neighbor(head.side)?) {
                next.set_input(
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
                    next.set_output(
                        id,
                        Output::Consumer {
                            enabled: true,
                            quota: 64,
                        },
                    )?;
                } else if let Some(&(down, _)) = next.grid.arms.get(&target) {
                    next.link(id, down, 0)?;
                }
            } else {
                let cell = *next.cell_at(tail.position).unwrap().1;
                for (output, side) in cell.outputs.into_iter().flatten().enumerate() {
                    let target = LineArm {
                        side,
                        incoming: false,
                        ..tail
                    };
                    let (down, _) = next.grid.arms[&target];
                    let input = cell
                        .inputs
                        .iter()
                        .position(|&d| d == Some(tail.side))
                        .unwrap();
                    next.link_ports(id, output, down, if cell.is_merge() { input } else { 0 })?;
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
            let (segment, rank) = next.grid.arms[&arm];
            let offset = usize::from(!next.line_path(segment)?[0].incoming);
            next.grid
                .selected
                .insert(cell_id, (segment, (rank + offset) / 2));
        }
        let mut items = Vec::new();
        for o in self.objects.values() {
            for ordinal in 0..o.queue.len() {
                let item = o.queue.at(ordinal)?.0;
                let (position, rank) =
                    Self::line_position(o, o.queue.prefix_compensated(ordinal + 1)?);
                let arm = o.lines.as_ref().unwrap()[rank];
                if let Some(&(segment, new_rank)) = next.grid.arms.get(&arm) {
                    let mut translated = position;
                    translated.add((new_rank as f64 - rank as f64) * 0.5);
                    items.push((item, segment, translated));
                }
            }
        }
        next.load_positioned_items(&items)?;
        // Cursors and holds belong to the junction center, independent of how
        // surrounding ordinary arms are compressed after an edit.
        for &id in &ids {
            let path = next.line_path(id)?;
            let endpoints = [(path[0], true), (*path.last().unwrap(), false)];
            for (arm, entrance) in endpoints {
                if let Some(&(old, _)) = self.grid.arms.get(&arm) {
                    let old = self.object(old)?;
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
                    let output_hold = remap(old.split_hold, before.outputs, after.outputs);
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
                        o.output_priority = old.output_priority % o.output_count();
                    }
                    if entrance && o.entry.is_merge() {
                        o.node_hold = input_hold;
                    }
                    if !entrance && o.exit.is_split() {
                        o.split_hold = output_hold;
                    }
                }
            }
        }
        next.scalars.stats = self.stats();
        next.scalars.stats.removed += (self.stats().items - items.len()) as u64;
        next.collect_stats()?;
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub(super) fn seed_line_position(
        &self,
        coord: Coord,
        progress: f64,
    ) -> Result<(SegmentId, Distance), Error> {
        let cell = self.cell_at(coord).ok_or(Error::InvalidCell)?.1;
        let incoming = progress < 0.5;
        let side = if incoming {
            cell.inputs[0]
        } else {
            cell.outputs[0]
        }
        .unwrap();
        let (segment, rank) = self.grid.arms[&LineArm {
            position: coord,
            side,
            incoming,
        }];
        let mut position = Distance::new(rank as f64 * 0.5);
        position.add(if incoming { progress } else { progress - 0.5 });
        Ok((segment, position))
    }

    pub(crate) fn center_input_allowed(&self, target: SegmentId, source: SegmentId) -> bool {
        self.object(target)
            .unwrap()
            .node_hold
            .is_some_and(|(item, _)| {
                self.index
                    .locate(item)
                    .is_ok_and(|(owner, _)| owner == source)
            })
    }

    pub(crate) fn center_split_busy(&self, id: SegmentId) -> bool {
        if self.mode != JunctionMode::C2 {
            return false;
        }
        let o = self.object(id).unwrap();
        (0..o.output_count()).any(|slot| {
            if let Ok(Output::Downstream { segment, .. }) = o.output_at(slot) {
                let down = self.object(segment).unwrap();
                !down.queue.is_empty()
                    && down
                        .queue
                        .remaining_distance(down.metric_length())
                        .cmp(Distance::new(self.config.minimum))
                        .is_lt()
            } else {
                false
            }
        })
    }

    pub(super) fn prepare_center_holds(&mut self, tx: &mut Transaction) -> Result<(), Error> {
        let split_ids: Vec<_> = self
            .active_ids()
            .filter(|&id| {
                let o = self.objects.get(&id).unwrap();
                o.lines.is_some() && o.split_hold.is_some()
            })
            .collect();
        for id in split_ids {
            let o = self.object(id)?;
            let (item, slot) = o.split_hold.unwrap();
            let retained = if let Output::Downstream { segment, .. } = o.output_at(slot)? {
                self.index
                    .locate_compensated(item)
                    .is_ok_and(|(owner, distance)| {
                        owner == segment
                            && Distance::new(self.object(owner).unwrap().metric_length())
                                .minus(distance)
                                .cmp(Distance::new(if self.mode == JunctionMode::C2 {
                                    self.config.minimum
                                } else {
                                    0.0
                                }))
                                .is_lt()
                    })
            } else {
                false
            };
            if !retained {
                let o = self.objects.get_mut(&id).unwrap();
                tx.save(id, o);
                o.split_hold = None;
            }
        }
        let ids: Vec<_> = self
            .active_ids()
            .filter(|&id| {
                let o = self.objects.get(&id).unwrap();
                o.lines.is_some() && o.entry.is_merge()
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
                            return distance.cmp(Distance::new(self.config.minimum)).is_lt();
                        }
                        owner == id
                            && Distance::new(o.metric_length())
                                .minus(distance)
                                .cmp(Distance::new(if self.mode == JunctionMode::C2 {
                                    self.config.minimum
                                } else {
                                    0.0
                                }))
                                .is_le()
                    })
            });
            // Mode switches/initial seeds drain existing occupants first.
            if hold.is_none()
                && self.mode == JunctionMode::C2
                && !o.queue.is_empty()
                && o.queue
                    .remaining_distance(o.metric_length())
                    .cmp(Distance::new(self.config.minimum))
                    .is_lt()
            {
                hold = Some((o.queue.at(o.queue.len() - 1)?.0, o.priority));
            }
            if hold.is_none() {
                let slot = crate::ports::select_merge_input(
                    (0..o.input_count()).filter_map(|slot| {
                        let (source, _) = o.inputs[slot].source()?;
                        Some((slot, self.object(source).ok()?.queue.head_compensated()?))
                    }),
                    o.input_count(),
                    o.priority,
                    &o.merge_levels,
                    Distance::new(self.config.minimum),
                    Distance::new(self.config.speed * self.config.dt),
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
