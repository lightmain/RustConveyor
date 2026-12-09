use godot::builtin::{
    PackedByteArray, PackedFloat32Array, PackedFloat64Array, PackedInt64Array, PackedVector3Array,
    VarDictionary,
};
use godot::classes::{RefCounted, Resource};
use godot::prelude::*;
use rust_conveyor::api::{
    Config, DeviceCommand, EntryPolicy, Error, Event, ExitPolicy, ItemId, ItemTag, Network,
    PathChange, PieceId, PieceSpec, RatioMode, Seed, SeedGap, SegmentKey, SegmentSpec, SlotFilter,
    SplitRouting, Stats,
};
use std::collections::HashMap;
use std::time::Instant;
mod display;

struct ConveyorLibrary;
#[gdextension]
unsafe impl ExtensionLibrary for ConveyorLibrary {}

#[derive(GodotClass)]
#[class(base=RefCounted)]
struct RustConveyorNetwork {
    base: Base<RefCounted>,
    network: Option<Network>,
    display: Option<DisplayGeometry>,
}
struct DisplayGeometry {
    cells: Vec<display::Cell>,
    fallback: HashMap<u64, [f32; 3]>,
    span: f64,
}
#[godot_api]
impl IRefCounted for RustConveyorNetwork {
    fn init(base: Base<RefCounted>) -> Self {
        Self {
            base,
            network: None,
            display: None,
        }
    }
}
fn field<T: FromGodot>(data: &VarDictionary, name: &str) -> Result<T, Error> {
    data.get(name)
        .ok_or(Error::InvalidConfig)?
        .try_to::<T>()
        .map_err(|_| Error::InvalidConfig)
}
fn components(vector: Vector3) -> [f32; 3] {
    [vector.x, vector.y, vector.z]
}
fn direction(vector: Vector3, optional: bool) -> bool {
    vector.is_finite()
        && vector.y == 0.0
        && ((vector.x.abs() == 1.0 && vector.z == 0.0)
            || (vector.z.abs() == 1.0 && vector.x == 0.0)
            || (optional && vector == Vector3::ZERO))
}

fn status(result: Result<(), Error>) -> VarDictionary {
    match result {
        Ok(()) => vdict! { "ok" => true },
        Err(error) => vdict! { "ok" => false, "error" => error.to_string() },
    }
}
fn key(value: i64) -> Result<SegmentKey, Error> {
    if value <= 0 {
        return Err(Error::InvalidSegment);
    }
    Ok(SegmentKey(value as u64))
}
fn piece_id(value: i64) -> Result<PieceId, Error> {
    if value <= 0 {
        return Err(Error::InvalidItem);
    }
    Ok(PieceId(value as u64))
}
fn index(value: i64) -> Result<usize, Error> {
    usize::try_from(value).map_err(|_| Error::InvalidConfig)
}
fn policies(inputs: i64, outputs: i64) -> Result<(EntryPolicy, ExitPolicy), Error> {
    let entry = match inputs {
        1 => EntryPolicy::Single,
        2 => EntryPolicy::Merge,
        3 => EntryPolicy::Merge3,
        _ => return Err(Error::UnsupportedObject),
    };
    let exit = match outputs {
        1 => ExitPolicy::Single,
        2 => ExitPolicy::Split,
        3 => ExitPolicy::Split3,
        _ => return Err(Error::UnsupportedObject),
    };
    Ok((entry, exit))
}
fn parse_seeds(ids: &PackedInt64Array, positions: &PackedFloat64Array) -> Result<Vec<Seed>, Error> {
    if ids.len() != positions.len() {
        return Err(Error::InvalidConfig);
    }
    let mut seeds = Vec::with_capacity(ids.len());
    for (&id, &position) in ids.as_slice().iter().zip(positions.as_slice()) {
        if id <= 0 {
            return Err(Error::InvalidItem);
        }
        seeds.push(Seed {
            id: ItemId(id as u64),
            position,
        });
    }
    Ok(seeds)
}
fn parse_gap_seeds(
    ids: &PackedInt64Array,
    distances: &PackedFloat64Array,
    corrections: &PackedFloat64Array,
) -> Result<Vec<SeedGap>, Error> {
    if ids.len() != distances.len() || ids.len() != corrections.len() {
        return Err(Error::InvalidConfig);
    }
    let mut seeds = Vec::with_capacity(ids.len());
    for row in 0..ids.len() {
        if ids[row] <= 0 {
            return Err(Error::InvalidItem);
        }
        seeds.push(SeedGap {
            id: ItemId(ids[row] as u64),
            distance: distances[row],
            correction: corrections[row],
        });
    }
    Ok(seeds)
}
fn parse_pieces(
    ids: &PackedInt64Array,
    lengths: &PackedFloat64Array,
) -> Result<Vec<PieceSpec>, Error> {
    if ids.len() != lengths.len() {
        return Err(Error::InvalidConfig);
    }
    let mut pieces = Vec::with_capacity(ids.len());
    for (&id, &length) in ids.as_slice().iter().zip(lengths.as_slice()) {
        pieces.push(PieceSpec {
            id: piece_id(id)?,
            length,
        });
    }
    Ok(pieces)
}
fn path_change_dict(change: PathChange) -> VarDictionary {
    let retired: PackedInt64Array = change.retired.iter().map(|key| key.0 as i64).collect();
    let created: PackedInt64Array = change.created.iter().map(|key| key.0 as i64).collect();
    vdict! { "ok" => true, "retired" => &retired, "created" => &created,
    "visited_nodes" => change.visited_nodes as i64 }
}
fn statistics(stats: Stats) -> VarDictionary {
    vdict! {
        "frame" => stats.frame as i64, "items" => stats.items as i64,
        "segments" => stats.segments as i64, "junctions" => stats.junctions as i64,
        "produced" => stats.produced as i64, "consumed" => stats.consumed as i64,
        "removed" => stats.removed as i64, "transferred" => stats.transferred as i64,
        "storage_blocks" => stats.storage_blocks as i64, "height" => stats.height as i64,
    }
}
fn commands(values: &PackedInt64Array, producer: bool) -> Result<Vec<DeviceCommand>, Error> {
    if !values.len().is_multiple_of(4) {
        return Err(Error::InvalidConfig);
    }
    values
        .as_slice()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|row| {
            if row[2] != 0 && row[2] != 1 {
                return Err(Error::InvalidConfig);
            }
            Ok(DeviceCommand {
                segment: key(row[0])?,
                slot: index(row[1])?,
                enabled: row[2] == 1,
                quota: index(row[3])?,
                producer,
            })
        })
        .collect()
}

fn pack_transform_3d(transform: Transform3D) -> [f32; 12] {
    let [x, y, z] = transform.basis.rows;
    let origin = transform.origin;
    [
        x.x, x.y, x.z, origin.x, y.x, y.y, y.z, origin.y, z.x, z.y, z.z, origin.z,
    ]
}

#[godot_api]
impl RustConveyorNetwork {
    /// Stateless presentation helper; never reads or mutates the transport network.
    /// The host reserves capacity and supplies transforms in the batch's local space.
    #[func]
    fn upload_multimesh(mut multimesh: Gd<Resource>, transforms: Array<Transform3D>) -> bool {
        // Resource is included in the minimal godot-rust bindings. These few
        // dynamic property accesses avoid enabling codegen for the entire engine.
        if !multimesh.is_class("MultiMesh") {
            return false;
        }
        let Ok(capacity) = multimesh.get("instance_count").try_to::<i32>() else {
            return false;
        };
        let capacity = capacity as usize;
        if transforms.len() > capacity
            || multimesh.get("transform_format").try_to::<i32>().ok() != Some(1)
            || multimesh.get("use_colors").try_to::<bool>().ok() != Some(false)
            || multimesh.get("use_custom_data").try_to::<bool>().ok() != Some(false)
        {
            return false;
        }
        let Ok(mut mesh) = multimesh.get("mesh").try_to::<Gd<Resource>>() else {
            return false;
        };
        let Ok(mesh_bounds) = mesh.call("get_aabb", &[]).try_to::<Aabb>() else {
            return false;
        };
        let mut bounds = Aabb::default();
        let mut buffer = PackedFloat32Array::new();
        buffer.resize(capacity * 12);
        let slots = buffer.as_mut_slice();
        for (index, transform) in transforms.iter_shared().enumerate() {
            slots[index * 12..index * 12 + 12].copy_from_slice(&pack_transform_3d(transform));
            let item_bounds = transform * mesh_bounds;
            bounds = if index == 0 {
                item_bounds
            } else {
                bounds.merge(item_bounds)
            };
        }
        if !transforms.is_empty() {
            // Rust and Godot may round transformed AABBs in different orders.
            // Keep culling conservative at the scale of these float coordinates.
            let scale = bounds
                .position
                .x
                .abs()
                .max(bounds.position.y.abs())
                .max(bounds.position.z.abs())
                .max(bounds.size.length())
                .max(1.0);
            bounds = bounds.grow(8.0 * f32::EPSILON * scale);
        }
        multimesh.set("buffer", &buffer.to_variant());
        multimesh.set("custom_aabb", &bounds.to_variant());
        multimesh.set(
            "visible_instance_count",
            &(transforms.len() as i32).to_variant(),
        );
        true
    }

    #[func]
    fn set_identity_limit(&mut self, maximum: i64) -> VarDictionary {
        status((|| {
            if maximum <= 0 {
                return Err(Error::InvalidItem);
            }
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .set_identity_limit(maximum as u64)
        })())
    }
    #[func]
    fn initialize_clock(&mut self, frame: i64, last_identity: i64) -> VarDictionary {
        status((|| {
            let frame = u64::try_from(frame).map_err(|_| Error::InvalidConfig)?;
            let last_identity = u64::try_from(last_identity).map_err(|_| Error::InvalidItem)?;
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .initialize_clock(frame, last_identity)
        })())
    }
    #[func]
    fn layout(&self) -> VarDictionary {
        let Some(network) = &self.network else {
            return status(Err(Error::InvalidConfig));
        };
        let mut segments = VarDictionary::new();
        for (key, length) in network.segments() {
            segments.set(key.0 as i64, length);
        }
        let mut segment_specs = PackedInt64Array::new();
        let mut segment_steps = PackedInt64Array::new();
        for spec in network.segment_specs() {
            for value in [
                spec.key.0 as i64,
                spec.entry.port_count() as i64,
                spec.exit.port_count() as i64,
            ] {
                segment_specs.push(value);
            }
            segment_steps.push(spec.key.0 as i64);
            segment_steps.push(network.segment_step_units(spec.key).unwrap_or(0) as i64);
        }
        let mut producers = PackedInt64Array::new();
        let mut consumers = PackedInt64Array::new();
        for device in network.active_devices() {
            let rows = if device.producer {
                &mut producers
            } else {
                &mut consumers
            };
            for value in [
                device.segment.0 as i64,
                device.slot as i64,
                i64::from(device.enabled),
                device.quota as i64,
            ] {
                rows.push(value);
            }
        }
        let config = network.config();
        let mut links = PackedInt64Array::new();
        for (source, output, target, input) in network.links() {
            for value in [
                source.0 as i64,
                output as i64,
                target.0 as i64,
                input as i64,
            ] {
                links.push(value);
            }
        }
        vdict! { "ok" => true, "segments" => &segments, "segment_specs" => &segment_specs,
        "segment_steps" => &segment_steps,
        "producers" => &producers, "consumers" => &consumers,
        "units_per_meter" => config.units_per_meter as i64,
        "step_units" => config.step as i64,
        "minimum_units" => config.minimum as i64,
        "speed" => config.step_meters(), "dt" => 1.0,
        "minimum" => config.minimum_meters(), "last_identity" => network.last_identity() as i64,
        "links" => &links }
    }
    #[func]
    fn locate_item(&self, identity: i64) -> VarDictionary {
        match (|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            self.network
                .as_ref()
                .ok_or(Error::InvalidConfig)?
                .locate(ItemId(identity as u64))
        })() {
            Ok(location) => {
                vdict! { "ok" => true, "segment" => location.segment.0 as i64, "position" => location.position }
            }
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn item_entry_route(&self, identity: i64) -> VarDictionary {
        match (|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            let network = self.network.as_ref().ok_or(Error::InvalidConfig)?;
            let item = ItemId(identity as u64);
            let location = network.locate(item)?;
            let route = network.entry_route(item)?;
            Ok(vdict! { "ok" => true, "known" => route.is_some(),
            "segment" => location.segment.0 as i64,
            "input" => route.map_or(-1, |route| route.input as i64) })
        })() {
            Ok(result) => result,
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn last_identity(&self) -> i64 {
        self.network
            .as_ref()
            .map_or(0, |network| network.last_identity() as i64)
    }
    #[func]
    fn configure(&mut self, speed: f64, dt: f64, minimum: f64) -> VarDictionary {
        let result = Config::from_metric(speed, dt, minimum)
            .and_then(Network::new)
            .and_then(|mut network| {
                network.set_identity_limit(i64::MAX as u64)?;
                self.network = Some(network);
                self.display = None;
                Ok(())
            });
        status(result)
    }
    #[func]
    fn configure_fixed(&mut self, units_per_meter: i64, step: i64, minimum: i64) -> VarDictionary {
        let result = (|| {
            if units_per_meter <= 0 || step < 0 || minimum <= 0 {
                return Err(Error::InvalidConfig);
            }
            let mut network = Network::new(Config::fixed(
                units_per_meter as u64,
                step as u64,
                minimum as u64,
            ))?;
            network.set_identity_limit(i64::MAX as u64)?;
            self.network = Some(network);
            self.display = None;
            Ok(())
        })();
        status(result)
    }
    #[func]
    fn capabilities(&self) -> VarDictionary {
        let cap = Network::capabilities();
        vdict! { "inputs" => cap.inputs as i64, "outputs" => cap.outputs as i64,
        "uniform_speed" => cap.uniform_speed, "uniform_spacing" => cap.uniform_spacing,
        "snapshot_version" => cap.snapshot_version as i64, "id_bits" => 63,
        "threading" => "creating_thread", "units" => "metres_seconds" }
    }
    #[func]
    fn add_segment(
        &mut self,
        segment: i64,
        length: f64,
        ids: PackedInt64Array,
        positions: PackedFloat64Array,
        inputs: i64,
        outputs: i64,
    ) -> VarDictionary {
        status((|| {
            let (entry, exit) = policies(inputs, outputs)?;
            let seeds = parse_seeds(&ids, &positions)?;
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .add_segment(
                    SegmentSpec {
                        key: key(segment)?,
                        length,
                        entry,
                        exit,
                    },
                    &seeds,
                )?;
            self.display = None;
            Ok(())
        })())
    }
    #[func]
    // Packed arrays keep the Godot ABI explicit and avoid per-item Dictionaries.
    #[allow(clippy::too_many_arguments)]
    fn add_segment_gaps(
        &mut self,
        segment: i64,
        length: f64,
        ids: PackedInt64Array,
        distances: PackedFloat64Array,
        corrections: PackedFloat64Array,
        inputs: i64,
        outputs: i64,
    ) -> VarDictionary {
        status((|| {
            let (entry, exit) = policies(inputs, outputs)?;
            let seeds = parse_gap_seeds(&ids, &distances, &corrections)?;
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .add_segment_gaps(
                    SegmentSpec {
                        key: key(segment)?,
                        length,
                        entry,
                        exit,
                    },
                    &seeds,
                )?;
            self.display = None;
            Ok(())
        })())
    }
    #[func]
    #[allow(clippy::too_many_arguments)]
    fn add_path(
        &mut self,
        segment: i64,
        piece_ids: PackedInt64Array,
        piece_lengths: PackedFloat64Array,
        ids: PackedInt64Array,
        positions: PackedFloat64Array,
        inputs: i64,
        outputs: i64,
    ) -> VarDictionary {
        status((|| {
            let (entry, exit) = policies(inputs, outputs)?;
            let pieces = parse_pieces(&piece_ids, &piece_lengths)?;
            let seeds = parse_seeds(&ids, &positions)?;
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .add_path(
                    SegmentSpec {
                        key: key(segment)?,
                        length: 0.0,
                        entry,
                        exit,
                    },
                    &pieces,
                    &seeds,
                )?;
            self.display = None;
            Ok(())
        })())
    }
    #[func]
    #[allow(clippy::too_many_arguments)]
    fn add_path_gaps(
        &mut self,
        segment: i64,
        piece_ids: PackedInt64Array,
        piece_lengths: PackedFloat64Array,
        ids: PackedInt64Array,
        distances: PackedFloat64Array,
        corrections: PackedFloat64Array,
        inputs: i64,
        outputs: i64,
    ) -> VarDictionary {
        status((|| {
            let (entry, exit) = policies(inputs, outputs)?;
            let pieces = parse_pieces(&piece_ids, &piece_lengths)?;
            let seeds = parse_gap_seeds(&ids, &distances, &corrections)?;
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .add_path_gaps(
                    SegmentSpec {
                        key: key(segment)?,
                        length: 0.0,
                        entry,
                        exit,
                    },
                    &pieces,
                    &seeds,
                )?;
            self.display = None;
            Ok(())
        })())
    }
    #[func]
    fn split_before(&mut self, piece: i64, upstream: i64, downstream: i64) -> VarDictionary {
        match (|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .split_before(piece_id(piece)?, key(upstream)?, key(downstream)?)
        })() {
            Ok(change) => {
                self.display = None;
                path_change_dict(change)
            }
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn join_paths(&mut self, upstream: i64, downstream: i64, joined: i64) -> VarDictionary {
        match (|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .join_paths(key(upstream)?, key(downstream)?, key(joined)?)
        })() {
            Ok(change) => {
                self.display = None;
                path_change_dict(change)
            }
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn piece_location(&self, piece: i64) -> VarDictionary {
        match (|| {
            self.network
                .as_ref()
                .ok_or(Error::InvalidConfig)?
                .piece_location(piece_id(piece)?)
        })() {
            Ok(location) => vdict! {
                "ok" => true,
                "segment" => location.segment.0 as i64,
                "rank" => location.rank as i64,
                "start" => location.start,
                "length" => location.length,
            },
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn piece_at(&self, segment: i64, position: f64) -> VarDictionary {
        match (|| {
            self.network
                .as_ref()
                .ok_or(Error::InvalidConfig)?
                .piece_at(key(segment)?, position)
        })() {
            Ok(piece) => vdict! {
                "ok" => true,
                "piece" => piece.id.0 as i64,
                "length" => piece.length,
            },
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn locate_on_path(&self, identity: i64) -> VarDictionary {
        match (|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            self.network
                .as_ref()
                .ok_or(Error::InvalidConfig)?
                .locate_on_path(ItemId(identity as u64))
        })() {
            Ok((piece, position)) => vdict! {
                "ok" => true,
                "piece" => piece.0 as i64,
                "position" => position,
            },
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn link_segments(
        &mut self,
        source: i64,
        output: i64,
        target: i64,
        input: i64,
    ) -> VarDictionary {
        status((|| {
            self.network.as_mut().ok_or(Error::InvalidConfig)?.connect(
                key(source)?,
                index(output)?,
                key(target)?,
                index(input)?,
            )?;
            self.display = None;
            Ok(())
        })())
    }
    #[func]
    fn unlink_segment(&mut self, source: i64, output: i64) -> VarDictionary {
        status((|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .disconnect(key(source)?, index(output)?)?;
            self.display = None;
            Ok(())
        })())
    }
    #[func]
    fn split_segment(
        &mut self,
        source: i64,
        at: f64,
        upstream: i64,
        downstream: i64,
    ) -> VarDictionary {
        status((|| {
            self.network.as_mut().ok_or(Error::InvalidConfig)?.split(
                key(source)?,
                at,
                key(upstream)?,
                key(downstream)?,
            )?;
            self.display = None;
            Ok(())
        })())
    }
    #[func]
    fn join_segments(&mut self, upstream: i64, downstream: i64, joined: i64) -> VarDictionary {
        status((|| {
            self.network.as_mut().ok_or(Error::InvalidConfig)?.join(
                key(upstream)?,
                key(downstream)?,
                key(joined)?,
            )?;
            self.display = None;
            Ok(())
        })())
    }
    #[func]
    fn remove_segment(&mut self, segment: i64) -> VarDictionary {
        match (|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .remove_segment(key(segment)?)
        })() {
            Ok(ids) => {
                self.display = None;
                vdict! { "ok" => true, "removed" => &ids.iter().map(|id| id.0 as i64).collect::<PackedInt64Array>() }
            }
            Err(error) => status(Err(error)),
        }
    }
    /// Commands are flat [segment, slot, enabled(0/1), quota] rows.
    /// Only a successful fixed tick publishes the flat [segment,slot,item] events.
    #[func]
    fn tick(&mut self, producers: PackedInt64Array, consumers: PackedInt64Array) -> VarDictionary {
        let result = (|| {
            let mut devices = commands(&producers, true)?;
            devices.extend(commands(&consumers, false)?);
            let network = self.network.as_mut().ok_or(Error::InvalidConfig)?;
            network.configure_devices(&devices)?;
            network.tick()
        })();
        match result {
            Err(error) => status(Err(error)),
            Ok(frame) => {
                let mut produced = PackedInt64Array::new();
                let mut consumed = PackedInt64Array::new();
                let mut transferred = PackedInt64Array::new();
                for event in frame.events {
                    let (target, segment, slot, item) = match event {
                        Event::Produced {
                            segment,
                            slot,
                            item,
                        } => (&mut produced, segment, slot, item),
                        Event::Consumed {
                            segment,
                            slot,
                            item,
                        } => (&mut consumed, segment, slot, item),
                        Event::Transferred {
                            source,
                            output,
                            target,
                            input,
                            item,
                        } => {
                            for value in [
                                source.0 as i64,
                                output as i64,
                                target.0 as i64,
                                input as i64,
                                item.0 as i64,
                            ] {
                                transferred.push(value);
                            }
                            continue;
                        }
                    };
                    target.push(segment.0 as i64);
                    target.push(slot as i64);
                    target.push(item.0 as i64);
                }
                vdict! { "ok" => true, "stats" => &statistics(frame.stats),
                "produced" => &produced, "consumed" => &consumed,
                "transferred" => &transferred,
                "total_ns" => frame.total_ns as i64, "plan_ns" => frame.plan_ns as i64,
                "motion_ns" => frame.motion_ns as i64, "commit_ns" => frame.commit_ns as i64,
                "visited_nodes" => frame.visited_nodes as i64 }
            }
        }
    }
    #[func]
    fn insert_items(
        &mut self,
        segment: i64,
        slot: i64,
        ids: PackedInt64Array,
        limit: i64,
    ) -> VarDictionary {
        let result = (|| {
            let mut items = Vec::with_capacity(ids.len());
            for &id in ids.as_slice() {
                if id <= 0 {
                    return Err(Error::InvalidItem);
                }
                items.push(ItemId(id as u64));
            }
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .insert_items(key(segment)?, index(slot)?, &items, index(limit)?)
        })();
        match result {
            Ok(result) => {
                vdict! { "ok" => true, "ids" => &result.ids.iter().map(|id| id.0 as i64).collect::<PackedInt64Array>(), "count" => result.count as i64 }
            }
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn extract_items(&mut self, segment: i64, slot: i64, limit: i64) -> VarDictionary {
        match (|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .extract_items(key(segment)?, index(slot)?, index(limit)?)
        })() {
            Ok(result) => {
                vdict! { "ok" => true, "ids" => &result.ids.iter().map(|id| id.0 as i64).collect::<PackedInt64Array>(), "count" => result.count as i64 }
            }
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn insert_item_at(&mut self, segment: i64, position: f64, identity: i64) -> VarDictionary {
        status((|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .insert_item_at(key(segment)?, position, ItemId(identity as u64))
        })())
    }
    #[func]
    fn insert_item_on_piece(
        &mut self,
        piece: i64,
        local_position: f64,
        identity: i64,
    ) -> VarDictionary {
        status((|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .insert_item_on_piece(piece_id(piece)?, local_position, ItemId(identity as u64))
        })())
    }
    #[func]
    fn extract_item(&mut self, identity: i64) -> VarDictionary {
        match (|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .extract_item(ItemId(identity as u64))
        })() {
            Ok(location) => vdict! {
                "ok" => true,
                "segment" => location.segment.0 as i64,
                "position" => location.position,
            },
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn extract_items_in_range(
        &mut self,
        segment: i64,
        start: f64,
        end: f64,
        limit: i64,
    ) -> VarDictionary {
        match (|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .extract_items_in_range(key(segment)?, start, end, index(limit)?)
        })() {
            Ok(result) => {
                let ids: PackedInt64Array = result.items.iter().map(|i| i.id.0 as i64).collect();
                let positions: PackedFloat64Array =
                    result.items.iter().map(|i| i.position).collect();
                let position_units: PackedInt64Array = result
                    .items
                    .iter()
                    .map(|i| i.position_units as i64)
                    .collect();
                vdict! {
                    "ok" => true,
                    "ids" => &ids,
                    "positions" => &positions,
                    "position_units" => &position_units,
                    "count" => result.count as i64,
                }
            }
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn extract_items_on_piece(
        &mut self,
        piece: i64,
        start: f64,
        end: f64,
        limit: i64,
    ) -> VarDictionary {
        match (|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .extract_items_on_piece(piece_id(piece)?, start, end, index(limit)?)
        })() {
            Ok(result) => {
                let ids: PackedInt64Array = result.items.iter().map(|i| i.id.0 as i64).collect();
                let positions: PackedFloat64Array =
                    result.items.iter().map(|i| i.position).collect();
                let position_units: PackedInt64Array = result
                    .items
                    .iter()
                    .map(|i| i.position_units as i64)
                    .collect();
                vdict! {
                    "ok" => true,
                    "ids" => &ids,
                    "positions" => &positions,
                    "position_units" => &position_units,
                    "count" => result.count as i64,
                }
            }
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn item_tag(&self, identity: i64) -> VarDictionary {
        match (|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            self.network
                .as_ref()
                .ok_or(Error::InvalidConfig)?
                .item_tag(ItemId(identity as u64))
        })() {
            Ok(tag) => vdict! { "ok" => true, "tag" => i64::from(tag.0) },
            Err(error) => status(Err(error)),
        }
    }
    #[func]
    fn insert_item_at_with_tag(
        &mut self,
        segment: i64,
        position: f64,
        identity: i64,
        tag: i64,
    ) -> VarDictionary {
        status((|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            let tag = ItemTag(u32::try_from(tag).map_err(|_| Error::InvalidConfig)?);
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .insert_item_at_with_tag(key(segment)?, position, ItemId(identity as u64), tag)
        })())
    }
    #[func]
    fn insert_item_on_piece_with_tag(
        &mut self,
        piece: i64,
        local_position: f64,
        identity: i64,
        tag: i64,
    ) -> VarDictionary {
        status((|| {
            if identity <= 0 {
                return Err(Error::InvalidItem);
            }
            let tag = ItemTag(u32::try_from(tag).map_err(|_| Error::InvalidConfig)?);
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .insert_item_on_piece_with_tag(
                    piece_id(piece)?,
                    local_position,
                    ItemId(identity as u64),
                    tag,
                )
        })())
    }
    #[func]
    fn set_producer_with_tag(
        &mut self,
        segment: i64,
        slot: i64,
        enabled: bool,
        quota: i64,
        tag: i64,
    ) -> VarDictionary {
        status((|| {
            let tag = ItemTag(u32::try_from(tag).map_err(|_| Error::InvalidConfig)?);
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .set_producer_with_tag(key(segment)?, index(slot)?, enabled, index(quota)?, tag)
        })())
    }
    #[func]
    fn set_split_round_robin(&mut self, segment: i64) -> VarDictionary {
        status((|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .set_split_routing(key(segment)?, SplitRouting::RoundRobin)
        })())
    }
    #[func]
    fn set_split_priority(&mut self, segment: i64, levels: PackedInt64Array) -> VarDictionary {
        status((|| {
            if levels.len() > 3 {
                return Err(Error::InvalidConfig);
            }
            let mut parsed = [0u32; 3];
            for (dst, &raw) in parsed.iter_mut().zip(levels.as_slice()) {
                *dst = u32::try_from(raw).map_err(|_| Error::InvalidConfig)?;
            }
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .set_split_routing(key(segment)?, SplitRouting::Priority { levels: parsed })
        })())
    }
    #[func]
    fn set_split_filter(
        &mut self,
        segment: i64,
        filters: PackedInt64Array,
        strict: bool,
    ) -> VarDictionary {
        status((|| {
            if filters.len() > 3 {
                return Err(Error::InvalidConfig);
            }
            let mut parsed = [SlotFilter::Any; 3];
            for (dst, &raw) in parsed.iter_mut().zip(filters.as_slice()) {
                *dst = if raw < 0 {
                    SlotFilter::Any
                } else {
                    SlotFilter::Only(ItemTag(
                        u32::try_from(raw).map_err(|_| Error::InvalidConfig)?,
                    ))
                };
            }
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .set_split_routing(
                    key(segment)?,
                    SplitRouting::Filter {
                        filters: parsed,
                        strict,
                    },
                )
        })())
    }
    #[func]
    fn set_split_ratio(
        &mut self,
        segment: i64,
        weights: PackedInt64Array,
        strict: bool,
    ) -> VarDictionary {
        status((|| {
            if weights.len() > 3 {
                return Err(Error::InvalidConfig);
            }
            let mut parsed = [0u32; 3];
            for (dst, &raw) in parsed.iter_mut().zip(weights.as_slice()) {
                *dst = u32::try_from(raw).map_err(|_| Error::InvalidConfig)?;
            }
            let mode = if strict {
                RatioMode::Strict
            } else {
                RatioMode::WorkConserving
            };
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .set_split_routing(
                    key(segment)?,
                    SplitRouting::Ratio {
                        weights: parsed,
                        mode,
                    },
                )
        })())
    }
    #[func]
    fn set_segment_speed(&mut self, segment: i64, speed: f64, dt: f64) -> VarDictionary {
        status((|| {
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .set_segment_speed(key(segment)?, speed, dt)
        })())
    }
    #[func]
    fn set_segment_step_units(&mut self, segment: i64, step_units: i64) -> VarDictionary {
        status((|| {
            let step = u64::try_from(step_units).map_err(|_| Error::InvalidConfig)?;
            self.network
                .as_mut()
                .ok_or(Error::InvalidConfig)?
                .set_segment_step_units(key(segment)?, step)
        })())
    }
    #[func]
    fn segment_step_units(&self, segment: i64) -> VarDictionary {
        match (|| {
            self.network
                .as_ref()
                .ok_or(Error::InvalidConfig)?
                .segment_step_units(key(segment)?)
        })() {
            Ok(step) => vdict! { "ok" => true, "step_units" => step as i64 },
            Err(error) => status(Err(error)),
        }
    }
    /// Matching rows remain grouped by requested range, downstream first.
    /// offsets has ranges+1 entries; required records every range's full count.
    #[func]
    fn sample_ranges(
        &self,
        keys: PackedInt64Array,
        starts: PackedFloat64Array,
        ends: PackedFloat64Array,
        limit: i64,
    ) -> VarDictionary {
        let result = (|| {
            if keys.len() != starts.len() || keys.len() != ends.len() {
                return Err(Error::InvalidConfig);
            }
            let network = self.network.as_ref().ok_or(Error::InvalidConfig)?;
            let limit = index(limit)?;
            let mut ids = PackedInt64Array::new();
            let mut positions = PackedFloat64Array::new();
            let mut tags = PackedInt64Array::new();
            let mut entry_slots = PackedInt64Array::new();
            let mut offsets = PackedInt64Array::new();
            let mut required = PackedInt64Array::new();
            offsets.push(0);
            for row in 0..keys.len() {
                let page = network.sample(key(keys[row])?, starts[row], ends[row], limit)?;
                required.push(page.required as i64);
                for item in page.items {
                    ids.push(item.id.0 as i64);
                    positions.push(item.position);
                    tags.push(i64::from(item.tag.0));
                    entry_slots.push(
                        network
                            .entry_route(item.id)?
                            .map_or(-1, |route| route.input as i64),
                    );
                }
                offsets.push(ids.len() as i64);
            }
            Ok(
                vdict! { "ok" => true, "ids" => &ids, "positions" => &positions, "tags" => &tags,
                "entry_slots" => &entry_slots, "offsets" => &offsets, "required" => &required },
            )
        })();
        result.unwrap_or_else(|error| status(Err(error)))
    }
    #[func]
    fn set_display_geometry(&mut self, data: VarDictionary) -> VarDictionary {
        status((|| {
            let network = self.network.as_ref().ok_or(Error::InvalidConfig)?;
            let segments: PackedInt64Array = field(&data, "segments")?;
            let starts: PackedFloat64Array = field(&data, "starts")?;
            let lengths: PackedFloat64Array = field(&data, "lengths")?;
            let centers: PackedVector3Array = field(&data, "centers")?;
            let incoming: PackedVector3Array = field(&data, "incoming")?;
            let outgoing: PackedVector3Array = field(&data, "outgoing")?;
            let ports: PackedVector3Array = field(&data, "ports")?;
            let rises: PackedFloat64Array = field(&data, "rises")?;
            let fallback_ids: PackedInt64Array = field(&data, "fallback_ids")?;
            let fallback_directions: PackedVector3Array = field(&data, "fallback_directions")?;
            let span: f64 = field(&data, "span")?;
            let count = segments.len();
            if !span.is_finite()
                || span <= 0.0
                || span > f64::from(f32::MAX)
                || [
                    starts.len(),
                    lengths.len(),
                    centers.len(),
                    incoming.len(),
                    outgoing.len(),
                    rises.len(),
                ]
                .iter()
                .any(|&len| len != count)
                || count.checked_mul(3) != Some(ports.len())
                || fallback_ids.len() != fallback_directions.len()
            {
                return Err(Error::InvalidConfig);
            }
            let layout: HashMap<_, _> = network.segments().into_iter().collect();
            let mut cells = Vec::with_capacity(count);
            for row in 0..count {
                if !centers[row].is_finite()
                    || !direction(incoming[row], false)
                    || !direction(outgoing[row], false)
                    || !rises[row].is_finite()
                    || !starts[row].is_finite()
                    || !lengths[row].is_finite()
                    || (0..3).any(|port| !direction(ports[row * 3 + port], true))
                {
                    return Err(Error::InvalidConfig);
                }
                let center = components(centers[row]);
                if f64::from(center[0].abs()) + span * 0.5 > f64::from(f32::MAX)
                    || f64::from(center[2].abs()) + span * 0.5 > f64::from(f32::MAX)
                    || f64::from(center[1].abs()) + rises[row].abs() > f64::from(f32::MAX)
                {
                    return Err(Error::InvalidConfig);
                }
                if segments[row] == 0 {
                    if starts[row] != 0.0 || lengths[row] != 0.0 {
                        return Err(Error::InvalidConfig);
                    }
                } else {
                    let segment = key(segments[row])?;
                    let length = layout.get(&segment).ok_or(Error::InvalidSegment)?;
                    if starts[row] < 0.0
                        || lengths[row] <= 0.0
                        || starts[row] + lengths[row] <= starts[row]
                        || starts[row] + lengths[row] > *length
                    {
                        return Err(Error::InvalidConfig);
                    }
                }
                cells.push(display::Cell {
                    segment: SegmentKey(segments[row] as u64),
                    start: starts[row],
                    length: lengths[row],
                    center: components(centers[row]),
                    incoming: components(incoming[row]),
                    outgoing: components(outgoing[row]),
                    ports: std::array::from_fn(|port| components(ports[row * 3 + port])),
                    rise: rises[row],
                });
            }
            let mut fallback = HashMap::with_capacity(fallback_ids.len());
            for (&id, &vector) in fallback_ids
                .as_slice()
                .iter()
                .zip(fallback_directions.as_slice())
            {
                if id <= 0
                    || !direction(vector, false)
                    || fallback.insert(id as u64, components(vector)).is_some()
                {
                    return Err(Error::InvalidConfig);
                }
                network.locate(ItemId(id as u64))?;
            }
            self.display = Some(DisplayGeometry {
                cells,
                fallback,
                span,
            });
            Ok(())
        })())
    }
    #[func]
    fn sample_display_cells(
        &self,
        indices: PackedInt64Array,
        limit: i64,
        offset: Vector3,
    ) -> VarDictionary {
        let result = (|| {
            if !offset.is_finite() {
                return Err(Error::InvalidConfig);
            }
            let network = self.network.as_ref().ok_or(Error::InvalidConfig)?;
            let geometry = self.display.as_ref().ok_or(Error::InvalidConfig)?;
            let indices: Vec<usize> = indices
                .as_slice()
                .iter()
                .map(|&value| index(value))
                .collect::<Result<_, _>>()?;
            let started = Instant::now();
            let (pages, queries) =
                display::pages(network, &geometry.cells, &indices, index(limit)?)?;
            let query_ns = started.elapsed().as_nanos() as i64;
            let started = Instant::now();
            let mut ids = PackedInt64Array::new();
            let mut positions = PackedVector3Array::new();
            let mut row_indices = PackedInt64Array::new();
            let mut offsets = PackedInt64Array::new();
            let mut required = PackedInt64Array::new();
            offsets.push(0);
            for (row, page) in pages.into_iter().enumerate() {
                let cell = &geometry.cells[indices[row]];
                required.push(page.required as i64);
                for item in page.items {
                    let mut incoming = cell.incoming;
                    if cell.start == 0.0 {
                        incoming = *geometry.fallback.get(&item.id.0).unwrap_or(&incoming);
                        if let Some(route) = network.entry_route(item.id)? {
                            let vector = cell.ports.get(route.input).ok_or(Error::InvalidConfig)?;
                            if *vector == [0.0; 3] {
                                return Err(Error::InvalidConfig);
                            }
                            incoming = *vector;
                        }
                    }
                    let progress = (item.position - cell.start) / cell.length;
                    let point = display::surface(cell, progress, incoming, geometry.span);
                    ids.push(item.id.0 as i64);
                    let position = Vector3::new(point[0], point[1], point[2]) + offset;
                    if !position.is_finite() {
                        return Err(Error::InvalidConfig);
                    }
                    positions.push(position);
                    row_indices.push(row as i64);
                }
                offsets.push(ids.len() as i64);
            }
            Ok(
                vdict! { "ok" => true, "ids" => &ids, "positions" => &positions,
                "row_indices" => &row_indices, "offsets" => &offsets, "required" => &required,
                "queries" => queries as i64, "query_ns" => query_ns,
                "xyz_ns" => started.elapsed().as_nanos() as i64 },
            )
        })();
        result.unwrap_or_else(|error| status(Err(error)))
    }
    #[func]
    fn stats(&self) -> VarDictionary {
        match &self.network {
            Some(network) => statistics(network.stats()),
            None => status(Err(Error::InvalidConfig)),
        }
    }
    #[func]
    fn snapshot(&self) -> PackedByteArray {
        match self
            .network
            .as_ref()
            .ok_or(Error::InvalidConfig)
            .and_then(Network::snapshot)
        {
            Ok(bytes) => bytes.into_iter().collect(),
            Err(error) => {
                godot_error!("RustConveyor snapshot: {error}");
                PackedByteArray::new()
            }
        }
    }
    #[func]
    fn restore(&mut self, bytes: PackedByteArray) -> VarDictionary {
        status(Network::restore(bytes.as_slice()).and_then(|mut network| {
            network.set_identity_limit(network.identity_limit().min(i64::MAX as u64))?;
            self.network = Some(network);
            self.display = None;
            Ok(())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::pack_transform_3d;
    use godot::builtin::{Basis, Transform3D, Vector3};

    #[test]
    fn multimesh_transform_packing_uses_row_major_three_by_four_layout() {
        let basis = Basis::from_rows(
            Vector3::new(1.0, 2.0, 3.0),
            Vector3::new(4.0, 5.0, 6.0),
            Vector3::new(7.0, 8.0, 9.0),
        );
        let origin = Vector3::new(10.0, 11.0, 12.0);
        let packed = pack_transform_3d(Transform3D::new(basis, origin));
        assert_eq!(
            packed,
            [
                1.0, 2.0, 3.0, 10.0, 4.0, 5.0, 6.0, 11.0, 7.0, 8.0, 9.0, 12.0
            ]
        );
    }
}
