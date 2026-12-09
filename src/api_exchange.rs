//! Explicit identity exchanges at detached single-policy boundaries.
use super::*;
use crate::distance::Distance;
use crate::ports::{Input, Output};

impl Network {
    fn exchange_endpoint(
        &self,
        key: SegmentKey,
        slot: usize,
        producer: bool,
        limit: usize,
    ) -> Result<SegmentId, Error> {
        self.sim.ensure_running()?;
        if limit > 64 {
            return Err(Error::InvalidConfig);
        }
        let id = self.id(key)?;
        let object = self.sim.object(id)?;
        if slot != 0
            || (producer && object.entry != EntryPolicy::Single)
            || (!producer && object.exit != ExitPolicy::Single)
        {
            return Err(Error::UnsupportedObject);
        }
        let occupied = if producer {
            !matches!(
                object.inputs[0],
                Input::Free | Input::Producer { enabled: false, .. }
            )
        } else {
            !matches!(
                object.output_at(0)?,
                Output::Free | Output::Consumer { enabled: false, .. }
            )
        };
        if occupied {
            return Err(Error::OccupiedEndpoint);
        }
        Ok(id)
    }
    fn settle_exchange(
        &mut self,
        id: SegmentId,
        old: (usize, usize, usize),
        produced: bool,
        journal: Journal,
        result: Result<Vec<ItemId>, Error>,
    ) -> Result<ExchangeResult, Error> {
        let changed = journal.changed();
        journal.commit();
        let ids = match result {
            Ok(ids) => ids,
            Err(error) => {
                if changed {
                    self.sim.failure = Some(error.clone());
                }
                return Err(error);
            }
        };
        for &item in &ids {
            if produced {
                self.routes.insert(
                    item,
                    RememberedRoute {
                        owner: id,
                        input: 0,
                    },
                );
            } else {
                self.routes.remove(&item);
            }
        }
        let object = self.sim.object(id)?;
        let new = (
            object.queue.len(),
            object.queue.blocks(),
            object.queue.height(),
        );
        let stats = &mut self.sim.scalars.stats;
        stats.items = stats.items - old.0 + new.0;
        stats.storage_blocks = stats.storage_blocks - old.1 + new.1;
        if produced {
            stats.produced += ids.len() as u64;
        } else {
            stats.consumed += ids.len() as u64;
        }
        let height_count = self.sim.heights.get_mut(&old.2).ok_or(Error::Invariant)?;
        *height_count -= 1;
        if *height_count == 0 {
            self.sim.heights.remove(&old.2);
        }
        *self.sim.heights.entry(new.2).or_default() += 1;
        self.sim.scalars.stats.height = self
            .sim
            .heights
            .last_key_value()
            .map_or(0, |(&height, _)| height);
        self.sim.planning_cache.get_mut().changed(id);
        Ok(ExchangeResult {
            count: ids.len(),
            ids,
        })
    }
    /// Submit specified identities in FIFO insertion order between ticks.
    /// The entire input is validated even beyond limit; capacity may settle
    /// fewer. New items enter at the inlet and are not moved here.
    pub fn insert_items(
        &mut self,
        key: SegmentKey,
        slot: usize,
        ids: &[ItemId],
        limit: usize,
    ) -> Result<ExchangeResult, Error> {
        let tagged: Vec<_> = ids.iter().map(|&id| (id, ItemTag::DEFAULT)).collect();
        self.insert_items_tagged(key, slot, &tagged, limit)
    }
    /// Submit tagged identities in FIFO insertion order at a detached single inlet.
    pub fn insert_items_tagged(
        &mut self,
        key: SegmentKey,
        slot: usize,
        items: &[(ItemId, ItemTag)],
        limit: usize,
    ) -> Result<ExchangeResult, Error> {
        let id = self.exchange_endpoint(key, slot, true, limit)?;
        if items.len() > 64 {
            return Err(Error::InvalidConfig);
        }
        let mut seen = std::collections::BTreeSet::new();
        for &(item, _) in items {
            if item.0 == 0
                || item.0 > self.sim.item_limit
                || !seen.insert(item)
                || self.sim.index.locate(item).is_ok()
            {
                return Err(Error::InvalidItem);
            }
        }
        if (self.stats().items as u64)
            .checked_add(items.len() as u64)
            .is_none_or(|count| count > 1 << 53)
        {
            return Err(Error::InvalidConfig);
        }
        let object = self.sim.object(id)?;
        let old = (
            object.queue.len(),
            object.queue.blocks(),
            object.queue.height(),
        );
        let mut journal = Journal::new(self.sim.index.clone());
        let min_dist = self.sim.config.minimum_distance();
        let result = (|| {
            let mut accepted = Vec::new();
            for &(item, tag) in items.iter().take(limit) {
                let object = self.sim.objects.get_mut(&id).ok_or(Error::Invariant)?;
                if !object.has_entrance_space(min_dist) {
                    break;
                }
                let gap = object.queue.remaining_distance(object.length_distance());
                object
                    .queue
                    .push_compensated_tagged(item, gap, tag, &mut journal)?;
                object.queue.set_owner(id, &mut journal);
                self.sim.scalars.last_item = self.sim.scalars.last_item.max(item.0);
                accepted.push(item);
            }
            Ok(accepted)
        })();
        self.settle_exchange(id, old, true, journal, result)
    }
    /// Extract only items already at the outlet. No future movement or
    /// downstream pull is predicted, and no time is advanced.
    pub fn extract_items(
        &mut self,
        key: SegmentKey,
        slot: usize,
        limit: usize,
    ) -> Result<ExchangeResult, Error> {
        let id = self.exchange_endpoint(key, slot, false, limit)?;
        let object = self.sim.object(id)?;
        let old = (
            object.queue.len(),
            object.queue.blocks(),
            object.queue.height(),
        );
        let mut journal = Journal::new(self.sim.index.clone());
        let result = (|| {
            let mut extracted = Vec::new();
            let object = self.sim.objects.get_mut(&id).ok_or(Error::Invariant)?;
            for _ in 0..limit {
                if !object
                    .queue
                    .head_compensated()
                    .is_some_and(|gap| gap.cmp(Distance::default()).is_eq())
                {
                    break;
                }
                extracted.push(object.queue.pop(&mut journal)?.ok_or(Error::Invariant)?);
            }
            object.queue.set_owner(id, &mut journal);
            Ok(extracted)
        })();
        self.settle_exchange(id, old, false, journal, result)
    }

    /// Frame-boundary mid-belt insertion of a single item at `position in [0.0, length]`.
    /// Rejects atomically if the position is out of bounds or violates minimum spacing
    /// against neighbors or transparent seams. Does not advance frame clock or record
    /// an entry route (`entry_route(id)` will be `None`).
    pub fn insert_item_at(
        &mut self,
        key: SegmentKey,
        position: f64,
        id: ItemId,
    ) -> Result<(), Error> {
        self.insert_item_at_with_tag(key, position, id, ItemTag::DEFAULT)
    }

    /// Frame-boundary mid-belt insertion with an explicit [`ItemTag`].
    pub fn insert_item_at_with_tag(
        &mut self,
        key: SegmentKey,
        position: f64,
        id: ItemId,
        tag: ItemTag,
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let pos_units = self.config().meters_to_units(position)?;
        self.insert_item_at_units_with_tag(key, pos_units, id, tag)
    }

    /// Exact integer-unit mid-belt insertion at `position_units in [0, length_units]`.
    pub fn insert_item_at_units(
        &mut self,
        key: SegmentKey,
        position_units: u64,
        id: ItemId,
    ) -> Result<(), Error> {
        self.insert_item_at_units_with_tag(key, position_units, id, ItemTag::DEFAULT)
    }

    /// Exact integer-unit mid-belt insertion with an explicit [`ItemTag`].
    pub fn insert_item_at_units_with_tag(
        &mut self,
        key: SegmentKey,
        position_units: u64,
        id: ItemId,
        tag: ItemTag,
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let seg_id = self.id(key)?;
        self.sim
            .insert_item_at_units_tagged(seg_id, position_units, id, tag)?;
        self.routes.remove(&id);
        Ok(())
    }

    /// Frame-boundary mid-belt extraction of a single item by stable `ItemId`.
    /// Returns its pre-extraction location, clears any remembered entry route, and
    /// releases any merge reservation holding the item.
    pub fn extract_item(&mut self, id: ItemId) -> Result<Location, Error> {
        let (segment, units) = self.extract_item_units(id)?;
        Ok(Location {
            segment,
            position: self.config().units_to_meters(units),
        })
    }

    /// Exact integer-unit mid-belt extraction of a single item by stable `ItemId`.
    pub fn extract_item_units(&mut self, id: ItemId) -> Result<(SegmentKey, u64), Error> {
        self.sim.ensure_running()?;
        let (seg_id, pos_units, _) = self.sim.extract_item_units(id)?;
        self.routes.remove(&id);
        Ok((self.key(seg_id)?, pos_units))
    }

    /// Frame-boundary range extraction in `[start, end)` (inclusive of terminal outlet
    /// when `end == length`), ordered downstream-to-upstream, up to `limit` (`<= 64`) items.
    pub fn extract_items_in_range(
        &mut self,
        key: SegmentKey,
        start: f64,
        end: f64,
        limit: usize,
    ) -> Result<ExtractResult, Error> {
        self.sim.ensure_running()?;
        let config = self.config();
        let start_units = config.meters_to_units(start)?;
        let end_units = config.meters_to_units(end)?;
        let seg_id = self.id(key)?;
        let (raw, _) =
            self.sim
                .extract_range_units_tagged(seg_id, start_units, end_units, limit)?;
        for &(item, _, _) in &raw {
            self.routes.remove(&item);
        }
        let items: Vec<ExtractedItem> = raw
            .into_iter()
            .map(|(id, position_units, tag)| ExtractedItem {
                id,
                position: config.units_to_meters(position_units),
                position_units,
                tag,
            })
            .collect();
        let count = items.len();
        Ok(ExtractResult { items, count })
    }

    /// Exact integer-unit range extraction in `[start_units, end_units)` (inclusive of
    /// terminal outlet when `end_units == length_units`), ordered downstream-to-upstream.
    pub fn extract_items_in_range_units(
        &mut self,
        key: SegmentKey,
        start_units: u64,
        end_units: u64,
        limit: usize,
    ) -> Result<Vec<(ItemId, u64)>, Error> {
        self.sim.ensure_running()?;
        let seg_id = self.id(key)?;
        let (items, _) = self
            .sim
            .extract_range_units(seg_id, start_units, end_units, limit)?;
        for &(item, _) in &items {
            self.routes.remove(&item);
        }
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_review_extraction_after_disconnect_retires_merge_reservation() {
        let mut net = Network::new(Config::default()).unwrap();
        let source = SegmentKey(1);
        let target = SegmentKey(2);
        net.add_segment(
            SegmentSpec::new(source, 0.5),
            &[Seed {
                id: ItemId(1),
                position: 0.5,
            }],
        )
        .unwrap();
        let mut spec = SegmentSpec::new(target, 1.0);
        spec.entry = EntryPolicy::Merge;
        net.add_segment(spec, &[]).unwrap();
        net.connect(source, 0, target, 1).unwrap();
        // Seed the same reservation selected by prepare_center_holds, without
        // moving its outlet item across the link before the host can extract.
        let target_id = net.id(target).unwrap();
        net.sim.objects.get_mut(&target_id).unwrap().node_hold = Some((ItemId(1), 1));
        Network::restore(&net.snapshot().unwrap()).unwrap();
        net.disconnect(source, 0).unwrap();
        assert_eq!(
            net.extract_items(source, 0, 1).unwrap().ids,
            vec![ItemId(1)]
        );
        assert!(net.locate(ItemId(1)).is_err());
        let restored = Network::restore(&net.snapshot().unwrap())
            .expect("detached extraction must not retain a deleted reservation");
        assert_eq!(restored.stats(), net.stats());
        restored.validate().unwrap();
    }
}
