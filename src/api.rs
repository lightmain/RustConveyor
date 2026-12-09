//! Single-threaded, metric transport network. Coordinates are metres along
//! directed paths; the host owns geometry, types, inventories and rendering.
//! Edits occur between fixed ticks. Invalid caller input is rejected before
//! publication; an internal mutation failure stops the instance.
use super::{Object, SegmentGeometry, Simulator};
use crate::distance::Distance;
pub use crate::distance::{DEFAULT_UNITS_PER_METER, MAX_UNITS};
use crate::item_queue::{Index, ItemQueue, Journal};
pub use crate::ports::{
    EntryPolicy, ExitPolicy, MAX_FILTER_TAGS, RatioMode, SlotFilter, SmallTagSet, SplitRouting,
};
pub use crate::simulation::{Config, Stats};
pub use crate::{Error, ItemId, ItemTag};
use crate::{LogicalKey, SegmentId};

/// Stable host identity. No runtime handles escape this interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SegmentKey(pub u64);

#[derive(Clone, Copy, Debug)]
pub struct SegmentSpec {
    pub key: SegmentKey,
    pub length: f64,
    pub entry: EntryPolicy,
    pub exit: ExitPolicy,
}
impl SegmentSpec {
    pub fn new(key: SegmentKey, length: f64) -> Self {
        Self {
            key,
            length,
            entry: EntryPolicy::Single,
            exit: ExitPolicy::Single,
        }
    }
}

/// Imported items are ordered downstream to upstream; identity zero is invalid.
#[derive(Clone, Copy, Debug)]
pub struct Seed {
    pub id: ItemId,
    pub position: f64,
}
/// Downstream-first gaps: first gap is measured from the segment's outlet,
/// subsequent gaps from the preceding item. Low-order correction is retained.
#[derive(Clone, Copy, Debug)]
pub struct SeedGap {
    pub id: ItemId,
    pub distance: f64,
    pub correction: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Location {
    pub segment: SegmentKey,
    pub position: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub id: ItemId,
    pub position: f64,
    pub tag: ItemTag,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SamplePage {
    pub items: Vec<Sample>,
    /// Total matching items, including those beyond the requested limit.
    pub required: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Produced {
        segment: SegmentKey,
        slot: usize,
        item: ItemId,
    },
    Consumed {
        segment: SegmentKey,
        slot: usize,
        item: ItemId,
    },
    Transferred {
        source: SegmentKey,
        output: usize,
        target: SegmentKey,
        input: usize,
        item: ItemId,
    },
}
#[derive(Clone, Debug)]
pub struct Tick {
    pub stats: Stats,
    pub events: Vec<Event>,
    pub total_ns: u64,
    pub plan_ns: u64,
    pub motion_ns: u64,
    pub commit_ns: u64,
    pub visited_nodes: u64,
}
/// Owned successful fixed-frame result.
pub type Frame = Tick;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExchangeResult {
    pub ids: Vec<ItemId>,
    pub count: usize,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtractedItem {
    pub id: ItemId,
    pub position: f64,
    pub position_units: u64,
    pub tag: ItemTag,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ExtractResult {
    pub items: Vec<ExtractedItem>,
    pub count: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryRoute {
    pub segment: SegmentKey,
    pub input: usize,
}
#[derive(Clone, Copy)]
struct RememberedRoute {
    owner: SegmentId,
    input: usize,
}
#[derive(Clone, Copy, Debug)]
pub struct Capabilities {
    pub inputs: usize,
    pub outputs: usize,
    pub uniform_speed: bool,
    pub uniform_spacing: bool,
    pub snapshot_version: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct DeviceCommand {
    pub segment: SegmentKey,
    pub slot: usize,
    pub enabled: bool,
    pub quota: usize,
    pub producer: bool,
}

/// Owns the authoritative queues. `Network` is deliberately not Send/Sync.
pub struct Network {
    pub(super) sim: Simulator,
    paths: path::Paths,
    routes: std::collections::BTreeMap<ItemId, RememberedRoute>,
}

#[cfg(test)]
mod sequential_sample_tests {
    use super::*;

    #[test]
    fn finite_page_reads_only_intersecting_queue_blocks() {
        let mut network = Network::new(Config::default()).unwrap();
        let key = SegmentKey(1);
        let seeds: Vec<Seed> = (0..4096)
            .map(|rank| Seed {
                id: ItemId(rank + 1),
                position: 1024.0 - rank as f64 * 0.25,
            })
            .collect();
        network
            .add_segment(SegmentSpec::new(key, 1024.0), &seeds)
            .unwrap();
        let checkpoint = network.snapshot().unwrap();
        let before = crate::item_queue::read_work();
        let page = network.sample(key, 0.0, 1024.0, 1024).unwrap();
        let after = crate::item_queue::read_work();
        assert_eq!(page.required, 4096);
        assert_eq!(page.items.len(), 1024);
        for (rank, item) in page.items.iter().enumerate() {
            assert_eq!(item.id, seeds[rank].id);
            assert_eq!(item.position, seeds[rank].position);
        }
        assert!(
            after.nodes - before.nodes < 300,
            "nodes={}",
            after.nodes - before.nodes
        );
        assert!(
            after.blocks - before.blocks < 30,
            "blocks={}",
            after.blocks - before.blocks
        );
        assert!(
            after.items - before.items < 1500,
            "items={}",
            after.items - before.items
        );
        assert_eq!(network.snapshot().unwrap(), checkpoint);
    }
}
impl Network {
    pub fn new(config: Config) -> Result<Self, Error> {
        Ok(Self {
            sim: Simulator::new(config)?,
            paths: path::Paths::default(),
            routes: std::collections::BTreeMap::new(),
        })
    }
    pub fn capabilities() -> Capabilities {
        Capabilities {
            inputs: 3,
            outputs: 3,
            uniform_speed: false,
            uniform_spacing: true,
            snapshot_version: 3,
        }
    }
    pub fn config(&self) -> Config {
        self.sim.config()
    }
    pub fn stats(&self) -> Stats {
        self.sim.stats()
    }
    pub fn failure(&self) -> Option<&Error> {
        self.sim.failure()
    }
    /// Rebase a fresh import to the host's fixed clock and retired identities.
    /// Only an empty, unticked instance accepts this operation.
    pub fn initialize_clock(&mut self, frame: u64, last_identity: u64) -> Result<(), Error> {
        self.sim.ensure_running()?;
        if self.stats().frame != 0
            || self.stats().objects != 0
            || last_identity > self.sim.item_limit
        {
            return Err(Error::InvalidConfig);
        }
        self.sim.scalars.stats.frame = frame;
        self.sim.scalars.last_item = last_identity;
        Ok(())
    }
    pub fn last_identity(&self) -> u64 {
        self.sim.scalars.last_item
    }
    /// Explicit O(segments) layout inspection, never implied by sampling.
    pub fn segments(&self) -> Vec<(SegmentKey, f64)> {
        self.segment_specs()
            .iter()
            .map(|spec| (spec.key, spec.length))
            .collect()
    }
    /// Complete endpoint policies, sorted by stable key. Explicit O(S log S).
    pub fn segment_specs(&self) -> Vec<SegmentSpec> {
        let mut specs: Vec<_> = self
            .sim
            .objects
            .values()
            .map(|object| SegmentSpec {
                key: SegmentKey(object.key.0 as u64),
                length: object.metric_length(),
                entry: object.entry,
                exit: object.exit,
            })
            .collect();
        specs.sort_by_key(|spec| spec.key);
        specs
    }
    pub fn segment_spec(&self, key: SegmentKey) -> Result<SegmentSpec, Error> {
        let object = self.sim.object(self.id(key)?)?;
        Ok(SegmentSpec {
            key,
            length: object.metric_length(),
            entry: object.entry,
            exit: object.exit,
        })
    }
    /// Includes disabled configured endpoints so hosts can detect rogue devices.
    /// Deterministic (key, producer, slot) order; false (consumers) comes first.
    pub fn active_devices(&self) -> Vec<DeviceCommand> {
        let mut devices = Vec::new();
        for object in self.sim.objects.values() {
            let segment = SegmentKey(object.key.0 as u64);
            for (slot, input) in object.inputs.iter().enumerate().take(object.input_count()) {
                if let crate::ports::Input::Producer { enabled, quota } = *input {
                    devices.push(DeviceCommand {
                        segment,
                        slot,
                        enabled,
                        quota,
                        producer: true,
                    });
                }
            }
            for slot in 0..object.output_count() {
                if let Ok(crate::ports::Output::Consumer { enabled, quota }) =
                    object.output_at(slot)
                {
                    devices.push(DeviceCommand {
                        segment,
                        slot,
                        enabled,
                        quota,
                        producer: false,
                    });
                }
            }
        }
        devices.sort_by_key(|device| (device.segment, device.producer, device.slot));
        devices
    }
    pub fn links(&self) -> Vec<(SegmentKey, usize, SegmentKey, usize)> {
        let mut links = Vec::new();
        for object in self.sim.objects.values() {
            for slot in 0..object.output_count() {
                if let Ok(crate::ports::Output::Downstream { segment, input }) =
                    object.output_at(slot)
                {
                    links.push((
                        SegmentKey(object.key.0 as u64),
                        slot,
                        SegmentKey(self.sim.objects[&segment].key.0 as u64),
                        input,
                    ));
                }
            }
        }
        links.sort();
        links
    }
    /// Read the bound preserved by native snapshots.
    pub fn identity_limit(&self) -> u64 {
        self.sim.item_limit
    }
    /// Restrict future and imported identities for a foreign-language boundary.
    pub fn set_identity_limit(&mut self, maximum: u64) -> Result<(), Error> {
        self.sim.ensure_running()?;
        if maximum == 0
            || self.sim.scalars.last_item > maximum
            || self.paths.maximum_id() > maximum
            || self.sim.keys.keys().any(|key| key.0 > maximum as u128)
        {
            return Err(Error::InvalidItem);
        }
        self.sim.item_limit = maximum;
        Ok(())
    }
    fn id(&self, key: SegmentKey) -> Result<SegmentId, Error> {
        self.sim
            .keys
            .get(&LogicalKey(key.0 as u128))
            .copied()
            .ok_or(Error::InvalidSegment)
    }
    fn key(&self, id: SegmentId) -> Result<SegmentKey, Error> {
        Ok(SegmentKey(self.sim.object(id)?.key.0 as u64))
    }
    fn add_statistics(&mut self, id: SegmentId) -> Result<(), Error> {
        let object = self.sim.object(id)?;
        let (items, blocks, height, length) = (
            object.queue.len(),
            object.queue.blocks(),
            object.queue.height(),
            object.length(),
        );
        let stats = &mut self.sim.scalars.stats;
        stats.items += items;
        stats.storage_blocks += blocks;
        stats.objects += 1;
        stats.segments += 1;
        stats.blocks += u64::from(length);
        stats.height = stats.height.max(height);
        *self.sim.heights.entry(height).or_default() += 1;
        Ok(())
    }
    /// Exact fixed-point length in caller-configured integer units.
    pub fn segment_length_units(&self, key: SegmentKey) -> Result<u64, Error> {
        Ok(self.sim.object(self.id(key)?)?.length_units())
    }
    pub(super) fn quantize_seed_gaps(
        &self,
        seeds: &[SeedGap],
    ) -> Result<Vec<(ItemId, u64)>, Error> {
        let config = self.config();
        let mut gaps = Vec::with_capacity(seeds.len());
        for seed in seeds {
            if !seed.distance.is_finite() || !seed.correction.is_finite() {
                return Err(Error::InsufficientSpace);
            }
            let total = seed.distance + seed.correction;
            let units = config
                .meters_to_units(total)
                .map_err(|_| Error::InsufficientSpace)?;
            gaps.push((seed.id, units));
        }
        Ok(gaps)
    }
    /// O(items log items) initial import; caller input is fully preflighted.
    pub fn add_segment(&mut self, spec: SegmentSpec, seeds: &[Seed]) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let config = self.config();
        let length_units = config.meters_to_units(spec.length)?;
        let mut seed_units = Vec::with_capacity(seeds.len());
        for seed in seeds {
            let pos = config
                .meters_to_units(seed.position)
                .map_err(|_| Error::InsufficientSpace)?;
            if pos > length_units {
                return Err(Error::InsufficientSpace);
            }
            seed_units.push((seed.id, pos));
        }
        self.add_segment_units(spec.key, length_units, spec.entry, spec.exit, &seed_units)
    }
    /// Exact integer-unit segment import with downstream-to-upstream positions.
    pub fn add_segment_units(
        &mut self,
        key: SegmentKey,
        length_units: u64,
        entry: EntryPolicy,
        exit: ExitPolicy,
        seeds: &[(ItemId, u64)],
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let mut previous = length_units;
        let mut gaps = Vec::with_capacity(seeds.len());
        for &(id, pos) in seeds {
            if pos > previous {
                return Err(Error::InsufficientSpace);
            }
            gaps.push((id, previous - pos));
            previous = pos;
        }
        self.add_segment_gap_units(key, length_units, entry, exit, &gaps)
    }
    /// Precision-preserving bulk import for hosts with long weighted paths.
    pub fn add_segment_gaps(&mut self, spec: SegmentSpec, seeds: &[SeedGap]) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let config = self.config();
        let length_units = config.meters_to_units(spec.length)?;
        let gaps = self.quantize_seed_gaps(seeds)?;
        self.add_segment_gap_units(spec.key, length_units, spec.entry, spec.exit, &gaps)
    }
    /// Exact integer-unit gap import (downstream-first gaps from outlet).
    pub fn add_segment_gap_units(
        &mut self,
        key: SegmentKey,
        length_units: u64,
        entry: EntryPolicy,
        exit: ExitPolicy,
        seeds: &[(ItemId, u64)],
    ) -> Result<(), Error> {
        let tagged: Vec<_> = seeds
            .iter()
            .map(|&(id, gap)| (id, gap, ItemTag::DEFAULT))
            .collect();
        self.add_segment_gap_units_tagged(key, length_units, entry, exit, &tagged)
    }
    /// Exact integer-unit segment import with downstream-to-upstream tagged positions.
    pub fn add_segment_units_tagged(
        &mut self,
        key: SegmentKey,
        length_units: u64,
        entry: EntryPolicy,
        exit: ExitPolicy,
        seeds: &[(ItemId, u64, ItemTag)],
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let mut previous = length_units;
        let mut gaps = Vec::with_capacity(seeds.len());
        for &(id, pos, tag) in seeds {
            if pos > previous {
                return Err(Error::InsufficientSpace);
            }
            gaps.push((id, previous - pos, tag));
            previous = pos;
        }
        self.add_segment_gap_units_tagged(key, length_units, entry, exit, &gaps)
    }
    /// Exact integer-unit tagged gap import (downstream-first gaps from outlet).
    pub fn add_segment_gap_units_tagged(
        &mut self,
        key: SegmentKey,
        length_units: u64,
        entry: EntryPolicy,
        exit: ExitPolicy,
        seeds: &[(ItemId, u64, ItemTag)],
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        if self.sim.keys.contains_key(&LogicalKey(key.0 as u128)) {
            return Err(Error::DuplicateKey);
        }
        let config = self.config();
        if key.0 == 0
            || key.0 > self.sim.item_limit
            || length_units == 0
            || length_units > MAX_UNITS
            || length_units < config.minimum
            || length_units.div_ceil(config.units_per_meter) > (1u64 << 30)
            || config.step >= length_units
            || (entry.is_merge() && exit.is_split() && length_units < 2 * config.units_per_meter)
            || ((entry.is_merge() || exit.is_split()) && config.minimum > config.units_per_meter)
            || (self.stats().items as u64)
                .checked_add(seeds.len() as u64)
                .is_none_or(|count| count > 1 << 53)
        {
            return Err(Error::InvalidConfig);
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut remaining = length_units as i128;
        for (ordinal, &(item_id, gap_units, _)) in seeds.iter().enumerate() {
            if item_id.0 == 0
                || item_id.0 > self.sim.item_limit
                || !ids.insert(item_id)
                || self.sim.index.locate(item_id).is_ok()
            {
                return Err(Error::InvalidItem);
            }
            if gap_units > MAX_UNITS || (ordinal > 0 && gap_units < config.minimum) {
                return Err(Error::InsufficientSpace);
            }
            remaining -= gap_units as i128;
            if remaining < 0 {
                return Err(Error::InsufficientSpace);
            }
        }
        let id = SegmentId(
            self.sim
                .scalars
                .last_segment
                .checked_add(1)
                .ok_or(Error::IdExhausted)?,
        );
        let staged = Index::default();
        let mut queue = ItemQueue::with_minimum(config.minimum_distance());
        for chunk in seeds.chunks(64) {
            let mut journal = Journal::new(staged.clone());
            for &(item_id, gap_units, tag) in chunk {
                queue.push_compensated_tagged(
                    item_id,
                    Distance::from_units(gap_units as i64),
                    tag,
                    &mut journal,
                )?;
            }
            queue.set_owner(id, &mut journal);
            journal.commit();
        }
        let length_dist = Distance::from_units(length_units as i64);
        if queue.space_excess(length_dist, Distance::ZERO) < 0 {
            return Err(Error::InsufficientSpace);
        }
        let mut object = Object::ordinary(
            1,
            queue,
            LogicalKey(key.0 as u128),
            config.units_per_meter,
            config.step,
        );
        object.geometry = SegmentGeometry::Metric {
            length: length_dist.units(),
        };
        object.entry = entry;
        object.exit = exit;
        self.sim.index.absorb(staged);
        self.sim.objects.insert(id, object);
        self.sim.keys.insert(LogicalKey(key.0 as u128), id);
        self.sim.scalars.last_segment = id.0;
        for &(item_id, _, _) in seeds {
            self.sim.scalars.last_item = self.sim.scalars.last_item.max(item_id.0);
        }
        self.sim.scalars.stats.initial += seeds.len() as u64;
        self.sim.planning_cache.get_mut().invalidate();
        self.add_statistics(id)
    }
    pub fn connect(
        &mut self,
        source: SegmentKey,
        output: usize,
        target: SegmentKey,
        input: usize,
    ) -> Result<(), Error> {
        self.sim
            .link_ports(self.id(source)?, output, self.id(target)?, input)
    }
    pub fn disconnect(&mut self, source: SegmentKey, slot: usize) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let source = self.id(source)?;
        let output = self.sim.object(source)?.output_at(slot)?;
        if let crate::ports::Output::Downstream { segment, input } = output {
            self.detach_input(segment, input)?;
        }
        self.sim
            .objects
            .get_mut(&source)
            .unwrap()
            .write_output(slot, crate::ports::Output::Free);
        self.sim.planning_cache.get_mut().invalidate();
        Ok(())
    }
    fn detach_input(&mut self, segment: SegmentId, slot: usize) -> Result<(), Error> {
        let object = self.sim.objects.get_mut(&segment).ok_or(Error::Invariant)?;
        object.inputs[slot] = crate::ports::Input::Free;
        if object.node_hold.is_some_and(|(_, input)| input == slot) {
            object.node_hold = None;
        }
        Ok(())
    }
    fn edit_keys(&self, keys: &[SegmentKey]) -> Result<Vec<LogicalKey>, Error> {
        self.sim.ensure_running()?;
        let mut seen = std::collections::BTreeSet::new();
        for key in keys {
            if key.0 == 0 || key.0 > self.sim.item_limit {
                return Err(Error::InvalidConfig);
            }
            if !seen.insert(*key) || self.id(*key).is_ok() {
                return Err(Error::DuplicateKey);
            }
        }
        Ok(keys.iter().map(|key| LogicalKey(key.0 as u128)).collect())
    }
    /// Retire the original key and create two disconnected metric segments.
    /// Boundary equality belongs to `downstream`; no time is advanced.
    pub fn split(
        &mut self,
        key: SegmentKey,
        at: f64,
        upstream: SegmentKey,
        downstream: SegmentKey,
    ) -> Result<(), Error> {
        let cut = self
            .config()
            .meters_to_units(at)
            .map_err(|_| Error::InvalidCut)?;
        self.split_units(key, cut, upstream, downstream)
    }
    /// Exact integer-unit split along a segment or weighted piece boundary.
    pub fn split_units(
        &mut self,
        key: SegmentKey,
        at_units: u64,
        upstream: SegmentKey,
        downstream: SegmentKey,
    ) -> Result<(), Error> {
        let cut = Distance::from_u64(at_units).map_err(|_| Error::InvalidCut)?;
        let rank = if self.paths.contains(key) {
            Some(self.paths.boundary(key, cut)?)
        } else {
            None
        };
        self.split_resolved(key, cut, rank, upstream, downstream)
    }
    fn split_resolved(
        &mut self,
        key: SegmentKey,
        at: Distance,
        rank: Option<usize>,
        upstream: SegmentKey,
        downstream: SegmentKey,
    ) -> Result<(), Error> {
        let keys = self.edit_keys(&[upstream, downstream])?;
        let edit = crate::topology::Edit::Cut {
            segment: self.id(key)?,
            at: self.config().distance_to_meters(at),
        };
        self.sim.run_transaction_at_cut(
            (Some(edit), Some(super::MetricBoundary::Cut(at))),
            None,
            &keys,
            None,
            false,
            None,
        )?;
        if let Some(rank) = rank {
            self.paths.split_rank(key, rank, upstream, downstream);
        }
        Ok(())
    }
    /// Join two detached ordinary boundaries, retiring both original keys.
    pub fn join(
        &mut self,
        upstream: SegmentKey,
        downstream: SegmentKey,
        joined: SegmentKey,
    ) -> Result<(), Error> {
        let keys = self.edit_keys(&[joined])?;
        let weighted = self.paths.contains(upstream);
        if weighted != self.paths.contains(downstream) {
            return Err(Error::UnsupportedObject);
        }
        let edit = crate::topology::Edit::Connect {
            upstream: self.id(upstream)?,
            downstream: self.id(downstream)?,
        };
        let boundary = if weighted {
            Some(super::MetricBoundary::Join {
                upstream: self.paths.length_compensated(upstream),
                downstream: self.paths.length_compensated(downstream),
            })
        } else {
            None
        };
        self.sim
            .run_transaction_at_cut((Some(edit), boundary), None, &keys, None, false, None)?;
        if weighted {
            self.paths.join(upstream, downstream, joined);
        }
        Ok(())
    }
    pub fn set_producer(
        &mut self,
        key: SegmentKey,
        slot: usize,
        enabled: bool,
        quota: usize,
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let id = self.id(key)?;
        let value = crate::ports::Input::Producer { enabled, quota };
        if slot < self.sim.object(id)?.input_count() && self.sim.object(id)?.inputs[slot] == value {
            return Ok(());
        }
        self.sim.set_input(id, slot, value)
    }
    pub fn set_consumer(
        &mut self,
        key: SegmentKey,
        slot: usize,
        enabled: bool,
        quota: usize,
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let id = self.id(key)?;
        let value = crate::ports::Output::Consumer { enabled, quota };
        if self.sim.object(id)?.output_at(slot)? == value {
            return Ok(());
        }
        self.sim.set_port_output(id, slot, value)
    }
    pub fn set_merge_priorities(&mut self, key: SegmentKey, levels: &[u32]) -> Result<(), Error> {
        self.sim.set_merge_priorities(self.id(key)?, levels)
    }
    /// Configure producer enabled state, per-tick quota, and emitted [`ItemTag`].
    pub fn set_producer_with_tag(
        &mut self,
        key: SegmentKey,
        slot: usize,
        enabled: bool,
        quota: usize,
        tag: ItemTag,
    ) -> Result<(), Error> {
        self.set_producer(key, slot, enabled, quota)?;
        let id = self.id(key)?;
        self.sim.set_producer_tag(id, slot, tag)
    }
    /// Read the [`ItemTag`] currently configured on a producer input slot.
    pub fn producer_tag(&self, key: SegmentKey, slot: usize) -> Result<ItemTag, Error> {
        self.sim.producer_tag(self.id(key)?, slot)
    }
    /// Configure declarative split routing (`RoundRobin`, `Priority`, `Filter`, or `Ratio`)
    /// on a `Split` / `Split3` segment between ticks.
    pub fn set_split_routing(
        &mut self,
        key: SegmentKey,
        routing: SplitRouting,
    ) -> Result<(), Error> {
        self.sim.set_split_routing(self.id(key)?, routing)
    }
    /// Read the current [`SplitRouting`] rule for a segment.
    pub fn split_routing(&self, key: SegmentKey) -> Result<SplitRouting, Error> {
        self.sim.split_routing(self.id(key)?)
    }
    /// Read the [`ItemTag`] of an active item in O(log B).
    pub fn item_tag(&self, item: ItemId) -> Result<ItemTag, Error> {
        self.sim.item_tag(item)
    }
    /// Set a segment's per-tick travel step in caller-configured integer units.
    /// Rejects atomically if `step_units > config.minimum` or `step_units >= segment_length_units`.
    pub fn set_segment_step_units(
        &mut self,
        key: SegmentKey,
        step_units: u64,
    ) -> Result<(), Error> {
        let id = self.id(key)?;
        self.sim.set_segment_step_units(id, step_units)
    }
    /// Read a segment's per-tick travel step in integer units.
    pub fn segment_step_units(&self, key: SegmentKey) -> Result<u64, Error> {
        self.sim.segment_step_units(self.id(key)?)
    }
    /// Set a segment's per-tick travel step in logical meters (quantized to integer units).
    pub fn set_segment_step_meters(
        &mut self,
        key: SegmentKey,
        step_meters: f64,
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let step_units = self.config().meters_to_units(step_meters)?;
        if step_meters > 0.0 && step_units == 0 {
            return Err(Error::InvalidConfig);
        }
        self.set_segment_step_units(key, step_units)
    }
    /// Read a segment's per-tick travel step in logical meters.
    pub fn segment_step_meters(&self, key: SegmentKey) -> Result<f64, Error> {
        Ok(self.config().units_to_meters(self.segment_step_units(key)?))
    }
    /// Set a segment's speed (`speed` m/s at fixed tick duration `dt` s).
    pub fn set_segment_speed(&mut self, key: SegmentKey, speed: f64, dt: f64) -> Result<(), Error> {
        self.sim.ensure_running()?;
        if !speed.is_finite() || speed < 0.0 || !dt.is_finite() || dt <= 0.0 {
            return Err(Error::InvalidConfig);
        }
        let step_meters = speed * dt;
        if !step_meters.is_finite() {
            return Err(Error::InvalidConfig);
        }
        let step_units = self.config().meters_to_units(step_meters)?;
        if speed > 0.0 && step_units == 0 {
            return Err(Error::InvalidConfig);
        }
        self.set_segment_step_units(key, step_units)
    }
    /// Atomic preflight of a device command batch. Repeated commands for one
    /// port are rejected; commands never silently detach a transport link.
    pub fn configure_devices(&mut self, commands: &[DeviceCommand]) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let mut ports = std::collections::BTreeSet::new();
        for command in commands {
            if !ports.insert((command.segment, command.producer, command.slot))
                || command.quota == 0
                || command.quota > 64
            {
                return Err(Error::InvalidConfig);
            }
            let object = self.sim.object(self.id(command.segment)?)?;
            if command.producer {
                if command.slot >= object.input_count() {
                    return Err(Error::UnsupportedObject);
                }
                if object.inputs[command.slot].source().is_some() {
                    return Err(Error::OccupiedEndpoint);
                }
            } else if matches!(
                object.output_at(command.slot)?,
                crate::ports::Output::Downstream { .. }
            ) {
                return Err(Error::OccupiedEndpoint);
            }
        }
        for command in commands {
            if command.producer {
                self.set_producer(
                    command.segment,
                    command.slot,
                    command.enabled,
                    command.quota,
                )?;
            } else {
                self.set_consumer(
                    command.segment,
                    command.slot,
                    command.enabled,
                    command.quota,
                )?;
            }
        }
        Ok(())
    }
    pub fn tick(&mut self) -> Result<Tick, Error> {
        let frame = self.sim.step(None, None)?;
        let mut events = Vec::with_capacity(frame.exchanges.len() + frame.transfers.len());
        for transfer in &frame.transfers {
            let target = self.key(transfer.target)?;
            self.routes.insert(
                transfer.item,
                RememberedRoute {
                    owner: transfer.target,
                    input: transfer.input,
                },
            );
            events.push(Event::Transferred {
                source: self.key(transfer.source)?,
                output: transfer.output,
                target,
                input: transfer.input,
                item: transfer.item,
            });
        }
        for exchange in &frame.exchanges {
            let segment = self.key(exchange.segment)?;
            if exchange.produced {
                self.routes.insert(
                    exchange.item,
                    RememberedRoute {
                        owner: exchange.segment,
                        input: exchange.slot,
                    },
                );
            } else {
                self.routes.remove(&exchange.item);
            }
            events.push(if exchange.produced {
                Event::Produced {
                    segment,
                    slot: exchange.slot,
                    item: exchange.item,
                }
            } else {
                Event::Consumed {
                    segment,
                    slot: exchange.slot,
                    item: exchange.item,
                }
            });
        }
        Ok(Tick {
            stats: frame.stats,
            events,
            total_ns: frame.frame_total_ns,
            plan_ns: frame.boundary_plan_ns,
            motion_ns: frame.motion_ns,
            commit_ns: frame.boundary_commit_ns,
            visited_nodes: frame.work.visited_nodes,
        })
    }
    pub fn locate(&self, item: ItemId) -> Result<Location, Error> {
        let (segment, units) = self.locate_units(item)?;
        Ok(Location {
            segment,
            position: self.config().units_to_meters(units),
        })
    }
    /// Exact integer-unit item location along its owning segment.
    pub fn locate_units(&self, item: ItemId) -> Result<(SegmentKey, u64), Error> {
        let (id, units) = self.sim.locate_units(item)?;
        Ok((self.key(id)?, units))
    }
    /// Known only after an insertion/transfer into the current logical key.
    /// Imports and retired entry boundaries never infer an incoming direction.
    pub fn entry_route(&self, item: ItemId) -> Result<Option<EntryRoute>, Error> {
        let (owner, _) = self.sim.locate(item)?;
        Ok(self
            .routes
            .get(&item)
            .filter(|route| route.owner == owner)
            .map(|route| EntryRoute {
                segment: self.key(owner).expect("located owner"),
                input: route.input,
            }))
    }
    fn ordinals_units(
        &self,
        key: SegmentKey,
        start: Distance,
        end: Distance,
    ) -> Result<(SegmentId, usize, usize), Error> {
        let id = self.id(key)?;
        let object = self.sim.object(id)?;
        let length = object.length_distance();
        if start.units() < 0 || end.units() < start.units() || end.units() > length.units() {
            return Err(Error::InvalidConfig);
        }
        let mut reads = Journal::new(Index::default());
        let upper = if end == length {
            0
        } else {
            object
                .queue
                .boundary_ordinal_compensated(length, end, &mut reads)?
        };
        let lower = object
            .queue
            .boundary_ordinal_compensated(length, start, &mut reads)?;
        Ok((id, upper, lower))
    }
    /// `[start,end)`; the terminal outlet is included when end equals length.
    /// Internal-boundary equality belongs to the downstream interval.
    pub fn count(&self, key: SegmentKey, start: f64, end: f64) -> Result<usize, Error> {
        let config = self.config();
        let start_d = config.meters_to_distance(start)?;
        let end_d = config.meters_to_distance(end)?;
        let (_, first, last) = self.ordinals_units(key, start_d, end_d)?;
        if start_d == end_d {
            return Ok(0);
        }
        Ok(last - first)
    }
    /// Downstream-to-upstream page; visit only intersecting queue subtrees.
    pub fn sample(
        &self,
        key: SegmentKey,
        start: f64,
        end: f64,
        limit: usize,
    ) -> Result<SamplePage, Error> {
        let config = self.config();
        let start_u = config.meters_to_units(start)?;
        let end_u = config.meters_to_units(end)?;
        let (unit_items, required) = self.sample_units_tagged(key, start_u, end_u, limit)?;
        let items = unit_items
            .into_iter()
            .map(|(id, pos_u, tag)| Sample {
                id,
                position: config.units_to_meters(pos_u),
                tag,
            })
            .collect();
        Ok(SamplePage { items, required })
    }
    /// Exact integer-unit downstream-to-upstream range sample.
    pub fn sample_units(
        &self,
        key: SegmentKey,
        start_units: u64,
        end_units: u64,
        limit: usize,
    ) -> Result<(Vec<(ItemId, u64)>, usize), Error> {
        let (items, required) = self.sample_units_tagged(key, start_units, end_units, limit)?;
        Ok((
            items.into_iter().map(|(id, pos, _)| (id, pos)).collect(),
            required,
        ))
    }
    /// Exact integer-unit downstream-to-upstream range sample including [`ItemTag`].
    #[allow(clippy::type_complexity)]
    pub fn sample_units_tagged(
        &self,
        key: SegmentKey,
        start_units: u64,
        end_units: u64,
        limit: usize,
    ) -> Result<(Vec<(ItemId, u64, ItemTag)>, usize), Error> {
        let start_d = Distance::from_u64(start_units)?;
        let end_d = Distance::from_u64(end_units)?;
        let (id, first, last) = self.ordinals_units(key, start_d, end_d)?;
        let object = self.sim.object(id)?;
        let length = object.length_distance();
        let required = if start_d == end_d { 0 } else { last - first };
        let items = object
            .queue
            .range_prefixes_tagged(first, first + required.min(limit))?
            .into_iter()
            .map(|(id, prefix, tag)| (id, length.minus(prefix).units() as u64, tag))
            .collect();
        Ok((items, required))
    }
    /// Sample consecutive nonempty ranges with shared exact ordinal boundaries.
    /// Each row retains its own limit; no rounded item position decides ownership.
    pub fn sample_adjacent_ranges(
        &self,
        key: SegmentKey,
        boundaries: &[f64],
        limit: usize,
    ) -> Result<Vec<SamplePage>, Error> {
        let config = self.config();
        if boundaries.len() < 2 || boundaries.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(Error::InvalidConfig);
        }
        let mut unit_bounds = Vec::with_capacity(boundaries.len());
        for &b in boundaries {
            unit_bounds.push(config.meters_to_distance(b)?);
        }
        if unit_bounds.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(Error::InvalidConfig);
        }
        let (id, upper, mut last) =
            self.ordinals_units(key, unit_bounds[0], *unit_bounds.last().unwrap())?;
        let object = self.sim.object(id)?;
        let length = object.length_distance();
        let mut reads = Journal::new(Index::default());
        let lower = last;
        let mut windows = Vec::with_capacity(unit_bounds.len() - 1);
        for (row, &end) in unit_bounds[1..].iter().enumerate() {
            let first = if row == unit_bounds.len() - 2 {
                upper
            } else {
                object
                    .queue
                    .boundary_ordinal_compensated(length, end, &mut reads)?
            };
            windows.push((first, last));
            last = first;
        }
        // Every item in this interval belongs to a requested row. When each
        // row fits its own limit, walk the shared queue interval just once.
        // Truncated rows keep independent finite reads; never fetch their tail.
        let shared = if windows.iter().all(|&(first, last)| last - first <= limit) {
            Some(object.queue.range_prefixes_tagged(upper, lower)?)
        } else {
            None
        };
        let mut pages = Vec::with_capacity(windows.len());
        for (first, last) in windows {
            let required = last - first;
            let prefix_items = match &shared {
                Some(items) => items[first - upper..last - upper].to_vec(),
                None => object
                    .queue
                    .range_prefixes_tagged(first, first + required.min(limit))?,
            };
            let items = prefix_items
                .into_iter()
                .map(|(id, prefix, tag)| Sample {
                    id,
                    position: config.distance_to_meters(length.minus(prefix)),
                    tag,
                })
                .collect();
            pages.push(SamplePage { items, required });
        }
        Ok(pages)
    }
    /// Delete only this segment and return the removed identities.
    pub fn remove_segment(&mut self, key: SegmentKey) -> Result<Vec<ItemId>, Error> {
        self.sim.ensure_running()?;
        let id = self.id(key)?;
        let object = self.sim.object(id)?;
        let inputs = object.inputs;
        let outputs: Vec<_> = (0..object.output_count())
            .map(|slot| object.output_at(slot))
            .collect::<Result<_, _>>()?;
        let (items, blocks, height, length) = (
            object.queue.len(),
            object.queue.blocks(),
            object.queue.height(),
            object.length(),
        );
        for input in inputs {
            if let Some((source, slot)) = input.source() {
                self.sim
                    .objects
                    .get_mut(&source)
                    .unwrap()
                    .write_output(slot, crate::ports::Output::Free);
            }
        }
        for output in outputs {
            if let crate::ports::Output::Downstream { segment, input } = output {
                self.detach_input(segment, input)?;
            }
        }
        let mut removed = Vec::new();
        let mut object = self.sim.objects.remove(&id).unwrap();
        let mut journal = Journal::new(self.sim.index.clone());
        object
            .queue
            .clear_with(&mut journal, |item| removed.push(item));
        journal.commit();
        for item in &removed {
            self.routes.remove(item);
        }
        self.sim.keys.remove(&LogicalKey(key.0 as u128));
        self.paths.remove(key);
        let stats = &mut self.sim.scalars.stats;
        stats.removed += removed.len() as u64;
        stats.items -= items;
        stats.storage_blocks -= blocks;
        stats.objects -= 1;
        stats.segments -= 1;
        stats.blocks -= u64::from(length);
        let count = self.sim.heights.get_mut(&height).ok_or(Error::Invariant)?;
        *count -= 1;
        if *count == 0 {
            self.sim.heights.remove(&height);
        }
        stats.height = self.sim.heights.last_key_value().map_or(0, |(&h, _)| h);
        self.sim.planning_cache.get_mut().invalidate();
        Ok(removed)
    }
    pub fn validate(&self) -> Result<(), Error> {
        self.sim.validate()?;
        self.paths.validate()?;
        for (key, _) in self.paths.records() {
            let segment_length = self.sim.object(self.id(key)?)?.length_distance();
            if segment_length != self.paths.length_compensated(key) {
                return Err(Error::Invariant);
            }
        }
        for &item in self.routes.keys() {
            self.sim.locate(item)?;
        }
        Ok(())
    }
}

#[path = "api_path.rs"]
mod path;
pub use path::{PathChange, PieceId, PieceLocation, PieceSpec};

#[path = "api_exchange.rs"]
mod exchange;

#[path = "api_snapshot.rs"]
mod snapshot;
