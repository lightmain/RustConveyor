//! Historical grid initialization/import and shared item seeding helpers.
//! The production editor uses centerline deltas; rebuild_grid is isolated
//! from worlds containing centerline geometry.
use crate::core::simulation::*;
use crate::grid::{Cell, CellId, Coord};
use crate::item_queue::{Distance, Index, ItemQueue, Journal, with_geometry};
use crate::ports::{Input, Output};
use crate::{Error, ItemId, LogicalKey, SegmentId};
use std::collections::{BTreeMap, BTreeSet};

impl Simulator {
    /// Atomically replace grid topology without advancing time. Surviving cells
    /// keep CellId, items keep ItemId and cell progress, deleted cells remove
    /// their items. Paths must already be compressed by the world editor.
    /// Adjacent declared boundary ports are connected automatically. A source
    /// coordinate supplies neighboring inputs and consumes neighboring outputs.
    pub fn rebuild_grid(&mut self, paths: &[Vec<Cell>], sources: &[Coord]) -> Result<(), Error> {
        self.ensure_running()?;
        if self.objects.values().any(|o| o.legacy_path().is_none()) {
            return Err(Error::InvalidCell);
        }
        let mut next = Simulator::new(self.config)?;
        next.scalars.last_segment = self.scalars.last_segment;
        next.scalars.last_item = self.scalars.last_item;
        next.grid.last_id = self.grid.last_id;
        next.capture = self.capture;
        let sources: BTreeSet<_> = sources.iter().copied().collect();
        for path in paths {
            let first = path.first().ok_or(Error::InvalidCell)?.position;
            let key = LogicalKey(((first.x as u32 as u128) << 32) | first.y as u32 as u128);
            next.add_grid_path(key, path)?;
        }
        if sources.iter().any(|p| next.grid.occupied.contains_key(p)) {
            return Err(Error::OccupiedCell);
        }
        // Rebuild the geometry index with existing identities where possible.
        next.grid.cells.clear();
        next.grid.occupied.clear();
        next.grid.index = Index::default();
        let ids: Vec<_> = next.active_ids().collect();
        for (&segment, cells) in ids.iter().zip(paths) {
            let mut geometry = ItemQueue::new(1);
            for chunk in cells.chunks(256) {
                let mut journal = Journal::new(next.grid.index.clone());
                for &cell in chunk {
                    let id = match self.grid.occupied.get(&cell.position) {
                        Some(&id) => id,
                        None => {
                            next.grid.last_id =
                                next.grid.last_id.checked_add(1).ok_or(Error::IdExhausted)?;
                            CellId(next.grid.last_id)
                        }
                    };
                    with_geometry(|| geometry.push(ItemId(id.0), 1, &mut journal))?;
                    next.grid.cells.insert(id, cell);
                    next.grid.occupied.insert(cell.position, id);
                }
                with_geometry(|| geometry.set_owner(segment, &mut journal));
                journal.commit();
            }
            next.objects
                .get_mut(&segment)
                .unwrap()
                .set_legacy_path(geometry);
        }
        for &segment in &ids {
            let head = next.boundary_cell(segment, true)?.unwrap();
            for (slot, side) in head.inputs.into_iter().enumerate() {
                if let Some(side) = side
                    && sources.contains(&head.position.neighbor(side)?)
                {
                    next.set_input(
                        segment,
                        slot,
                        Input::Producer {
                            enabled: true,
                            quota: 1,
                        },
                    )?;
                }
            }
            let tail = next.boundary_cell(segment, false)?.unwrap();
            for (slot, side) in tail.outputs.into_iter().enumerate() {
                let Some(side) = side else { continue };
                let position = tail.position.neighbor(side)?;
                if sources.contains(&position) {
                    next.set_port_output(
                        segment,
                        slot,
                        Output::Consumer {
                            enabled: true,
                            quota: 64,
                        },
                    )?;
                } else if let Some((cell, device)) = next.cell_at(position) {
                    let Some(input) = device
                        .inputs
                        .iter()
                        .position(|&d| d == Some(side.opposite()))
                    else {
                        continue;
                    };
                    let (target, rank) = next.locate_cell(cell)?;
                    if rank != 0 {
                        return Err(Error::InvalidCell);
                    }
                    next.link_ports(segment, slot, target, input)?;
                }
            }
        }
        // Preserve arbitration cursors by the physical boundary and direction.
        for &segment in &ids {
            for entrance in [true, false] {
                let cell = next.boundary_cell(segment, entrance)?.unwrap();
                if let Some((old_cell, old_device)) = self.cell_at(cell.position) {
                    let (old_segment, _) = self.locate_cell(old_cell)?;
                    let old = self.object(old_segment)?;
                    let (old_sides, sides, cursor) = if entrance {
                        (old_device.inputs, cell.inputs, old.priority)
                    } else {
                        (old_device.outputs, cell.outputs, old.output_priority)
                    };
                    let cursor = sides
                        .iter()
                        .position(|&s| s.is_some() && s == old_sides[cursor])
                        .unwrap_or(0);
                    let object = next.objects.get_mut(&segment).unwrap();
                    if entrance {
                        object.priority = cursor
                    } else {
                        object.output_priority = cursor
                    }
                }
            }
        }
        let mut items = Vec::new();
        for object in self.objects.values().filter(|o| o.active) {
            let path = object.legacy_path().ok_or(Error::InvalidCell)?;
            for ordinal in 0..object.queue.len() {
                let (item, _, tag) = object.queue.at_tagged(ordinal)?;
                // Keep the low-order compensation used by motion/reservations.
                // A display-only f64 cell progress cannot round-trip a tight queue.
                let (position, old_rank) =
                    object.grid_position(object.queue.prefix_compensated(ordinal + 1)?);
                let cell = CellId(with_geometry(|| path.at(old_rank))?.0.0);
                let coord = self.grid.cells[&cell].position;
                if let Some((new_cell, _)) = next.cell_at(coord) {
                    let (segment, rank) = next.locate_cell(new_cell)?;
                    let mut translated = position;
                    translated
                        .add((rank as i64 - old_rank as i64) * self.config.units_per_meter as i64);
                    items.push((item, tag, segment, translated));
                }
            }
        }
        next.load_positioned_items(&items)?;
        next.scalars.stats = self.stats();
        next.scalars.stats.removed += (self.stats().items - items.len()) as u64;
        next.collect_stats()?;
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// Seed an empty initial grid, without a simulation frame or editor motion.
    pub fn seed_grid_items(&mut self, items: &[(Coord, f64)]) -> Result<(), Error> {
        self.ensure_running()?;
        if self.stats().frame != 0 || self.stats().items != 0 || self.stats().initial != 0 {
            return Err(Error::InvalidConfig);
        }
        let last = self
            .scalars
            .last_item
            .checked_add(items.len() as u64)
            .ok_or(Error::IdExhausted)?;
        let items: Vec<_> = items
            .iter()
            .enumerate()
            .map(|(i, &(p, progress))| (ItemId(self.scalars.last_item + i as u64 + 1), p, progress))
            .collect();
        self.load_grid_items(&items)?;
        self.planning_cache.get_mut().invalidate();
        self.scalars.last_item = last;
        self.scalars.stats.initial = items.len() as u64;
        self.collect_stats()
    }

    fn load_grid_items(&mut self, items: &[(ItemId, Coord, f64)]) -> Result<(), Error> {
        let mut positioned = Vec::with_capacity(items.len());
        for &(item, coord, progress) in items {
            if !progress.is_finite() || !(0.0..=1.0).contains(&progress) {
                return Err(Error::InvalidCell);
            }
            if !self.grid.arms.is_empty() {
                let (segment, position) = self.seed_line_position(coord, progress)?;
                positioned.push((item, crate::ItemTag::DEFAULT, segment, position));
                continue;
            }
            let (cell, _) = self.cell_at(coord).ok_or(Error::InvalidCell)?;
            let (segment, rank) = self.locate_cell(cell)?;
            let progress_units = self
                .config
                .meters_to_units(progress)
                .map_err(|_| Error::InvalidCell)? as i64;
            let position = Distance::from_units(
                rank as i64 * self.config.units_per_meter as i64 + progress_units,
            );
            positioned.push((item, crate::ItemTag::DEFAULT, segment, position));
        }
        self.load_positioned_items(&positioned)
    }

    pub(crate) fn load_positioned_items(
        &mut self,
        items: &[(ItemId, crate::ItemTag, SegmentId, Distance)],
    ) -> Result<(), Error> {
        let mut by_segment: BTreeMap<SegmentId, Vec<(ItemId, crate::ItemTag, Distance)>> =
            BTreeMap::new();
        for &(item, tag, segment, position) in items {
            by_segment
                .entry(segment)
                .or_default()
                .push((item, tag, position));
        }
        let index = Index::default();
        let mut queues = BTreeMap::new();
        let min_dist = self.config.minimum_distance();
        for (segment, mut items) in by_segment {
            items.sort_by(|a, b| b.2.cmp(a.2).then(a.0.cmp(&b.0)));
            let length = self.object(segment)?.length_distance();
            let mut previous = length;
            let mut queue = ItemQueue::with_minimum(min_dist);
            for chunk in items.chunks(64) {
                let mut journal = Journal::new(index.clone());
                for &(id, tag, position) in chunk {
                    queue.push_compensated_tagged(
                        id,
                        previous.minus(position),
                        tag,
                        &mut journal,
                    )?;
                    previous = position;
                }
                queue.set_owner(segment, &mut journal);
                journal.commit();
            }
            if queue.remaining_distance(length).cmp(Distance::ZERO).is_lt() || queue.excess() < 0 {
                return Err(Error::InsufficientSpace);
            }
            queues.insert(segment, queue);
        }
        self.check_center_spacing(|id| queues.get(&id))?;
        self.index = index;
        for (id, object) in &mut self.objects {
            object.queue = queues
                .remove(id)
                .unwrap_or_else(|| ItemQueue::with_minimum(min_dist));
        }
        Ok(())
    }
}
