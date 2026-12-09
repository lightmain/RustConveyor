//! Versioned little-endian logical checkpoints. No pointers or engine data.
//!
//! - `RCNV v3` (native): exact fixed-point integer units (`units_per_meter`,
//!   `step`, `minimum`, segment/piece lengths, and item gaps).
//! - `RCNV v1` / `v2` (legacy read-only compatibility): quantized into
//!   fixed-point units via [`Config::from_metric`].
use super::*;
use crate::distance::Distance;
use crate::ports::{Input, Output};

const MAGIC_V1: &[u8; 8] = b"RCNV\x01\0\0\0";
const MAGIC_V2: &[u8; 8] = b"RCNV\x02\0\0\0";
const MAGIC_V3: &[u8; 8] = b"RCNV\x03\0\0\0";

struct Writer(Vec<u8>);
impl Writer {
    fn u64(&mut self, value: u64) {
        self.0.extend(value.to_le_bytes());
    }
    fn port(&mut self, kind: u64, key: u64, slot: u64) {
        self.u64(kind);
        self.u64(key);
        self.u64(slot);
    }
}
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl Reader<'_> {
    fn u64(&mut self) -> Result<u64, Error> {
        let end = self.at.checked_add(8).ok_or(Error::InvalidConfig)?;
        let chunk = self.bytes.get(self.at..end).ok_or(Error::InvalidConfig)?;
        self.at = end;
        Ok(u64::from_le_bytes(
            chunk.try_into().map_err(|_| Error::InvalidConfig)?,
        ))
    }
    fn f64(&mut self) -> Result<f64, Error> {
        let value = f64::from_bits(self.u64()?);
        if !value.is_finite() {
            return Err(Error::InvalidConfig);
        }
        Ok(value)
    }
    fn size(&mut self) -> Result<usize, Error> {
        usize::try_from(self.u64()?).map_err(|_| Error::InvalidConfig)
    }
    fn port(&mut self) -> Result<(u64, u64, usize), Error> {
        Ok((self.u64()?, self.u64()?, self.size()?))
    }
    fn bounded_count(&mut self, record_bytes: usize) -> Result<usize, Error> {
        let count = self.size()?;
        if count > (self.bytes.len() - self.at) / record_bytes {
            return Err(Error::InvalidConfig);
        }
        Ok(count)
    }
}
struct Record {
    key: SegmentKey,
    inputs: [(u64, u64, usize); 3],
    outputs: [(u64, u64, usize); 3],
    cursor: usize,
    output_cursor: usize,
    hold: Option<(ItemId, usize)>,
    levels: Vec<u32>,
    producer_tags: [ItemTag; 3],
    split_routing: SplitRouting,
    ratio_weights: [i64; 3],
}

impl Network {
    /// A full checkpoint is an explicit O(items log items + segments) operation,
    /// never performed implicitly by a tick or range query.
    pub fn snapshot(&self) -> Result<Vec<u8>, Error> {
        self.sim.ensure_running()?;
        let mut out = Writer(MAGIC_V3.to_vec());
        let config = self.config();
        out.u64(config.units_per_meter);
        out.u64(config.step);
        out.u64(config.minimum);
        let stats = self.stats();
        for value in [
            stats.frame,
            stats.initial,
            stats.produced,
            stats.consumed,
            stats.transferred,
            stats.removed,
            self.sim.item_limit,
            self.sim.scalars.last_item,
            u64::from(self.sim.scalars.last_segment),
            stats.objects as u64,
        ] {
            out.u64(value);
        }
        for id in self.sim.active_ids() {
            let o = self.sim.object(id)?;
            out.u64(self.key(id)?.0);
            out.u64(o.length_units());
            out.u64(o.step);
            out.u64(o.input_count() as u64);
            out.u64(o.output_count() as u64);
            out.u64(o.priority as u64);
            out.u64(o.output_priority as u64);
            out.u64(o.node_hold.map_or(0, |hold| hold.0.0));
            out.u64(o.node_hold.map_or(0, |hold| hold.1 as u64));
            out.u64(o.merge_levels.len() as u64);
            for &level in o.merge_levels.iter() {
                out.u64(u64::from(level));
            }
            for input in o.inputs {
                match input {
                    Input::Free => out.port(0, 0, 0),
                    Input::Producer { enabled, quota } => {
                        out.port(1 + u64::from(enabled), 0, quota as u64)
                    }
                    input => {
                        let (source, slot) = input.source().ok_or(Error::Invariant)?;
                        out.port(3, self.key(source)?.0, slot as u64);
                    }
                }
            }
            for slot in 0..3 {
                let output = if slot < o.output_count() {
                    o.output_at(slot)?
                } else {
                    Output::Free
                };
                match output {
                    Output::Free => out.port(0, 0, 0),
                    Output::Consumer { enabled, quota } => {
                        out.port(1 + u64::from(enabled), 0, quota as u64)
                    }
                    Output::Downstream { segment, input } => {
                        out.port(3, self.key(segment)?.0, input as u64)
                    }
                }
            }
            for tag in o.producer_tags {
                out.u64(u64::from(tag.0));
            }
            match o.split_routing {
                SplitRouting::RoundRobin => out.u64(0),
                SplitRouting::Priority { levels } => {
                    out.u64(1);
                    for level in levels {
                        out.u64(u64::from(level));
                    }
                }
                SplitRouting::Filter { filters, strict } => {
                    out.u64(2);
                    out.u64(u64::from(strict));
                    for filter in filters {
                        match filter {
                            SlotFilter::Any => out.u64(0),
                            SlotFilter::Only(tag) => {
                                out.u64(1);
                                out.u64(u64::from(tag.0));
                            }
                            SlotFilter::Set(set) => {
                                out.u64(2);
                                out.u64(set.len() as u64);
                                for &tag in set.as_slice() {
                                    out.u64(u64::from(tag.0));
                                }
                            }
                        }
                    }
                }
                SplitRouting::Ratio { weights, mode } => {
                    out.u64(3);
                    out.u64(match mode {
                        RatioMode::WorkConserving => 0,
                        RatioMode::Strict => 1,
                    });
                    for w in weights {
                        out.u64(u64::from(w));
                    }
                    for cw in o.ratio_weights {
                        out.u64(cw as u64);
                    }
                }
            }
            out.u64(o.queue.len() as u64);
            for rank in 0..o.queue.len() {
                let (item, gap, tag) = o.queue.at_tagged(rank)?;
                out.u64(item.0);
                out.u64(gap.to_u64()?);
                out.u64(u64::from(tag.0));
            }
        }
        let routes: Vec<_> = self
            .routes
            .keys()
            .map(|&item| {
                self.entry_route(item)
                    .map(|route| route.map(|route| (item, route)))
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();
        out.u64(routes.len() as u64);
        for (item, route) in routes {
            out.u64(item.0);
            out.u64(route.segment.0);
            out.u64(route.input as u64);
        }
        let records = self.paths.records();
        out.u64(records.len() as u64);
        for (key, pieces) in records {
            out.u64(key.0);
            out.u64(pieces.len() as u64);
            for piece in pieces {
                out.u64(piece.id.0);
                out.u64(piece.length.to_u64()?);
            }
        }
        Ok(out.0)
    }

    /// Builds and validates a separate instance. The caller replaces its active
    /// instance only after this succeeds; malformed input cannot mutate it.
    pub fn restore(bytes: &[u8]) -> Result<Self, Error> {
        let version = match bytes.get(..8) {
            Some(m) if m == MAGIC_V3.as_slice() => 3u32,
            Some(m) if m == MAGIC_V2.as_slice() => 2u32,
            Some(m) if m == MAGIC_V1.as_slice() => 1u32,
            _ => return Err(Error::InvalidConfig),
        };
        let mut input = Reader { bytes, at: 8 };
        let config = if version >= 3 {
            Config {
                units_per_meter: input.u64()?,
                step: input.u64()?,
                minimum: input.u64()?,
            }
        } else {
            let speed = input.f64()?;
            let dt = input.f64()?;
            let minimum = input.f64()?;
            Config::from_metric(speed, dt, minimum)?
        };
        let mut net = Self::new(config)?;
        let frame = input.u64()?;
        let initial = input.u64()?;
        let produced = input.u64()?;
        let consumed = input.u64()?;
        let transferred = input.u64()?;
        let removed = input.u64()?;
        let item_limit = input.u64()?;
        net.set_identity_limit(item_limit)?;
        let last_item = input.u64()?;
        if last_item > item_limit {
            return Err(Error::InvalidItem);
        }
        let last_segment = u32::try_from(input.u64()?).map_err(|_| Error::InvalidConfig)?;
        let count = input.bounded_count(216)?;
        let mut records = Vec::with_capacity(count);
        for _ in 0..count {
            let key = SegmentKey(input.u64()?);
            let length_units = if version >= 3 {
                input.u64()?
            } else {
                config.meters_to_units(input.f64()?)?
            };
            let step_units = if version >= 3 {
                input.u64()?
            } else {
                config.step
            };
            let entry = match input.u64()? {
                1 => EntryPolicy::Single,
                2 => EntryPolicy::Merge,
                3 => EntryPolicy::Merge3,
                _ => return Err(Error::InvalidConfig),
            };
            let exit = match input.u64()? {
                1 => ExitPolicy::Single,
                2 => ExitPolicy::Split,
                3 => ExitPolicy::Split3,
                _ => return Err(Error::InvalidConfig),
            };
            let cursor = input.size()?;
            let output_cursor = input.size()?;
            if cursor >= entry.port_count() || output_cursor >= exit.port_count() {
                return Err(Error::InvalidConfig);
            }
            let held = input.u64()?;
            let held_slot = input.size()?;
            if held != 0 && held_slot >= entry.port_count() {
                return Err(Error::InvalidConfig);
            }
            let level_count = input.bounded_count(8)?;
            if level_count != 0 && (level_count != entry.port_count() || !entry.is_merge()) {
                return Err(Error::InvalidConfig);
            }
            let mut levels = Vec::with_capacity(level_count);
            for _ in 0..level_count {
                levels.push(u32::try_from(input.u64()?).map_err(|_| Error::InvalidConfig)?);
            }
            let mut inputs = [(0, 0, 0); 3];
            let mut outputs = [(0, 0, 0); 3];
            for port in &mut inputs {
                *port = input.port()?;
            }
            for port in &mut outputs {
                *port = input.port()?;
            }
            let mut producer_tags = [ItemTag::DEFAULT; 3];
            let mut split_routing = SplitRouting::RoundRobin;
            let mut ratio_weights = [0i64; 3];
            if version >= 3 {
                for (slot, dst) in producer_tags.iter_mut().enumerate() {
                    let raw = u32::try_from(input.u64()?).map_err(|_| Error::InvalidConfig)?;
                    if slot >= entry.port_count() && raw != 0 {
                        return Err(Error::InvalidConfig);
                    }
                    *dst = ItemTag(raw);
                }
                split_routing = match input.u64()? {
                    0 => SplitRouting::RoundRobin,
                    1 => {
                        let mut levels = [0u32; 3];
                        for l in &mut levels {
                            *l = u32::try_from(input.u64()?).map_err(|_| Error::InvalidConfig)?;
                        }
                        SplitRouting::Priority { levels }
                    }
                    2 => {
                        let strict = match input.u64()? {
                            0 => false,
                            1 => true,
                            _ => return Err(Error::InvalidConfig),
                        };
                        let mut filters = [SlotFilter::Any; 3];
                        for f in &mut filters {
                            *f = match input.u64()? {
                                0 => SlotFilter::Any,
                                1 => SlotFilter::Only(ItemTag(
                                    u32::try_from(input.u64()?)
                                        .map_err(|_| Error::InvalidConfig)?,
                                )),
                                2 => {
                                    let len = input.bounded_count(8)?;
                                    if len == 0 || len > MAX_FILTER_TAGS {
                                        return Err(Error::InvalidConfig);
                                    }
                                    let mut tags = Vec::with_capacity(len);
                                    for _ in 0..len {
                                        let t = ItemTag(
                                            u32::try_from(input.u64()?)
                                                .map_err(|_| Error::InvalidConfig)?,
                                        );
                                        if tags.last().is_some_and(|&prev| t <= prev) {
                                            return Err(Error::InvalidConfig);
                                        }
                                        tags.push(t);
                                    }
                                    SlotFilter::Set(SmallTagSet::from_slice(&tags)?)
                                }
                                _ => return Err(Error::InvalidConfig),
                            };
                        }
                        SplitRouting::Filter { filters, strict }
                    }
                    3 => {
                        let mode = match input.u64()? {
                            0 => RatioMode::WorkConserving,
                            1 => RatioMode::Strict,
                            _ => return Err(Error::InvalidConfig),
                        };
                        let mut weights = [0u32; 3];
                        for w in &mut weights {
                            *w = u32::try_from(input.u64()?).map_err(|_| Error::InvalidConfig)?;
                        }
                        for cw in &mut ratio_weights {
                            *cw = input.u64()? as i64;
                        }
                        SplitRouting::Ratio { weights, mode }
                    }
                    _ => return Err(Error::InvalidConfig),
                };
                split_routing.validate(exit)?;
            }
            net.add_segment_gap_units(key, length_units, entry, exit, &[])?;
            net.set_segment_step_units(key, step_units)?;
            let id = net.id(key)?;
            let item_count = input.bounded_count(24)?;
            let mut journal = Journal::new(net.sim.index.clone());
            let o = net.sim.objects.get_mut(&id).unwrap();
            for _ in 0..item_count {
                let item = ItemId(input.u64()?);
                let (gap_units, tag) = if version >= 3 {
                    let gap_u = input.u64()?;
                    let raw_tag = u32::try_from(input.u64()?).map_err(|_| Error::InvalidItem)?;
                    (gap_u, ItemTag(raw_tag))
                } else {
                    let main = input.f64()?;
                    let correction = input.f64()?;
                    let gap_u = config
                        .meters_to_units(main + correction)
                        .map_err(|_| Error::InvalidItem)?;
                    (gap_u, ItemTag::DEFAULT)
                };
                if item.0 == 0 || item.0 > last_item {
                    return Err(Error::InvalidItem);
                }
                let gap = Distance::from_u64(gap_units).map_err(|_| Error::InvalidItem)?;
                o.queue
                    .push_compensated_tagged(item, gap, tag, &mut journal)?;
            }
            let length_dist = Distance::from_u64(length_units)?;
            if o.queue
                .remaining_distance(length_dist)
                .cmp(Distance::ZERO)
                .is_lt()
            {
                return Err(Error::InsufficientSpace);
            }
            o.queue.set_owner(id, &mut journal);
            journal.commit();
            let blocks = o.queue.blocks();
            let height = o.queue.height();
            net.sim.scalars.stats.initial += item_count as u64;
            net.sim.scalars.stats.items += item_count;
            net.sim.scalars.stats.storage_blocks += blocks;
            net.sim.scalars.stats.height = net.sim.scalars.stats.height.max(height);
            if height != 0 {
                let zero = net.sim.heights.get_mut(&0).ok_or(Error::Invariant)?;
                *zero -= 1;
                if *zero == 0 {
                    net.sim.heights.remove(&0);
                }
                *net.sim.heights.entry(height).or_default() += 1;
            }
            records.push(Record {
                key,
                inputs,
                outputs,
                cursor,
                output_cursor,
                hold: (held != 0).then_some((ItemId(held), held_slot)),
                levels,
                producer_tags,
                split_routing,
                ratio_weights,
            });
        }
        if version >= 2 {
            let route_count = input.bounded_count(24)?;
            for _ in 0..route_count {
                let item = ItemId(input.u64()?);
                let segment = SegmentKey(input.u64()?);
                let slot = input.size()?;
                let owner = net.id(segment)?;
                if net.locate(item)?.segment != segment
                    || slot >= net.segment_spec(segment)?.entry.port_count()
                    || net
                        .routes
                        .insert(item, RememberedRoute { owner, input: slot })
                        .is_some()
                {
                    return Err(Error::InvalidConfig);
                }
            }
            let path_count = input.bounded_count(16)?;
            if path_count > count {
                return Err(Error::InvalidConfig);
            }
            for _ in 0..path_count {
                let key = SegmentKey(input.u64()?);
                let seg_length_units = net.segment_length_units(key)?;
                if net.paths.contains(key) {
                    return Err(Error::DuplicateKey);
                }
                let piece_count = input.bounded_count(16)?;
                let mut pieces = Vec::with_capacity(piece_count);
                for _ in 0..piece_count {
                    let piece_id = PieceId(input.u64()?);
                    let piece_len_units = if version >= 3 {
                        input.u64()?
                    } else {
                        config.meters_to_units(input.f64()?)?
                    };
                    pieces.push(path::PieceRecord {
                        id: piece_id,
                        length: Distance::from_u64(piece_len_units)?,
                    });
                }
                let total =
                    net.paths
                        .preflight_units(&pieces, item_limit, config.units_per_meter)?;
                if total.units() as u64 != seg_length_units {
                    return Err(Error::InvalidConfig);
                }
                net.paths.build(key, &pieces);
            }
        }
        if input.at != bytes.len() || last_segment < count as u32 {
            return Err(Error::InvalidConfig);
        }
        for record in &records {
            for (slot, &(kind, target, port)) in record.outputs.iter().enumerate() {
                match kind {
                    0 if target == 0 && port == 0 => (),
                    1 | 2 if target == 0 => net.set_consumer(record.key, slot, kind == 2, port)?,
                    3 => net.connect(record.key, slot, SegmentKey(target), port)?,
                    _ => return Err(Error::InvalidConfig),
                }
            }
            for (slot, &(kind, source, quota)) in record.inputs.iter().enumerate() {
                match kind {
                    0 if source == 0 && quota == 0 => (),
                    1 | 2 if source == 0 => net.set_producer(record.key, slot, kind == 2, quota)?,
                    3 => (),
                    _ => return Err(Error::InvalidConfig),
                }
            }
        }
        for record in &records {
            let id = net.id(record.key)?;
            let o = net.sim.object(id)?;
            for (slot, &(kind, source, output)) in record.inputs.iter().enumerate() {
                let actual = o.inputs[slot].source();
                if kind == 3 {
                    if actual != Some((net.id(SegmentKey(source))?, output)) {
                        return Err(Error::InvalidConfig);
                    }
                } else if actual.is_some() {
                    return Err(Error::InvalidConfig);
                }
            }
            if let Some((item, _)) = record.hold {
                net.locate(item)?;
            }
            let o = net.sim.objects.get_mut(&id).unwrap();
            o.priority = record.cursor;
            o.output_priority = record.output_cursor;
            o.merge_levels = std::rc::Rc::from(record.levels.clone());
            o.node_hold = record.hold;
            o.producer_tags = record.producer_tags;
            o.split_routing = record.split_routing;
            o.ratio_weights = record.ratio_weights;
        }
        let expected_items = initial
            .checked_add(produced)
            .and_then(|n| n.checked_sub(consumed))
            .and_then(|n| n.checked_sub(removed))
            .ok_or(Error::InvalidConfig)?;
        if expected_items != net.stats().items as u64 {
            return Err(Error::InvalidConfig);
        }
        net.sim.scalars.last_item = last_item;
        net.sim.scalars.last_segment = last_segment;
        let stats = &mut net.sim.scalars.stats;
        stats.frame = frame;
        stats.initial = initial;
        stats.produced = produced;
        stats.consumed = consumed;
        stats.transferred = transferred;
        stats.removed = removed;
        net.sim.collect_stats()?;
        net.validate()?;
        Ok(net)
    }
}
