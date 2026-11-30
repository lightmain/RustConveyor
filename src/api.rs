//! Single-threaded, metric transport network. Coordinates are metres along
//! directed paths; the host owns geometry, types, inventories and rendering.
//! Edits occur between fixed ticks. Invalid caller input is rejected before
//! publication; an internal mutation failure stops the instance.
use super::{Object, SegmentGeometry, Simulator};
use crate::item_queue::{Index, ItemQueue, Journal};
pub use crate::ports::{EntryPolicy, ExitPolicy};
pub use crate::simulation::{Config, Stats};
pub use crate::{Error, ItemId};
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
            uniform_speed: true,
            uniform_spacing: true,
            snapshot_version: 2,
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
    /// O(items log items) initial import; caller input is fully preflighted.
    pub fn add_segment(&mut self, spec: SegmentSpec, seeds: &[Seed]) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let mut previous = spec.length;
        let mut gaps = Vec::with_capacity(seeds.len());
        for seed in seeds {
            if !seed.position.is_finite() || seed.position < 0.0 || seed.position > spec.length {
                return Err(Error::InsufficientSpace);
            }
            let gap = crate::distance::Distance::new(previous)
                .minus(crate::distance::Distance::new(seed.position));
            gaps.push(SeedGap {
                id: seed.id,
                distance: gap.main,
                correction: gap.correction,
            });
            previous = seed.position;
        }
        self.add_segment_gaps(spec, &gaps)
    }
    /// Precision-preserving bulk import for hosts with long weighted paths.
    pub fn add_segment_gaps(&mut self, spec: SegmentSpec, seeds: &[SeedGap]) -> Result<(), Error> {
        self.sim.ensure_running()?;
        if self.sim.keys.contains_key(&LogicalKey(spec.key.0 as u128)) {
            return Err(Error::DuplicateKey);
        }
        let config = self.config();
        if spec.key.0 == 0
            || spec.key.0 > self.sim.item_limit
            || !spec.length.is_finite()
            || spec.length < config.minimum
            || spec.length > (1u64 << 30) as f64
            || config.speed * config.dt >= spec.length
            || (spec.entry.is_merge() && spec.exit.is_split() && spec.length < 2.0)
            || ((spec.entry.is_merge() || spec.exit.is_split()) && config.minimum > 1.0)
            || (self.stats().items as u64)
                .checked_add(seeds.len() as u64)
                .is_none_or(|count| count > 1 << 53)
        {
            return Err(Error::InvalidConfig);
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut remaining = crate::distance::Distance::new(spec.length);
        for (ordinal, seed) in seeds.iter().enumerate() {
            if seed.id.0 == 0
                || seed.id.0 > self.sim.item_limit
                || !ids.insert(seed.id)
                || self.sim.index.locate(seed.id).is_ok()
            {
                return Err(Error::InvalidItem);
            }
            if !seed.distance.is_finite() || !seed.correction.is_finite() {
                return Err(Error::InsufficientSpace);
            }
            let gap = crate::distance::Distance {
                main: seed.distance,
                correction: seed.correction,
            };
            if !gap.value().is_finite()
                || gap
                    .cmp(crate::distance::Distance::new(if ordinal == 0 {
                        0.0
                    } else {
                        config.minimum
                    }))
                    .is_lt()
            {
                return Err(Error::InsufficientSpace);
            }
            remaining = remaining.minus(gap);
            if !remaining.value().is_finite()
                || remaining.cmp(crate::distance::Distance::default()).is_lt()
            {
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
        let mut queue = ItemQueue::new(config.minimum);
        for chunk in seeds.chunks(64) {
            let mut journal = Journal::new(staged.clone());
            for seed in chunk {
                queue.push_compensated(
                    seed.id,
                    crate::distance::Distance {
                        main: seed.distance,
                        correction: seed.correction,
                    },
                    &mut journal,
                )?;
            }
            queue.set_owner(id, &mut journal);
            journal.commit();
        }
        if queue.space_excess(spec.length, 0.0) < 0.0 {
            return Err(Error::InsufficientSpace);
        }
        let mut object = Object::ordinary(1, queue, LogicalKey(spec.key.0 as u128));
        object.geometry = SegmentGeometry::Metric {
            length: spec.length,
        };
        object.entry = spec.entry;
        object.exit = spec.exit;
        self.sim.index.absorb(staged);
        self.sim.objects.insert(id, object);
        self.sim.keys.insert(LogicalKey(spec.key.0 as u128), id);
        self.sim.scalars.last_segment = id.0;
        for seed in seeds {
            self.sim.scalars.last_item = self.sim.scalars.last_item.max(seed.id.0);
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
        let rank = if self.paths.contains(key) {
            Some(self.paths.boundary(key, at)?)
        } else {
            None
        };
        self.split_resolved(
            key,
            crate::distance::Distance::new(at),
            rank,
            upstream,
            downstream,
        )
    }
    fn split_resolved(
        &mut self,
        key: SegmentKey,
        at: crate::distance::Distance,
        rank: Option<usize>,
        upstream: SegmentKey,
        downstream: SegmentKey,
    ) -> Result<(), Error> {
        let keys = self.edit_keys(&[upstream, downstream])?;
        let edit = crate::topology::Edit::Cut {
            segment: self.id(key)?,
            at: at.value(),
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
        let (id, position) = self.sim.locate(item)?;
        Ok(Location {
            segment: self.key(id)?,
            position,
        })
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
    fn ordinals(
        &self,
        key: SegmentKey,
        start: f64,
        end: f64,
    ) -> Result<(SegmentId, usize, usize), Error> {
        let id = self.id(key)?;
        let object = self.sim.object(id)?;
        if !start.is_finite()
            || !end.is_finite()
            || start < 0.0
            || end < start
            || end > object.metric_length()
        {
            return Err(Error::InvalidConfig);
        }
        let mut reads = Journal::new(Index::default());
        let upper = if end == object.metric_length() {
            0
        } else {
            object
                .queue
                .boundary_ordinal(object.metric_length(), end, &mut reads)?
        };
        let lower = object
            .queue
            .boundary_ordinal(object.metric_length(), start, &mut reads)?;
        Ok((id, upper, lower))
    }
    /// `[start,end)`; the terminal outlet is included when end equals length.
    /// Internal-boundary equality belongs to the downstream interval.
    pub fn count(&self, key: SegmentKey, start: f64, end: f64) -> Result<usize, Error> {
        if start == end {
            self.ordinals(key, start, end)?;
            return Ok(0);
        }
        let (_, first, last) = self.ordinals(key, start, end)?;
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
        let (id, first, last) = self.ordinals(key, start, end)?;
        let object = self.sim.object(id)?;
        let required = if start == end { 0 } else { last - first };
        let items = object
            .queue
            .range_prefixes(first, first + required.min(limit))?
            .into_iter()
            .map(|(id, prefix)| Sample {
                id,
                position: object.metric_length() - prefix.value(),
            })
            .collect();
        Ok(SamplePage { items, required })
    }
    /// Sample consecutive nonempty ranges with shared exact ordinal boundaries.
    /// Each row retains its own limit; no rounded item position decides ownership.
    pub fn sample_adjacent_ranges(
        &self,
        key: SegmentKey,
        boundaries: &[f64],
        limit: usize,
    ) -> Result<Vec<SamplePage>, Error> {
        if boundaries.len() < 2 || boundaries.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(Error::InvalidConfig);
        }
        let (id, upper, mut last) =
            self.ordinals(key, boundaries[0], *boundaries.last().unwrap())?;
        let object = self.sim.object(id)?;
        let mut reads = Journal::new(Index::default());
        let lower = last;
        let mut windows = Vec::with_capacity(boundaries.len() - 1);
        for (row, &end) in boundaries[1..].iter().enumerate() {
            if !end.is_finite() {
                return Err(Error::InvalidConfig);
            }
            let first = if row == boundaries.len() - 2 {
                upper
            } else {
                object
                    .queue
                    .boundary_ordinal(object.metric_length(), end, &mut reads)?
            };
            windows.push((first, last));
            last = first;
        }
        // Every item in this interval belongs to a requested row. When each
        // row fits its own limit, walk the shared queue interval just once.
        // Truncated rows keep independent finite reads; never fetch their tail.
        let shared = if windows.iter().all(|&(first, last)| last - first <= limit) {
            Some(object.queue.range_prefixes(upper, lower)?)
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
                    .range_prefixes(first, first + required.min(limit))?,
            };
            let items = prefix_items
                .into_iter()
                .map(|(id, prefix)| Sample {
                    id,
                    position: object.metric_length() - prefix.value(),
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
            let metric = self.segment_spec(key)?.length;
            if (metric - self.paths.length(key)).abs() > 8.0 * f64::EPSILON * metric.max(1.0) {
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
