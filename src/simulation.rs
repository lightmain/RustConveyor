//! Fallible mutations stop the world on failure. External queries
//! are available only at frame boundaries.
use crate::centerline_delta::{CenterlineChangeSet, CenterlineDelta, EditWork};
use crate::grid::{Cell, CellId, Coord, Grid, GridEdit, GridLocation};
use crate::item_queue::{Index, ItemQueue, Journal, Work, with_geometry};
use crate::line_path::GeometryJournal;
use crate::motion_plan::{self, PlanningWork};
use crate::ports::{EntryPolicy, ExitPolicy, Input, Output};
use crate::segment::apply_motion;
use crate::topology::{Edit, EditResult};
use crate::{Error, ItemId, LogicalKey, SegmentId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Instant;

#[path = "centerline.rs"]
mod centerline;
#[path = "centerline_edit.rs"]
mod centerline_edit;
use centerline_edit::ObjectSummary;
#[path = "grid_world.rs"]
mod grid_world;
#[path = "api.rs"]
pub(crate) mod host_api;

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub speed: f64,
    pub dt: f64,
    pub minimum: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            speed: 1.0,
            dt: 1.0 / 60.0,
            minimum: 0.25,
        }
    }
}
impl Config {
    pub fn validate(self) -> Result<(), Error> {
        if !self.speed.is_finite()
            || self.speed < 0.0
            || !self.dt.is_finite()
            || self.dt <= 0.0
            || !self.minimum.is_finite()
            || self.minimum <= 0.0
            || !(self.speed * self.dt).is_finite()
            || self.speed * self.dt > self.minimum
            || tolerance((1u64 << 30) as f64) >= self.minimum / 16.0
            || (self.speed > 0.0 && self.speed * self.dt == 0.0)
        {
            return Err(Error::InvalidConfig);
        }
        Ok(())
    }
}
pub fn tolerance(length: f64) -> f64 {
    let ulp = f64::from_bits(length.to_bits() + 1) - length;
    1e-7f64.max(64.0 * ulp)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Ordinary,
    Junction,
}

pub enum SegmentGeometry {
    /// Host-defined transport distance, independent of world coordinates.
    Metric {
        length: f64,
    },
    Centerline(crate::line_path::LinePath),
    Abstract {
        length: u32,
    },
    /// Isolated compatibility for historical integer-cell test APIs.
    LegacyGrid {
        length: u32,
        path: ItemQueue,
    },
}

pub struct Object {
    pub queue: ItemQueue,
    pub geometry: SegmentGeometry,
    pub kind: ObjectKind,
    pub inputs: [Input; 3],
    pub output: Output,
    pub extra_outputs: [Output; 2],
    pub entry: EntryPolicy,
    pub exit: ExitPolicy,
    pub output_priority: usize,
    pub priority: usize,
    pub(crate) merge_levels: std::rc::Rc<[u32]>,
    pub key: LogicalKey,
    pub(crate) node_hold: Option<(ItemId, usize)>,
    active: bool,
}
impl Object {
    /// Physical distance; centerline segments may end at a half-cell boundary.
    pub fn metric_length(&self) -> f64 {
        match &self.geometry {
            SegmentGeometry::Metric { length } => *length,
            SegmentGeometry::Centerline(path) => path.metric_length(),
            SegmentGeometry::Abstract { length } | SegmentGeometry::LegacyGrid { length, .. } => {
                *length as f64
            }
        }
    }
    /// Integer-cell length for the isolated legacy API.
    pub fn length(&self) -> u32 {
        match &self.geometry {
            SegmentGeometry::Metric { length } => length.ceil() as u32,
            SegmentGeometry::Centerline(path) => path.len().div_ceil(2) as u32,
            SegmentGeometry::Abstract { length } | SegmentGeometry::LegacyGrid { length, .. } => {
                *length
            }
        }
    }
    pub fn is_centerline(&self) -> bool {
        matches!(self.geometry, SegmentGeometry::Centerline(_))
    }
    pub fn line_path(&self) -> Option<&crate::line_path::LinePath> {
        match &self.geometry {
            SegmentGeometry::Centerline(path) => Some(path),
            _ => None,
        }
    }
    fn legacy_path(&self) -> Option<&ItemQueue> {
        match &self.geometry {
            SegmentGeometry::LegacyGrid { path, .. } => Some(path),
            _ => None,
        }
    }
    fn legacy_path_mut(&mut self) -> Option<&mut ItemQueue> {
        match &mut self.geometry {
            SegmentGeometry::LegacyGrid { path, .. } => Some(path),
            _ => None,
        }
    }
    fn take_legacy_path(&mut self) -> Option<ItemQueue> {
        let length = self.length();
        match std::mem::replace(&mut self.geometry, SegmentGeometry::Abstract { length }) {
            SegmentGeometry::LegacyGrid { path, .. } => Some(path),
            other => {
                self.geometry = other;
                None
            }
        }
    }
    fn set_legacy_path(&mut self, path: ItemQueue) {
        self.geometry = SegmentGeometry::LegacyGrid {
            length: self.length(),
            path,
        };
    }
    pub fn node_reservation(&self) -> Option<(ItemId, usize)> {
        self.node_hold
    }
    /// Larger values win among ready inputs; equal values rotate.
    /// An empty slice means every entrance has priority zero.
    pub fn merge_priorities(&self) -> &[u32] {
        &self.merge_levels
    }
    fn grid_position(
        &self,
        distance: crate::item_queue::Distance,
    ) -> (crate::item_queue::Distance, usize) {
        use crate::item_queue::Distance;
        let position = Distance::new(self.length() as f64)
            .minus(distance)
            .max(Distance::default())
            .min(Distance::new(self.length() as f64));
        let mut rank = (position.value().floor() as usize).min(self.length() as usize - 1);
        // A rounded f64 can lie on the next cell even though the low-order
        // compensation is still just before its entrance.
        if position.cmp(Distance::new(rank as f64)).is_lt() {
            rank = rank.saturating_sub(1);
        }
        (position, rank)
    }
    fn ordinary(length: u32, queue: ItemQueue, key: LogicalKey) -> Self {
        Self {
            queue,
            geometry: SegmentGeometry::Abstract { length },
            kind: ObjectKind::Ordinary,
            inputs: [Input::Free; 3],
            output: Output::Free,
            extra_outputs: [Output::Free; 2],
            entry: EntryPolicy::Single,
            exit: ExitPolicy::Single,
            output_priority: 0,
            priority: 0,
            merge_levels: std::rc::Rc::from([]),
            key,
            node_hold: None,
            active: true,
        }
    }
    pub fn entrance_space(&self) -> f64 {
        self.queue.remaining_distance(self.metric_length()).value()
    }
    pub fn input_count(&self) -> usize {
        self.entry.port_count()
    }
    pub fn output_count(&self) -> usize {
        self.exit.port_count()
    }
    pub fn output_at(&self, slot: usize) -> Result<Output, Error> {
        if slot >= self.output_count() {
            return Err(Error::UnsupportedObject);
        }
        Ok(if slot == 0 {
            self.output
        } else {
            self.extra_outputs[slot - 1]
        })
    }
    fn write_output(&mut self, slot: usize, output: Output) {
        if slot == 0 {
            self.output = output;
        } else {
            self.extra_outputs[slot - 1] = output;
        }
    }
    fn has_entrance_space(&self, required: f64) -> bool {
        self.queue.space_excess(self.metric_length(), required) >= 0.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub frame: u64,
    pub blocks: u64,
    pub items: usize,
    pub segments: usize,
    pub junctions: usize,
    pub objects: usize,
    pub storage_blocks: usize,
    pub height: usize,
    pub initial: u64,
    pub produced: u64,
    pub consumed: u64,
    pub transferred: u64,
    pub removed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    AfterEdit,
    AfterSeed,
    AfterRequest,
    AfterReplacement,
    AfterReservation,
    AfterPlan,
    AfterMotion(usize),
    AfterCommit,
    FinalCheck,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    /// Actual device settlements. Published only by a successful frame.
    pub exchanges: Vec<Exchange>,
    /// Committed transport handoffs, independent of diagnostic capture.
    pub transfers: Vec<Transfer>,
    pub stats: Stats,
    pub work: Work,
    pub geometry: Work,
    pub planning: PlanningWork,
    pub edit: Option<EditResult>,
    pub centerline_edit: Option<CenterlineChangeSet>,
    pub edit_work: EditWork,
    pub success: bool,
    pub error: Option<Error>,
    pub edit_ns: u64,
    pub boundary_plan_ns: u64,
    pub motion_ns: u64,
    pub boundary_commit_ns: u64,
    pub stats_ns: u64,
    pub rollback_ns: u64,
    pub frame_total_ns: u64,
    pub before: Stats,
    pub topology_neighbors: u64,
    pub diagnostics: Vec<Diagnostic>,
    /// Shared confirmation records, retained only with capture_diagnostics.
    pub reservations: Vec<Reservation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub segment: SegmentId,
    pub slot: usize,
    pub item: ItemId,
    pub produced: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub source: SegmentId,
    pub output: usize,
    pub target: SegmentId,
    pub input: usize,
    pub item: ItemId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DepartureId {
    pub frame: u64,
    pub source: LogicalKey,
    pub ordinal: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestState {
    Proposed,
    Tentative,
    Rejected,
    Replaced,
}

#[derive(Clone)]
pub struct Reservation {
    pub id: DepartureId,
    pub item: Option<ItemId>,
    pub source: Option<SegmentId>,
    pub output_slot: Option<usize>,
    pub target: Output,
    pub attempt: usize,
    pub time: f64,
    profile: Option<motion_plan::Position>,
    speed: f64,
    dt: f64,
}
impl std::fmt::Debug for Reservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reservation")
            .field("id", &self.id)
            .field("item", &self.item)
            .field("source", &self.source)
            .field("output_slot", &self.output_slot)
            .field("target", &self.target)
            .field("attempt", &self.attempt)
            .field("time", &self.time)
            .finish()
    }
}
impl Reservation {
    /// Position relative to the source outlet (target entrance after transfer).
    pub fn position_at(&self, seconds: f64) -> Result<f64, Error> {
        if !seconds.is_finite() || seconds < 0.0 || seconds > self.dt {
            return Err(Error::InvalidConfig);
        }
        Ok(self.profile.as_ref().map_or(0.0, |p| {
            p.at(
                crate::item_queue::Distance::new(seconds * self.speed),
                &mut PlanningWork::default(),
            )
            .value()
        }))
    }
}
impl Frame {
    pub fn reservations_from(&self, source: SegmentId) -> impl Iterator<Item = &Reservation> {
        self.reservations
            .iter()
            .filter(move |r| r.source == Some(source))
    }
    pub fn reservations_into(&self, target: SegmentId) -> impl Iterator<Item = &Reservation> {
        self.reservations.iter().filter(
            move |r| matches!(r.target, Output::Downstream { segment, .. } if segment == target),
        )
    }
}

#[derive(Clone, Debug)]
pub enum Diagnostic {
    Request {
        id: DepartureId,
        attempt: usize,
        target: Output,
        state: RequestState,
    },
    Planned {
        segment: SegmentId,
        seed: bool,
    },
    Transfer {
        item: ItemId,
        from: SegmentId,
        to: Option<SegmentId>,
        time: f64,
    },
}

#[derive(Clone, Copy)]
enum MetricBoundary {
    Cut(crate::distance::Distance),
    Join {
        upstream: crate::distance::Distance,
        downstream: crate::distance::Distance,
    },
}

struct Transaction {
    nodes: Journal,
    geometry: Journal,
    retired: BTreeSet<SegmentId>,
    retired_neighbors: BTreeMap<SegmentId, BTreeSet<SegmentId>>,
    keys: VecDeque<LogicalKey>,
    neighbors: u64,
    lines: GeometryJournal,
    map_writes: usize,
    original: BTreeMap<SegmentId, Option<ObjectSummary>>,
    editing: bool,
    changed: bool,
    metric_boundary: Option<MetricBoundary>,
}
impl Transaction {
    fn save(&mut self, id: SegmentId, object: &Object) {
        self.changed = true;
        if self.editing {
            self.original
                .entry(id)
                .or_insert_with(|| object.active.then(|| ObjectSummary::of(object)));
        }
    }
}
#[derive(Clone, Copy)]
struct Scalars {
    stats: Stats,
    last_segment: u32,
    last_item: u64,
}

pub struct Simulator {
    config: Config,
    objects: BTreeMap<SegmentId, Object>,
    keys: BTreeMap<LogicalKey, SegmentId>,
    index: Index,
    grid: Grid,
    scalars: Scalars,
    item_limit: u64,
    last_attempt: Option<Frame>,
    capture: bool,
    heights: BTreeMap<usize, usize>,
    failure: Option<Error>,
    pub(crate) planning_cache: std::cell::RefCell<crate::planning_cache::Cache>,
    pub(crate) planning_buffers: std::rc::Rc<std::cell::RefCell<crate::motion_plan::Buffers>>,
    pub(crate) departure_pool: crate::segment::DeparturePool,
}
impl Simulator {
    pub fn new(config: Config) -> Result<Self, Error> {
        config.validate()?;
        Ok(Self {
            config,
            objects: BTreeMap::new(),
            keys: BTreeMap::new(),
            index: Index::default(),
            grid: Grid::default(),
            scalars: Scalars {
                stats: Stats::default(),
                last_segment: 0,
                last_item: 0,
            },
            item_limit: u64::MAX,
            last_attempt: None,
            capture: false,
            heights: BTreeMap::new(),
            failure: None,
            planning_cache: std::cell::RefCell::new(crate::planning_cache::Cache::default()),
            planning_buffers: std::rc::Rc::new(std::cell::RefCell::new(
                crate::motion_plan::Buffers::default(),
            )),
            departure_pool: crate::segment::DeparturePool::default(),
        })
    }
    pub fn config(&self) -> Config {
        self.config
    }
    /// Original error, retained until this simulator is discarded.
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
    fn ensure_running(&self) -> Result<(), Error> {
        if self.failure.is_some() {
            Err(Error::Stopped)
        } else {
            Ok(())
        }
    }
    pub fn set_merge_priorities(&mut self, id: SegmentId, levels: &[u32]) -> Result<(), Error> {
        self.ensure_running()?;
        let o = self.object(id)?;
        if !o.entry.is_merge() || levels.len() != o.input_count() {
            return Err(Error::InvalidConfig);
        }
        self.objects.get_mut(&id).unwrap().merge_levels = if levels.iter().all(|&v| v == 0) {
            std::rc::Rc::from([])
        } else {
            std::rc::Rc::from(levels)
        };
        self.sync_junction(id, None)?;
        self.planning_cache.get_mut().invalidate();
        Ok(())
    }
    pub fn stats(&self) -> Stats {
        self.scalars.stats
    }
    pub fn time(&self) -> f64 {
        self.stats().frame as f64 * self.config.dt
    }
    pub fn last_attempt(&self) -> Option<&Frame> {
        self.last_attempt.as_ref()
    }
    pub fn object(&self, id: SegmentId) -> Result<&Object, Error> {
        self.objects
            .get(&id)
            .filter(|o| o.active)
            .ok_or(Error::InvalidSegment)
    }
    pub fn active_ids(&self) -> impl Iterator<Item = SegmentId> + '_ {
        self.objects
            .iter()
            .filter(|(_, o)| o.active)
            .map(|(&id, _)| id)
    }
    pub fn segment_view(
        &self,
        id: SegmentId,
    ) -> Result<crate::segment_view::SegmentView<'_>, Error> {
        let o = self.object(id)?;
        Ok(crate::segment_view::SegmentView {
            queue: &o.queue,
            inputs: o.inputs,
            output: o.output,
            extra_outputs: o.extra_outputs,
            entry: o.entry,
            exit: o.exit,
            priority: o.priority,
            output_priority: o.output_priority,
            key: o.key,
            length: o.metric_length(),
            centerline: o.is_centerline() || matches!(o.geometry, SegmentGeometry::Metric { .. }),
            levels: o.merge_priorities(),
            hold: o.node_reservation(),
        })
    }
    pub(crate) fn logical_ids(&self) -> impl Iterator<Item = SegmentId> + '_ {
        self.keys.values().copied()
    }
    pub fn capture_diagnostics(&mut self, enabled: bool) {
        self.capture = enabled;
    }
    pub(crate) fn diagnostics_enabled(&self) -> bool {
        self.capture
    }
    fn segment_id(&mut self) -> Result<SegmentId, Error> {
        self.scalars.last_segment = self
            .scalars
            .last_segment
            .checked_add(1)
            .ok_or(Error::IdExhausted)?;
        Ok(SegmentId(self.scalars.last_segment))
    }
    fn item_id(&mut self) -> Result<ItemId, Error> {
        self.scalars.last_item = self
            .scalars
            .last_item
            .checked_add(1)
            .filter(|&id| id <= self.item_limit)
            .ok_or(Error::IdExhausted)?;
        Ok(ItemId(self.scalars.last_item))
    }
    /// Configuration of reserved ID ranges is allowed only in an empty instance.
    pub fn reserve_ids(&mut self, segments: u32, items: u64) -> Result<(), Error> {
        self.ensure_running()?;
        if !self.objects.is_empty() || self.stats().frame != 0 {
            return Err(Error::InvalidConfig);
        }
        self.scalars.last_segment = segments;
        self.scalars.last_item = items;
        Ok(())
    }
    pub fn add_segment(&mut self, length: u32, distances: &[f64]) -> Result<SegmentId, Error> {
        self.add_generated(length, distances.len(), |i| distances[i])
    }
    pub fn add_segment_with_key(
        &mut self,
        key: LogicalKey,
        length: u32,
        distances: &[f64],
    ) -> Result<SegmentId, Error> {
        self.add_generated_with_key(key, length, distances.len(), |i| distances[i])
    }
    /// Initialization only: commits each bounded chunk rather than keeping an
    /// initial-world-sized undo journal. The object is published after validation.
    pub fn add_generated(
        &mut self,
        length: u32,
        count: usize,
        distance: impl Fn(usize) -> f64,
    ) -> Result<SegmentId, Error> {
        let key = LogicalKey(self.scalars.last_segment as u128 + 1);
        self.add_generated_with_key(key, length, count, distance)
    }
    pub fn add_generated_with_key(
        &mut self,
        key: LogicalKey,
        length: u32,
        count: usize,
        distance: impl Fn(usize) -> f64,
    ) -> Result<SegmentId, Error> {
        self.ensure_running()?;
        if !self.grid.arms.is_empty() {
            return Err(Error::UnsupportedObject);
        }
        if self.keys.contains_key(&key) {
            return Err(Error::DuplicateKey);
        }
        if length == 0
            || length > 1 << 30
            || self.config.minimum > length as f64
            || self.config.speed * self.config.dt >= length as f64
            || (self.stats().items as u64)
                .checked_add(count as u64)
                .is_none_or(|n| n > 1 << 53)
        {
            return Err(Error::InvalidConfig);
        }
        let start = self.scalars;
        let id = self.segment_id()?;
        if self.scalars.last_item.checked_add(count as u64).is_none() {
            self.scalars = start;
            return Err(Error::IdExhausted);
        }
        // Validate all caller input before mutating the shared index.
        let mut distances = Vec::with_capacity(count);
        let mut sum = 0.0;
        for i in 0..count {
            let d = distance(i);
            if !d.is_finite() || d < 0.0 || (i > 0 && d < self.config.minimum) {
                self.scalars = start;
                return Err(Error::InsufficientSpace);
            }
            sum += d;
            distances.push(d);
        }
        if sum > length as f64 + tolerance(length as f64) {
            self.scalars = start;
            return Err(Error::InsufficientSpace);
        }
        let mut queue = ItemQueue::new(self.config.minimum);
        let staged_index = Index::default();
        for chunk in distances.chunks(64) {
            let mut journal = Journal::new(staged_index.clone());
            for &distance in chunk {
                // Distances were validated; IDs were preflighted.
                queue.push(self.item_id()?, distance, &mut journal)?;
            }
            queue.set_owner(id, &mut journal);
            journal.commit();
        }
        if queue.distance_sum() > length as f64 + tolerance(length as f64) {
            self.scalars = start;
            return Err(Error::Numerical);
        }
        if queue.space_excess(length as f64, 0.0) < 0.0 {
            self.scalars = start;
            return Err(Error::InsufficientSpace);
        }
        self.index.absorb(staged_index);
        self.objects
            .insert(id, Object::ordinary(length, queue, key));
        self.keys.insert(key, id);
        self.planning_cache.get_mut().invalidate();
        self.scalars.stats.initial += count as u64;
        if let Err(error) = self.collect_stats() {
            self.objects.remove(&id);
            self.keys.remove(&key);
            for offset in 0..count {
                self.index
                    .remove(ItemId(start.last_item + offset as u64 + 1));
            }
            self.scalars = start;
            return Err(error);
        }
        Ok(id)
    }
    pub fn set_input(&mut self, id: SegmentId, slot: usize, input: Input) -> Result<(), Error> {
        if self.object(id)?.is_centerline() {
            return Err(Error::UnsupportedObject);
        }
        self.set_input_derived(id, slot, input)
    }
    pub(crate) fn set_input_derived(
        &mut self,
        id: SegmentId,
        slot: usize,
        input: Input,
    ) -> Result<(), Error> {
        self.ensure_running()?;
        let object = self.object(id)?;
        if slot >= object.input_count() {
            return Err(Error::UnsupportedObject);
        }
        if object.inputs[slot].source().is_some() || input.source().is_some() {
            return Err(Error::OccupiedEndpoint);
        }
        if let Input::Producer { quota, .. } = input
            && (quota == 0 || quota > 64)
        {
            return Err(Error::InvalidConfig);
        }
        self.objects.get_mut(&id).unwrap().inputs[slot] = input;
        self.planning_cache.get_mut().invalidate();
        Ok(())
    }
    /// Initialization without advancing time. Geometry journals are committed
    /// in bounded chunks; identities are published only after the path is built.
    pub fn add_grid_path(&mut self, key: LogicalKey, cells: &[Cell]) -> Result<SegmentId, Error> {
        self.ensure_running()?;
        if !self.grid.arms.is_empty() {
            return Err(Error::UnsupportedObject);
        }
        self.validate_path(cells)?;
        if self.keys.contains_key(&key) {
            return Err(Error::DuplicateKey);
        }
        let before = self.scalars;
        let id = self.segment_id()?;
        let staged = Index::default();
        let mut path = ItemQueue::new(1.0);
        let first = self.grid.last_id;
        let result = (|| {
            for (chunk_index, chunk) in cells.chunks(256).enumerate() {
                let mut journal = Journal::new(staged.clone());
                for rank in 0..chunk.len() {
                    let cell = CellId(first + (chunk_index * 256 + rank) as u64 + 1);
                    with_geometry(|| path.push(ItemId(cell.0), 1.0, &mut journal))?;
                }
                with_geometry(|| path.set_owner(id, &mut journal));
                journal.commit();
            }
            Ok::<_, Error>(())
        })();
        if let Err(error) = result {
            self.scalars = before;
            return Err(error);
        }
        let mut object =
            Object::ordinary(cells.len() as u32, ItemQueue::new(self.config.minimum), key);
        object.entry = cells[0].entry_policy();
        object.exit = cells.last().unwrap().exit_policy();
        object.set_legacy_path(path);
        self.grid.index.absorb(staged);
        for (rank, &cell) in cells.iter().enumerate() {
            let cell_id = CellId(first + rank as u64 + 1);
            self.grid.cells.insert(cell_id, cell);
            self.grid.occupied.insert(cell.position, cell_id);
        }
        self.grid.last_id += cells.len() as u64;
        self.keys.insert(key, id);
        self.objects.insert(id, object);
        self.planning_cache.get_mut().invalidate();
        self.collect_stats()?;
        Ok(id)
    }
    pub fn set_output(&mut self, id: SegmentId, output: Output) -> Result<(), Error> {
        self.set_port_output(id, 0, output)
    }
    pub fn set_port_output(
        &mut self,
        id: SegmentId,
        slot: usize,
        output: Output,
    ) -> Result<(), Error> {
        self.ensure_running()?;
        if self.object(id)?.is_centerline() {
            return Err(Error::UnsupportedObject);
        }
        self.set_port_output_derived(id, slot, output)
    }
    pub(crate) fn set_port_output_derived(
        &mut self,
        id: SegmentId,
        slot: usize,
        output: Output,
    ) -> Result<(), Error> {
        self.ensure_running()?;
        if matches!(self.object(id)?.output_at(slot)?, Output::Downstream { .. })
            || matches!(output, Output::Downstream { .. })
        {
            return Err(Error::OccupiedEndpoint);
        }
        if let Output::Consumer { quota, .. } = output
            && (quota == 0 || quota > 64)
        {
            return Err(Error::InvalidConfig);
        }
        self.objects
            .get_mut(&id)
            .unwrap()
            .write_output(slot, output);
        self.planning_cache.get_mut().invalidate();
        Ok(())
    }
    pub fn link(
        &mut self,
        upstream: SegmentId,
        downstream: SegmentId,
        input: usize,
    ) -> Result<(), Error> {
        self.link_ports(upstream, 0, downstream, input)
    }
    pub fn link_ports(
        &mut self,
        upstream: SegmentId,
        output: usize,
        downstream: SegmentId,
        input: usize,
    ) -> Result<(), Error> {
        if self.object(upstream)?.is_centerline() || self.object(downstream)?.is_centerline() {
            return Err(Error::UnsupportedObject);
        }
        self.link_ports_derived(upstream, output, downstream, input)
    }
    pub(crate) fn link_ports_derived(
        &mut self,
        upstream: SegmentId,
        output: usize,
        downstream: SegmentId,
        input: usize,
    ) -> Result<(), Error> {
        self.ensure_running()?;
        let a = self.object(upstream)?;
        let b = self.object(downstream)?;
        if input >= b.input_count() {
            return Err(Error::UnsupportedObject);
        }
        if a.output_at(output)? != Output::Free || b.inputs[input] != Input::Free {
            return Err(Error::OccupiedEndpoint);
        }
        match (
            self.boundary_cell(upstream, false)?,
            self.boundary_cell(downstream, true)?,
        ) {
            (Some(a), Some(b)) => a.connects(output, b, input)?,
            (None, None) => (),
            _ => return Err(Error::InvalidCell),
        }
        if b.entry == EntryPolicy::Single
            && a.exit == ExitPolicy::Single
            && !b.queue.is_empty()
            && a.queue
                .translated_head_excess(b.queue.remaining_distance(b.metric_length()))
                .is_some_and(|gap| gap < 0.0)
        {
            return Err(Error::InsufficientSpace);
        }
        if upstream == downstream {
            return Err(Error::Cycle);
        }
        self.objects.get_mut(&upstream).unwrap().write_output(
            output,
            Output::Downstream {
                segment: downstream,
                input,
            },
        );
        self.objects.get_mut(&downstream).unwrap().inputs[input] =
            Input::upstream(upstream, output);
        self.planning_cache.get_mut().invalidate();
        Ok(())
    }
    pub fn set_policies(
        &mut self,
        id: SegmentId,
        entry: EntryPolicy,
        exit: ExitPolicy,
    ) -> Result<(), Error> {
        self.ensure_running()?;
        if (entry.is_merge() || exit.is_split())
            && (self.config.minimum > 1.0 || self.config.speed * self.config.dt >= 1.0)
        {
            return Err(Error::InvalidConfig);
        }
        let o = self.object(id)?;
        if let Some(path) = o.line_path() {
            let first = path.first().ok_or(Error::InvalidCell)?;
            let last = path.last().ok_or(Error::InvalidCell)?;
            let expected_entry = if first.incoming {
                EntryPolicy::Single
            } else {
                self.grid.cells[&first.cell].entry_policy()
            };
            let expected_exit = if last.incoming {
                self.grid.cells[&last.cell].exit_policy()
            } else {
                ExitPolicy::Single
            };
            if entry != expected_entry || exit != expected_exit {
                return Err(Error::InvalidCell);
            }
        }
        if let (Some(first), Some(last)) = (
            self.boundary_cell(id, true)?,
            self.boundary_cell(id, false)?,
        ) && (first.entry_policy() != entry || last.exit_policy() != exit)
        {
            return Err(Error::InvalidCell);
        }
        if entry.is_merge() && exit.is_split() && o.length() < 2 {
            return Err(Error::UnsupportedObject);
        }
        if o.inputs[entry.port_count()..]
            .iter()
            .any(|&input| input != Input::Free)
            || o.extra_outputs[exit.port_count() - 1..]
                .iter()
                .any(|&output| output != Output::Free)
        {
            return Err(Error::OccupiedEndpoint);
        }
        let o = self.objects.get_mut(&id).unwrap();
        o.entry = entry;
        o.exit = exit;
        o.priority = 0;
        o.merge_levels = std::rc::Rc::from([]);
        o.output_priority = 0;
        self.planning_cache.get_mut().invalidate();
        self.sync_junction(id, None)
    }
    pub fn locate(&self, id: ItemId) -> Result<(SegmentId, f64), Error> {
        let (owner, distance) = self.index.locate(id)?;
        Ok((owner, self.object(owner)?.metric_length() - distance))
    }
    pub fn cell_at(&self, position: Coord) -> Option<(CellId, &Cell)> {
        let id = *self.grid.occupied.get(&position)?;
        Some((id, &self.grid.cells[&id]))
    }
    /// Stable cell identity -> current segment and zero-based path rank.
    pub fn locate_cell(&self, id: CellId) -> Result<(SegmentId, usize), Error> {
        if let Some(&arm) = self.grid.selected.get(&id) {
            let at = self.grid.arm_index.locate(arm)?;
            let offset = usize::from(!self.line_path(at.segment)?.first().unwrap().arm.incoming);
            return Ok((at.segment, (at.rank + offset) / 2));
        }
        let (owner, rank) = with_geometry(|| self.grid.index.locate(ItemId(id.0)))
            .map_err(|_| Error::InvalidCell)?;
        self.object(owner)?;
        Ok((owner, rank as usize - 1))
    }
    pub fn grid_location(&self, item: ItemId) -> Result<GridLocation, Error> {
        let (owner, distance) = self.index.locate_compensated(item)?;
        let o = self.object(owner)?;
        if let Some(lines) = o.line_path() {
            let (position, rank) = Self::line_position(o, distance);
            let arm = lines.arm_at(rank)?.arm;
            let mut local = position;
            local.add(-(rank as f64 * 0.5));
            return Ok(GridLocation {
                cell: self.grid.occupied[&arm.position],
                position: arm.position,
                progress: if arm.incoming {
                    local.value()
                } else {
                    0.5 + local.value()
                },
            });
        }
        let path = o.legacy_path().ok_or(Error::InvalidCell)?;
        let (position, rank) = o.grid_position(distance);
        let cell = CellId(with_geometry(|| path.at(rank))?.0.0);
        let mut progress = position;
        progress.add(-(rank as f64));
        Ok(GridLocation {
            cell,
            position: self.grid.cells[&cell].position,
            progress: progress.value().clamp(0.0, 1.0),
        })
    }
    fn boundary_cell(&self, id: SegmentId, entrance: bool) -> Result<Option<Cell>, Error> {
        let o = self.object(id)?;
        o.legacy_path()
            .map(|path| {
                with_geometry(|| {
                    let rank = if entrance { 0 } else { path.len() - 1 };
                    Ok(self.grid.cells[&CellId(path.at(rank)?.0.0)])
                })
            })
            .transpose()
    }
    /// O(I log I) diagnostic export, never used for scheduling or statistics.
    pub fn export(&self) -> Result<Vec<(ItemId, SegmentId, f64)>, Error> {
        let mut result = Vec::with_capacity(self.stats().items);
        for (&id, object) in &self.objects {
            if !object.active {
                continue;
            }
            for i in 0..object.queue.len() {
                let item = object.queue.at(i)?.0;
                result.push((
                    item,
                    id,
                    object.metric_length() - object.queue.prefix_distance(i + 1)?,
                ));
            }
        }
        Ok(result)
    }
    fn collect_stats(&mut self) -> Result<(), Error> {
        let mut stats = self.scalars.stats;
        stats.blocks = 0;
        stats.items = 0;
        stats.segments = 0;
        stats.junctions = 0;
        stats.objects = 0;
        stats.storage_blocks = 0;
        stats.height = 0;
        self.heights.clear();
        for object in self.objects.values().filter(|o| o.active) {
            let sum = object.queue.distance_sum();
            if !sum.is_finite()
                || sum < 0.0
                || sum > object.metric_length() + tolerance(object.metric_length())
                || !object.queue.excess().is_finite()
                || object.queue.excess() < 0.0
            {
                return Err(Error::Numerical);
            }
            stats.blocks += object.length() as u64;
            stats.items += object.queue.len();
            stats.objects += 1;
            stats.segments += usize::from(object.kind == ObjectKind::Ordinary);
            stats.junctions += usize::from(object.kind == ObjectKind::Junction);
            stats.storage_blocks += object.queue.blocks();
            stats.height = stats.height.max(object.queue.height());
            *self.heights.entry(object.queue.height()).or_default() += 1;
        }
        if !self.grid.arms.is_empty() {
            stats.blocks = self.grid.cells.len() as u64;
        }
        if stats.items as u64 != stats.initial + stats.produced - stats.consumed - stats.removed {
            return Err(Error::Invariant);
        }
        self.scalars.stats = stats;
        Ok(())
    }
    pub fn validate(&self) -> Result<(), Error> {
        if self.objects.len() != self.stats().objects || self.index.len() != self.stats().items {
            return Err(Error::Invariant);
        }
        for (&id, o) in &self.objects {
            if self.keys.get(&o.key) != Some(&id) {
                return Err(Error::Invariant);
            }
            o.queue.validate()?;
            if let Some(path) = o.legacy_path() {
                path.validate()?;
                if path.len() != o.length() as usize {
                    return Err(Error::Invariant);
                }
                for rank in 0..path.len() {
                    let cell = CellId(path.at(rank)?.0.0);
                    if self.locate_cell(cell)? != (id, rank) {
                        return Err(Error::Invariant);
                    }
                    let record = self.grid.cells.get(&cell).ok_or(Error::Invariant)?;
                    record.validate()?;
                    if self.grid.occupied.get(&record.position) != Some(&cell) {
                        return Err(Error::Invariant);
                    }
                    if rank + 1 < path.len() {
                        let next = CellId(path.at(rank + 1)?.0.0);
                        record.connects(0, self.grid.cells[&next], 0)?;
                    }
                }
            }
            for i in 0..o.queue.len() {
                let item = o.queue.at(i)?.0;
                if self.index.locate(item)? != (id, o.queue.prefix_distance(i + 1)?) {
                    return Err(Error::Invariant);
                }
            }
            for (slot, input) in o.inputs.iter().enumerate() {
                if let Some((source, output)) = input.source()
                    && self.object(source)?.output_at(output)?
                        != (Output::Downstream {
                            segment: id,
                            input: slot,
                        })
                {
                    return Err(Error::Invariant);
                }
            }
            for output in 0..o.output_count() {
                if let Output::Downstream { segment, input } = o.output_at(output)?
                    && self.object(segment)?.inputs[input].source() != Some((id, output))
                {
                    return Err(Error::Invariant);
                }
            }
        }
        if self.grid.cells.len() != self.grid.occupied.len()
            || (self.grid.arms.is_empty() && self.grid.cells.len() != self.grid.index.len())
        {
            return Err(Error::Invariant);
        }
        if !self.grid.arms.is_empty() {
            self.validate_centerlines()?;
        }
        Ok(())
    }
    fn insert(&mut self, object: Object, tx: &mut Transaction) -> Result<SegmentId, Error> {
        if object.length() == 0
            || object.length() > 1 << 30
            || self.config.minimum > object.metric_length()
            || self.config.speed * self.config.dt >= object.metric_length()
        {
            return Err(Error::InvalidConfig);
        }
        let mut object = object;
        if let Some(key) = tx.keys.pop_front() {
            object.key = key;
        }
        if self.keys.contains_key(&object.key) {
            return Err(Error::DuplicateKey);
        }
        let id = self.segment_id()?;
        tx.original.insert(id, None);
        tx.changed = true;
        object.queue.set_owner(id, &mut tx.nodes);
        if let Some(path) = object.legacy_path_mut() {
            with_geometry(|| path.set_owner(id, &mut tx.geometry));
        }
        if let SegmentGeometry::Centerline(path) = &mut object.geometry {
            path.bind_owner(id, &mut tx.lines);
        }
        self.keys.insert(object.key, id);
        self.objects.insert(id, object);
        Ok(id)
    }
    fn retire(&mut self, id: SegmentId, tx: &mut Transaction) -> Result<Object, Error> {
        tx.save(id, self.object(id)?);
        let object = self.objects.remove(&id).ok_or(Error::InvalidSegment)?;
        let mut neighbors = BTreeSet::new();
        neighbors.extend(
            object
                .inputs
                .iter()
                .filter_map(|input| input.source().map(|(s, _)| s)),
        );
        for slot in 0..object.output_count() {
            if let Output::Downstream { segment, .. } = object.output_at(slot)? {
                neighbors.insert(segment);
            }
        }
        tx.retired_neighbors.insert(id, neighbors);
        self.keys.remove(&object.key);
        tx.retired.insert(id);
        Ok(object)
    }
    fn replace_links(
        &mut self,
        old: SegmentId,
        incoming: SegmentId,
        outgoing: SegmentId,
        tx: &mut Transaction,
    ) {
        let neighbors = tx.retired_neighbors.remove(&old).unwrap_or_default();
        for id in neighbors {
            tx.neighbors += 1;
            let Some(object) = self.objects.get_mut(&id) else {
                continue;
            };
            if !object.active {
                continue;
            }
            let change = object.inputs.iter().any(|i| i.source().is_some_and(|(s, _)| s == old))
                || (0..object.output_count()).any(|slot| matches!(object.output_at(slot), Ok(Output::Downstream {segment,..}) if segment==old));
            if change {
                tx.save(id, object);
                for input in &mut object.inputs {
                    if let Some((source, output)) = input.source()
                        && source == old
                    {
                        *input = Input::upstream(outgoing, output);
                    }
                }
                for output in 0..object.output_count() {
                    if let Output::Downstream { segment, input } = object.output_at(output).unwrap()
                        && segment == old
                    {
                        object.write_output(
                            output,
                            Output::Downstream {
                                segment: incoming,
                                input,
                            },
                        );
                    }
                }
            }
        }
    }
    fn split_queue(
        &self,
        queue: ItemQueue,
        length: f64,
        at: crate::distance::Distance,
        metric: bool,
        tx: &mut Transaction,
    ) -> Result<(ItemQueue, ItemQueue), Error> {
        let ordinal = if metric {
            queue.boundary_ordinal_compensated(length, at, &mut tx.nodes)?
        } else {
            queue.cut_ordinal(length, at.value(), &mut tx.nodes)?
        };
        let offset = if ordinal < queue.len() {
            Some(if metric {
                queue.prefix_compensated(ordinal)?.minus(
                    crate::distance::Distance::new(length)
                        .minus(crate::distance::Distance::new(at.value())),
                )
            } else {
                queue.prefix_offset(ordinal, length - at.value())?
            })
        } else {
            None
        };
        let (mut front, mut back) = queue.split_at(ordinal, &mut tx.nodes)?;
        if metric && !front.is_empty() {
            // Downstream coordinates start at the exact cut, even when its
            // binary64 segment length rounds to a different origin.
            front.shift_head_compensated(
                crate::distance::Distance::new(length - at.value())
                    .minus(crate::distance::Distance::new(length))
                    .combine(at),
                tolerance(length),
                &mut tx.nodes,
            )?;
        }
        if let Some(offset) = offset {
            back.shift_head_compensated(offset, tolerance(length), &mut tx.nodes)?;
        }
        Ok((front, back))
    }
    fn apply_edit(&mut self, edit: Edit, tx: &mut Transaction) -> Result<EditResult, Error> {
        match edit {
            Edit::PortOutput {
                segment,
                slot,
                output,
            } => {
                tx.save(segment, self.object(segment)?);
                self.set_port_output(segment, slot, output)?;
                Ok(EditResult::Rewired(segment))
            }
            Edit::PortInput {
                segment,
                slot,
                input,
            } => {
                tx.save(segment, self.object(segment)?);
                self.set_input(segment, slot, input)?;
                Ok(EditResult::Rewired(segment))
            }
            Edit::Policies {
                segment,
                entry,
                exit,
            } => {
                tx.save(segment, self.object(segment)?);
                self.set_policies(segment, entry, exit)?;
                Ok(EditResult::Rewired(segment))
            }
            Edit::LinkPorts {
                upstream,
                output,
                downstream,
                input,
            } => {
                tx.save(upstream, self.object(upstream)?);
                tx.save(downstream, self.object(downstream)?);
                tx.neighbors += 2;
                self.link_ports(upstream, output, downstream, input)?;
                Ok(EditResult::Rewired(upstream))
            }
            Edit::UnlinkPort { upstream, output } => {
                let Output::Downstream { segment, input } =
                    self.object(upstream)?.output_at(output)?
                else {
                    return Err(Error::OccupiedEndpoint);
                };
                tx.save(upstream, self.object(upstream)?);
                tx.save(segment, self.object(segment)?);
                tx.neighbors += 2;
                self.objects
                    .get_mut(&upstream)
                    .unwrap()
                    .write_output(output, Output::Free);
                self.objects.get_mut(&segment).unwrap().inputs[input] = Input::Free;
                Ok(EditResult::Rewired(upstream))
            }
            Edit::Output { segment, output } => {
                tx.save(segment, self.object(segment)?);
                self.set_output(segment, output)?;
                Ok(EditResult::Rewired(segment))
            }
            Edit::Link {
                upstream,
                downstream,
                input,
            } => {
                tx.save(upstream, self.object(upstream)?);
                tx.save(downstream, self.object(downstream)?);
                tx.neighbors += 2;
                self.link(upstream, downstream, input)?;
                Ok(EditResult::Rewired(upstream))
            }
            Edit::Unlink { upstream } => {
                let Output::Downstream { segment, input } = self.object(upstream)?.output else {
                    return Err(Error::OccupiedEndpoint);
                };
                tx.save(upstream, self.object(upstream)?);
                tx.save(segment, self.object(segment)?);
                tx.neighbors += 2;
                self.objects.get_mut(&upstream).unwrap().output = Output::Free;
                self.objects.get_mut(&segment).unwrap().inputs[input] = Input::Free;
                Ok(EditResult::Rewired(upstream))
            }
            Edit::Cut { segment, at } => {
                let old = self.object(segment)?;
                let metric = matches!(old.geometry, SegmentGeometry::Metric { .. });
                let cut = match tx.metric_boundary {
                    Some(MetricBoundary::Cut(cut)) => cut,
                    _ => crate::distance::Distance::new(at),
                };
                let at = cut.value();
                if old.kind != ObjectKind::Ordinary {
                    return Err(Error::UnsupportedObject);
                }
                if !at.is_finite()
                    || (!metric && at.fract() != 0.0)
                    || at <= 0.0
                    || at >= old.metric_length()
                {
                    return Err(Error::InvalidCut);
                }
                for length in [at, old.metric_length() - at] {
                    if self.config.minimum > length || self.config.speed * self.config.dt >= length
                    {
                        return Err(Error::InvalidConfig);
                    }
                }
                let mut seen = BTreeSet::new();
                for &key in &tx.keys {
                    if !seen.insert(key) || self.keys.get(&key).is_some_and(|&id| id != segment) {
                        return Err(Error::DuplicateKey);
                    }
                }
                if self.scalars.last_segment.checked_add(2).is_none() {
                    return Err(Error::IdExhausted);
                }
                if metric {
                    let length = old.metric_length();
                    let downstream_length = length - at;
                    let ordinal =
                        old.queue
                            .boundary_ordinal_compensated(length, cut, &mut tx.nodes)?;
                    let front_shift = crate::distance::Distance::new(downstream_length)
                        .minus(crate::distance::Distance::new(length))
                        .combine(cut);
                    let back_shift = crate::distance::Distance::new(at)
                        .minus(crate::distance::Distance::new(length));
                    if ordinal > 0
                        && (old
                            .queue
                            .prefix_compensated(1)?
                            .combine(front_shift)
                            .cmp(crate::distance::Distance::default())
                            .is_lt()
                            || old
                                .queue
                                .prefix_compensated(ordinal)?
                                .combine(front_shift)
                                .cmp(crate::distance::Distance::new(downstream_length))
                                .is_gt())
                        || ordinal < old.queue.len()
                            && (old
                                .queue
                                .prefix_compensated(ordinal + 1)?
                                .combine(back_shift)
                                .cmp(crate::distance::Distance::default())
                                .is_lt()
                                || old
                                    .queue
                                    .prefix_compensated(old.queue.len())?
                                    .combine(back_shift)
                                    .cmp(crate::distance::Distance::new(at))
                                    .is_gt())
                    {
                        return Err(Error::InsufficientSpace);
                    }
                }
                let mut old = self.retire(segment, tx)?;
                let length = old.metric_length();
                let path = old.take_legacy_path();
                let (front, back) = self.split_queue(old.queue, length, cut, metric, tx)?;
                let mut up = Object::ordinary(at.ceil() as u32, back, old.key.child(1));
                up.inputs = old.inputs;
                up.entry = old.entry;
                up.priority = old.priority;
                up.merge_levels = old.merge_levels;
                let mut down =
                    Object::ordinary((length - at).ceil() as u32, front, old.key.child(2));
                if metric {
                    up.geometry = SegmentGeometry::Metric { length: at };
                    down.geometry = SegmentGeometry::Metric {
                        length: length - at,
                    };
                }
                down.output = old.output;
                down.exit = old.exit;
                down.extra_outputs = old.extra_outputs;
                down.output_priority = old.output_priority;
                if let Some(path) = path {
                    let (up_path, down_path) =
                        with_geometry(|| path.split_at(at as usize, &mut tx.geometry))?;
                    up.set_legacy_path(up_path);
                    down.set_legacy_path(down_path);
                }
                let upstream = self.insert(up, tx)?;
                let downstream = self.insert(down, tx)?;
                self.replace_links(segment, upstream, downstream, tx);
                Ok(EditResult::Cut {
                    upstream,
                    downstream,
                })
            }
            Edit::Connect {
                upstream,
                downstream,
            } => {
                let up = self.object(upstream)?;
                let down = self.object(downstream)?;
                let metric = matches!(up.geometry, SegmentGeometry::Metric { .. });
                if metric != matches!(down.geometry, SegmentGeometry::Metric { .. }) {
                    return Err(Error::UnsupportedObject);
                }
                if up.kind != ObjectKind::Ordinary || down.kind != ObjectKind::Ordinary {
                    return Err(Error::UnsupportedObject);
                }
                if up.exit != ExitPolicy::Single || down.entry != EntryPolicy::Single {
                    return Err(Error::UnsupportedObject);
                }
                match (
                    self.boundary_cell(upstream, false)?,
                    self.boundary_cell(downstream, true)?,
                ) {
                    (Some(a), Some(b)) => a.connects(0, b, 0)?,
                    (None, None) => (),
                    _ => return Err(Error::InvalidCell),
                }
                if up.output != Output::Free || down.inputs[0] != Input::Free {
                    return Err(Error::OccupiedEndpoint);
                }
                if upstream == downstream
                    || up.inputs.iter().any(|input| {
                        input.source().is_some_and(|(source, _)| source == downstream)
                    })
                    || (0..down.output_count()).any(|slot| {
                        matches!(down.output_at(slot), Ok(Output::Downstream { segment, .. }) if segment == upstream)
                    })
                {
                    return Err(Error::Cycle);
                }
                let (up_length, down_length) = match tx.metric_boundary {
                    Some(MetricBoundary::Join {
                        upstream,
                        downstream,
                    }) => (upstream, downstream),
                    _ => (
                        crate::distance::Distance::new(up.metric_length()),
                        crate::distance::Distance::new(down.metric_length()),
                    ),
                };
                let metric_length = up_length.combine(down_length).value();
                let front_shift = crate::distance::Distance::new(metric_length)
                    .minus(up_length)
                    .minus(crate::distance::Distance::new(down.metric_length()));
                if metric_length > (1u64 << 30) as f64
                    || (metric
                        && up.entry.is_merge()
                        && down.exit.is_split()
                        && metric_length < 2.0)
                {
                    return Err(Error::InvalidConfig);
                }
                let length = metric_length.ceil() as u32;
                let up_shift = crate::distance::Distance::new(metric_length)
                    .minus(crate::distance::Distance::new(up.metric_length()));
                let front_total = if down.queue.is_empty() {
                    crate::distance::Distance::default()
                } else {
                    down.queue
                        .prefix_compensated(down.queue.len())?
                        .combine(front_shift)
                };
                let offset = up_shift.minus(front_total);
                if !down.queue.is_empty()
                    && down
                        .queue
                        .prefix_compensated(1)?
                        .combine(front_shift)
                        .cmp(crate::distance::Distance::default())
                        .is_lt()
                {
                    return Err(Error::InsufficientSpace);
                }
                if !up.queue.is_empty()
                    && up
                        .queue
                        .prefix_compensated(up.queue.len())?
                        .combine(up_shift)
                        .cmp(crate::distance::Distance::new(metric_length))
                        .is_gt()
                    || front_total
                        .cmp(crate::distance::Distance::new(metric_length))
                        .is_gt()
                {
                    return Err(Error::InsufficientSpace);
                }
                let seam_excess = up.queue.translated_head_excess(offset);
                if !down.queue.is_empty() && seam_excess.is_some_and(|excess| excess < 0.0) {
                    return Err(Error::InsufficientSpace);
                }
                let mut up = self.retire(upstream, tx)?;
                let mut down = self.retire(downstream, tx)?;
                if metric && !down.queue.is_empty() {
                    down.queue.shift_head_compensated(
                        front_shift,
                        tolerance(metric_length),
                        &mut tx.nodes,
                    )?;
                }
                let geometry = match (up.take_legacy_path(), down.take_legacy_path()) {
                    (Some(a), Some(b)) => {
                        Some(with_geometry(|| ItemQueue::join(a, b, &mut tx.geometry))?)
                    }
                    (None, None) => None,
                    _ => return Err(Error::InvalidCell),
                };
                if seam_excess.is_some() {
                    up.queue.shift_head_compensated(
                        offset,
                        tolerance(length as f64),
                        &mut tx.nodes,
                    )?;
                }
                let queue = ItemQueue::join(down.queue, up.queue, &mut tx.nodes)?;
                let mut object = Object::ordinary(length, queue, up.key.child(down.key.0));
                if metric {
                    object.geometry = SegmentGeometry::Metric {
                        length: metric_length,
                    };
                }
                object.inputs = up.inputs;
                object.entry = up.entry;
                object.priority = up.priority;
                object.merge_levels = up.merge_levels;
                object.output = down.output;
                object.exit = down.exit;
                object.extra_outputs = down.extra_outputs;
                object.output_priority = down.output_priority;
                if let Some(path) = geometry {
                    object.set_legacy_path(path);
                }
                let id = self.insert(object, tx)?;
                self.replace_links(upstream, id, id, tx);
                self.replace_links(downstream, id, id, tx);
                Ok(EditResult::Connected(id))
            }
            Edit::Junction { segment, at, side } => self.create_junction(segment, at, side, tx),
            Edit::JunctionInput { node, slot, input } => {
                let object = self.object(node)?;
                if object.kind != ObjectKind::Junction || slot > 1 {
                    return Err(Error::UnsupportedObject);
                }
                if let Input::Producer { quota, .. } = input
                    && (quota == 0 || quota > 64)
                {
                    return Err(Error::InvalidConfig);
                }
                let old = object.inputs[slot];
                if old == input {
                    return Ok(EditResult::Rewired(node));
                }
                if let Input::Upstream(source) = input {
                    if self.object(source)?.output != Output::Free {
                        return Err(Error::OccupiedEndpoint);
                    }
                    if source == node {
                        return Err(Error::Cycle);
                    }
                }
                if let Input::Upstream(source) = old {
                    tx.neighbors += 1;
                    let object = self.objects.get_mut(&source).ok_or(Error::Invariant)?;
                    tx.save(source, object);
                    object.output = Output::Free;
                }
                if let Input::Upstream(source) = input {
                    tx.neighbors += 1;
                    let object = self.objects.get_mut(&source).ok_or(Error::Invariant)?;
                    tx.save(source, object);
                    object.output = Output::Downstream {
                        segment: node,
                        input: slot,
                    };
                }
                let object = self.objects.get_mut(&node).unwrap();
                tx.save(node, object);
                object.inputs[slot] = input;
                Ok(EditResult::Rewired(node))
            }
        }
    }
    fn validate_path(&self, cells: &[Cell]) -> Result<(), Error> {
        if cells.is_empty()
            || cells.len() > (1 << 30)
            || self.config.minimum > 1.0
            || self.config.speed * self.config.dt >= 1.0
        {
            return Err(Error::InvalidConfig);
        }
        let mut occupied = BTreeSet::new();
        for (rank, &cell) in cells.iter().enumerate() {
            cell.validate()?;
            if self.grid.occupied.contains_key(&cell.position) || !occupied.insert(cell.position) {
                return Err(Error::OccupiedCell);
            }
            if (rank != 0 && cell.is_merge()) || (rank + 1 != cells.len() && cell.is_split()) {
                return Err(Error::InvalidCell);
            }
            if let Some(&next) = cells.get(rank + 1) {
                cell.connects(0, next, 0)?;
            }
        }
        self.grid
            .last_id
            .checked_add(cells.len() as u64)
            .ok_or(Error::IdExhausted)?;
        Ok(())
    }
    fn apply_grid_edit(
        &mut self,
        edit: GridEdit,
        tx: &mut Transaction,
    ) -> Result<EditResult, Error> {
        match edit {
            GridEdit::DeleteCell { cell } => {
                let (owner, rank) = self.locate_cell(cell)?;
                let mut selected = owner;
                let mut upstream = None;
                let mut downstream = None;
                if rank > 0 {
                    let EditResult::Cut {
                        upstream: up,
                        downstream: down,
                    } = self.apply_edit(
                        Edit::Cut {
                            segment: selected,
                            at: rank as f64,
                        },
                        tx,
                    )?
                    else {
                        return Err(Error::Invariant);
                    };
                    upstream = Some(up);
                    selected = down;
                }
                if self.object(selected)?.length() > 1 {
                    let EditResult::Cut {
                        upstream: up,
                        downstream: down,
                    } = self.apply_edit(
                        Edit::Cut {
                            segment: selected,
                            at: 1.0,
                        },
                        tx,
                    )?
                    else {
                        return Err(Error::Invariant);
                    };
                    selected = up;
                    downstream = Some(down);
                }
                self.apply_grid_edit(GridEdit::Delete { segment: selected }, tx)?;
                Ok(EditResult::CellDeleted {
                    cell,
                    upstream,
                    downstream,
                })
            }
            GridEdit::Replace { cell, device } => {
                device.validate()?;
                let (owner, rank) = self.locate_cell(cell)?;
                let old = self.grid.cells[&cell];
                if old.position != device.position {
                    return Err(Error::InvalidCell);
                }
                // Primary routes and occupied external ports must remain valid.
                // Adding a side port never connects an undeclared neighbor.
                if rank > 0 {
                    let path = self
                        .object(owner)?
                        .legacy_path()
                        .ok_or(Error::InvalidCell)?;
                    let previous = CellId(with_geometry(|| path.at(rank - 1))?.0.0);
                    self.grid.cells[&previous].connects(0, device, 0)?;
                } else {
                    for slot in 0..self.object(owner)?.input_count() {
                        let input = self.object(owner)?.inputs[slot];
                        if input != Input::Free && old.inputs[slot] != device.inputs[slot] {
                            return Err(Error::OccupiedEndpoint);
                        }
                    }
                }
                if rank + 1 < self.object(owner)?.length() as usize {
                    let path = self
                        .object(owner)?
                        .legacy_path()
                        .ok_or(Error::InvalidCell)?;
                    let next = CellId(with_geometry(|| path.at(rank + 1))?.0.0);
                    device.connects(0, self.grid.cells[&next], 0)?;
                } else {
                    for slot in 0..self.object(owner)?.output_count() {
                        if self.object(owner)?.output_at(slot)? != Output::Free
                            && old.outputs[slot] != device.outputs[slot]
                        {
                            return Err(Error::OccupiedEndpoint);
                        }
                    }
                }
                let mut selected = owner;
                if device.is_merge() && rank > 0 {
                    let EditResult::Cut {
                        upstream,
                        downstream,
                    } = self.apply_edit(
                        Edit::Cut {
                            segment: selected,
                            at: rank as f64,
                        },
                        tx,
                    )?
                    else {
                        return Err(Error::Invariant);
                    };
                    // Switch to the entry gate before linking, so independent
                    // approach queues do not acquire a transparent seam check.
                    self.objects.get_mut(&downstream).unwrap().entry = device.entry_policy();
                    self.apply_edit(
                        Edit::Link {
                            upstream,
                            downstream,
                            input: 0,
                        },
                        tx,
                    )?;
                    selected = downstream;
                } else if device.is_split() && rank + 1 < self.object(owner)?.length() as usize {
                    let EditResult::Cut {
                        upstream,
                        downstream,
                    } = self.apply_edit(
                        Edit::Cut {
                            segment: selected,
                            at: (rank + 1) as f64,
                        },
                        tx,
                    )?
                    else {
                        return Err(Error::Invariant);
                    };
                    self.objects.get_mut(&upstream).unwrap().exit = device.exit_policy();
                    self.apply_edit(
                        Edit::Link {
                            upstream,
                            downstream,
                            input: 0,
                        },
                        tx,
                    )?;
                    selected = upstream;
                }
                self.grid.cells.insert(cell, device);
                let o = self.object(selected)?;
                let entry = self.boundary_cell(selected, true)?.unwrap().entry_policy();
                let exit = self.boundary_cell(selected, false)?.unwrap().exit_policy();
                tx.save(selected, o);
                self.set_policies(selected, entry, exit)?;
                Ok(EditResult::Rewired(selected))
            }
            GridEdit::InputAt { cell, slot, input } => {
                let (mut segment, rank) = self.locate_cell(cell)?;
                if rank > 0 {
                    let EditResult::Cut { downstream, .. } = self.apply_edit(
                        Edit::Cut {
                            segment,
                            at: rank as f64,
                        },
                        tx,
                    )?
                    else {
                        return Err(Error::Invariant);
                    };
                    segment = downstream;
                }
                self.apply_edit(
                    Edit::PortInput {
                        segment,
                        slot,
                        input,
                    },
                    tx,
                )
            }
            GridEdit::OutputAt { cell, slot, output } => {
                let (mut segment, rank) = self.locate_cell(cell)?;
                if rank + 1 < self.object(segment)?.length() as usize {
                    let EditResult::Cut { upstream, .. } = self.apply_edit(
                        Edit::Cut {
                            segment,
                            at: (rank + 1) as f64,
                        },
                        tx,
                    )?
                    else {
                        return Err(Error::Invariant);
                    };
                    segment = upstream;
                }
                self.apply_edit(
                    Edit::PortOutput {
                        segment,
                        slot,
                        output,
                    },
                    tx,
                )
            }
            GridEdit::Create { key, cells } => {
                self.validate_path(&cells)?;
                let mut path = ItemQueue::new(1.0);
                for &cell in &cells {
                    self.grid.last_id += 1;
                    let id = CellId(self.grid.last_id);
                    self.grid.cells.insert(id, cell);
                    self.grid.occupied.insert(cell.position, id);
                    with_geometry(|| path.push(ItemId(id.0), 1.0, &mut tx.geometry))?;
                }
                let mut object =
                    Object::ordinary(cells.len() as u32, ItemQueue::new(self.config.minimum), key);
                object.entry = cells[0].entry_policy();
                object.exit = cells.last().unwrap().exit_policy();
                object.set_legacy_path(path);
                let id = self.insert(object, tx)?;
                Ok(EditResult::Created(id))
            }
            GridEdit::Clear { segment } => {
                let o = self
                    .objects
                    .get_mut(&segment)
                    .filter(|o| o.active)
                    .ok_or(Error::InvalidSegment)?;
                tx.save(segment, o);
                self.scalars.stats.removed += o.queue.len() as u64;
                o.queue.clear(&mut tx.nodes);
                Ok(EditResult::Cleared(segment))
            }
            GridEdit::Delete { segment } => {
                let old = self.object(segment)?;
                let inputs = old.inputs;
                let outputs: Vec<_> = (0..old.output_count())
                    .map(|slot| old.output_at(slot).unwrap())
                    .collect();
                for input in inputs {
                    if let Some((source, output)) = input.source() {
                        let o = self.objects.get_mut(&source).ok_or(Error::Invariant)?;
                        tx.save(source, o);
                        o.write_output(output, Output::Free);
                        tx.neighbors += 1;
                    }
                }
                for output in outputs {
                    if let Output::Downstream {
                        segment: target,
                        input,
                    } = output
                    {
                        let o = self.objects.get_mut(&target).ok_or(Error::Invariant)?;
                        tx.save(target, o);
                        o.inputs[input] = Input::Free;
                        tx.neighbors += 1;
                    }
                }
                let mut old = self.retire(segment, tx)?;
                self.scalars.stats.removed += old.queue.len() as u64;
                old.queue.clear(&mut tx.nodes);
                if let Some(mut path) = old.take_legacy_path() {
                    with_geometry(|| {
                        path.clear_with(&mut tx.geometry, |item| {
                            let id = CellId(item.0);
                            let cell = self.grid.cells.remove(&id).expect("indexed cell");
                            self.grid.occupied.remove(&cell.position);
                        })
                    });
                }
                Ok(EditResult::Deleted(segment))
            }
            GridEdit::Insert { segment, position } => {
                let o = self.object(segment)?;
                if !position.is_finite() || position < 0.0 || position > o.metric_length() {
                    return Err(Error::InsufficientSpace);
                }
                let distance = crate::item_queue::Distance::new(o.metric_length())
                    .minus(crate::item_queue::Distance::new(position));
                let ordinal = o
                    .queue
                    .cut_ordinal(o.metric_length(), position, &mut tx.nodes)?;
                let before = if ordinal == 0 {
                    crate::item_queue::Distance::default()
                } else {
                    o.queue.prefix_compensated(ordinal)?
                };
                let after = if ordinal < o.queue.len() {
                    Some(o.queue.prefix_compensated(ordinal + 1)?)
                } else {
                    None
                };
                let gap = distance.minus(before);
                if (ordinal > 0
                    && gap
                        .cmp(crate::item_queue::Distance::new(self.config.minimum))
                        .is_lt())
                    || after.is_some_and(|a| {
                        a.minus(distance)
                            .cmp(crate::item_queue::Distance::new(self.config.minimum))
                            .is_lt()
                    })
                {
                    return Err(Error::InsufficientSpace);
                }
                let item = self.item_id()?;
                let o = self.objects.get_mut(&segment).unwrap();
                tx.save(segment, o);
                let queue = std::mem::replace(&mut o.queue, ItemQueue::new(self.config.minimum));
                let (mut front, mut back) = queue.split_at(ordinal, &mut tx.nodes)?;
                front.push_compensated(item, gap, &mut tx.nodes)?;
                if let Some(after) = after {
                    back.set_head_compensated(after.minus(distance), &mut tx.nodes)?;
                }
                o.queue = ItemQueue::join(front, back, &mut tx.nodes)?;
                o.queue.set_owner(segment, &mut tx.nodes);
                self.scalars.stats.initial += 1;
                Ok(EditResult::Inserted { segment, item })
            }
        }
    }
    fn create_junction(
        &mut self,
        segment: SegmentId,
        at: f64,
        side: Option<SegmentId>,
        tx: &mut Transaction,
    ) -> Result<EditResult, Error> {
        if self.config.minimum > 1.0 || self.config.speed * self.config.dt >= 1.0 {
            return Err(Error::InvalidConfig);
        }
        let old = self.object(segment)?;
        if old.legacy_path().is_some() || old.is_centerline() {
            return Err(Error::UnsupportedObject);
        }
        if old.kind != ObjectKind::Ordinary {
            return Err(Error::UnsupportedObject);
        }
        let c = crate::junction::validate_cell(old.length(), at)?;
        if let Some(side) = side {
            if self.object(side)?.output != Output::Free {
                return Err(Error::OccupiedEndpoint);
            }
            if side == segment {
                return Err(Error::Cycle);
            }
        }
        let old = self.retire(segment, tx)?;
        let length = old.length();
        let (cell, back) = if c > 0 {
            let (cell, back) = self.split_queue(
                old.queue,
                length as f64,
                crate::distance::Distance::new(c as f64),
                false,
                tx,
            )?;
            (cell, Some(back))
        } else {
            (old.queue, None)
        };
        let mut object = Object::ordinary(length - c, cell, old.key.child(3));
        object.kind = ObjectKind::Junction;
        object.entry = EntryPolicy::Merge;
        if back.is_none() {
            object.inputs[0] = old.inputs[0];
        }
        object.output = old.output;
        object.exit = old.exit;
        object.extra_outputs = old.extra_outputs;
        object.output_priority = old.output_priority;
        let node = self.insert(object, tx)?;
        let upstream = if let Some(queue) = back {
            let mut object = Object::ordinary(c, queue, old.key.child(1));
            object.inputs = old.inputs;
            object.output = Output::Downstream {
                segment: node,
                input: 0,
            };
            let id = self.insert(object, tx)?;
            self.objects.get_mut(&node).unwrap().inputs[0] = Input::Upstream(id);
            Some(id)
        } else {
            None
        };
        let downstream = None;
        self.replace_links(segment, upstream.unwrap_or(node), node, tx);
        if let Some(side) = side {
            let object = self.objects.get_mut(&side).unwrap();
            tx.save(side, object);
            object.output = Output::Downstream {
                segment: node,
                input: 1,
            };
            self.objects.get_mut(&node).unwrap().inputs[1] = Input::Upstream(side);
        }
        Ok(EditResult::Junction {
            node,
            upstream,
            downstream,
        })
    }
    fn execute(
        &mut self,
        edit: Option<Edit>,
        grid_edit: Option<GridEdit>,
        fault: Option<Fault>,
        tx: &mut Transaction,
        frame: &mut Frame,
    ) -> Result<(), Error> {
        if !self.grid.arms.is_empty() && (edit.is_some() || grid_edit.is_some()) {
            return Err(Error::UnsupportedObject);
        }
        let t = Instant::now();
        let grid_result = grid_edit
            .map(|edit| self.apply_grid_edit(edit, tx))
            .transpose();
        frame.edit = grid_result?;
        let result = edit.map(|edit| self.apply_edit(edit, tx)).transpose();
        frame.edit_ns = elapsed(t);
        if let Some(result) = result? {
            frame.edit = Some(result);
        }
        if !tx.keys.is_empty() {
            return Err(Error::InvalidConfig);
        }
        if fault == Some(Fault::AfterEdit) {
            return Err(Error::Injected);
        }
        tx.editing = false;
        let t = Instant::now();
        self.prepare_center_holds(tx)?;
        let result = motion_plan::plan(self, fault, &mut frame.planning);
        frame.boundary_plan_ns = elapsed(t);
        let plan = result?;
        frame.diagnostics = plan.diagnostics.clone();
        if self.capture {
            for planned in &plan.objects {
                for (ordinal, event) in planned.motion.departures.iter().enumerate() {
                    frame.reservations.push(Reservation {
                        id: DepartureId {
                            frame: self.stats().frame + 1,
                            source: self.object(planned.id)?.key,
                            ordinal,
                        },
                        item: Some(event.item),
                        source: Some(planned.id),
                        output_slot: Some(event.output_slot),
                        target: event.target,
                        attempt: event.attempt,
                        time: if self.config.speed == 0.0 {
                            0.0
                        } else {
                            event.time.value() / self.config.speed
                        },
                        profile: Some(event.profile.clone()),
                        speed: self.config.speed,
                        dt: self.config.dt,
                    });
                }
                if let Some(slot) = planned.producer_slot {
                    frame.reservations.push(Reservation {
                        id: DepartureId {
                            frame: self.stats().frame + 1,
                            source: self.object(planned.id)?.key,
                            ordinal: 2 + slot,
                        },
                        item: None,
                        source: None,
                        output_slot: None,
                        target: Output::Downstream {
                            segment: planned.id,
                            input: slot,
                        },
                        attempt: 1,
                        time: self.config.dt,
                        profile: None,
                        speed: self.config.speed,
                        dt: self.config.dt,
                    });
                }
            }
        }
        if fault == Some(Fault::AfterPlan) {
            return Err(Error::Injected);
        }
        let ports = self.planning_cache.borrow().ports();
        frame.planning = plan.work;
        frame.boundary_plan_ns = elapsed(t);
        let t = Instant::now();
        let mut motion_result = Ok(());
        for (number, planned) in plan.objects.iter().enumerate() {
            let id = planned.id;
            let o = self.objects.get_mut(&id).unwrap();
            tx.save(id, o);
            if let Err(e) = apply_motion(
                &mut o.queue,
                &planned.motion,
                crate::item_queue::Distance::new(self.config.speed * self.config.dt),
                &mut tx.nodes,
                &mut frame.planning,
            ) {
                motion_result = Err(e);
                break;
            }
            o.queue.set_owner(id, &mut tx.nodes);
            if !planned.motion.departures.is_empty()
                || planned.motion.anchor.as_ref().is_some_and(|p| {
                    p.curve
                        .end()
                        .cmp(crate::item_queue::Distance::default())
                        .is_gt()
                })
                || planned.motion.tail.as_ref().is_some_and(|p| {
                    p.curve
                        .end()
                        .cmp(crate::item_queue::Distance::default())
                        .is_gt()
                })
            {
                self.planning_cache.get_mut().changed_slot(planned.slot);
            }
            if fault == Some(Fault::AfterMotion(number + 1)) {
                motion_result = Err(Error::Injected);
                break;
            }
        }
        frame.motion_ns = elapsed(t);
        motion_result?;
        let t = Instant::now();
        let result = (|| {
            for planned in &plan.objects {
                for event in &planned.motion.departures {
                    let item = event.item;
                    match event.target {
                        Output::Consumer { .. } => {
                            self.scalars.stats.consumed += 1;
                            frame.exchanges.push(Exchange {
                                segment: planned.id,
                                slot: event.output_slot,
                                item,
                                produced: false,
                            });
                        }
                        Output::Downstream { segment, input } => {
                            let o = self.objects.get_mut(&segment).ok_or(Error::Invariant)?;
                            tx.save(segment, o);
                            let distance = o
                                .queue
                                .remaining_distance(o.metric_length())
                                .minus(event.profile.end());
                            o.queue.push_compensated(item, distance, &mut tx.nodes)?;
                            o.queue.set_owner(segment, &mut tx.nodes);
                            self.planning_cache.get_mut().changed(segment);
                            let target_slot = ports[planned.slot].outputs[event.output_slot]
                                .ok_or(Error::Invariant)?;
                            if let Some(slot) = plan.objects[target_slot].winner {
                                o.priority = (slot + 1) % o.input_count();
                            }
                            self.scalars.stats.transferred += 1;
                            frame.transfers.push(Transfer {
                                source: planned.id,
                                output: event.output_slot,
                                target: segment,
                                input,
                                item,
                            });
                        }
                        _ => return Err(Error::Invariant),
                    }
                    let source = self.objects.get_mut(&planned.id).ok_or(Error::Invariant)?;
                    if source.exit.is_split() {
                        source.output_priority = (event.output_slot + 1) % source.output_count();
                    }
                }
            }
            for planned in &plan.objects {
                let id = planned.id;
                let o = self.object(id)?;
                let quota = if o.entry.is_merge() {
                    usize::from(planned.producer_slot.is_some())
                } else {
                    match o.inputs[0] {
                        Input::Producer {
                            enabled: true,
                            quota,
                        } => quota,
                        _ => 0,
                    }
                };
                for _ in 0..quota {
                    if !self.object(id)?.has_entrance_space(self.config.minimum) {
                        break;
                    }
                    let item = self.item_id()?;
                    let o = self.objects.get_mut(&id).unwrap();
                    tx.save(id, o);
                    let distance = if matches!(o.geometry, SegmentGeometry::Metric { .. }) {
                        o.queue.remaining_distance(o.metric_length())
                    } else if o.queue.is_empty() {
                        crate::distance::Distance::new(o.metric_length())
                    } else {
                        crate::distance::Distance::new(self.config.minimum)
                    };
                    o.queue.push_compensated(item, distance, &mut tx.nodes)?;
                    o.queue.set_owner(id, &mut tx.nodes);
                    self.planning_cache.get_mut().changed(id);
                    if let Some(slot) = planned.winner {
                        o.priority = (slot + 1) % o.input_count();
                    }
                    self.scalars.stats.produced += 1;
                    frame.exchanges.push(Exchange {
                        segment: id,
                        slot: planned.producer_slot.unwrap_or(0),
                        item,
                        produced: true,
                    });
                }
            }
            Ok(())
        })();
        frame.boundary_commit_ns = elapsed(t);
        result?;
        if fault == Some(Fault::AfterCommit) {
            return Err(Error::Injected);
        }
        let t = Instant::now();
        let result = self.collect_stats();
        frame.stats_ns = elapsed(t);
        result?;
        for planned in &plan.objects {
            self.sync_junction(planned.id, Some(tx))?;
        }
        if fault == Some(Fault::FinalCheck) {
            return Err(Error::Injected);
        }
        self.scalars.stats.frame = self
            .scalars
            .stats
            .frame
            .checked_add(1)
            .ok_or(Error::IdExhausted)?;
        if !self.time().is_finite() {
            return Err(Error::Numerical);
        }
        Ok(())
    }
    pub fn step(&mut self, edit: Option<Edit>, fault: Option<Fault>) -> Result<Frame, Error> {
        self.step_with_keys(edit, &[], fault)
    }
    /// Explicit edit keys in creation order: cut up/down; connect merged;
    /// junction node/up(if any)/down(if any). Omitted keys derive from parents.
    pub fn step_with_keys(
        &mut self,
        edit: Option<Edit>,
        keys: &[LogicalKey],
        fault: Option<Fault>,
    ) -> Result<Frame, Error> {
        self.step_transaction(edit, None, keys, fault)
    }
    pub fn step_grid(&mut self, edit: GridEdit, fault: Option<Fault>) -> Result<Frame, Error> {
        self.step_transaction(None, Some(edit), &[], fault)
    }
    pub fn apply_centerline_delta(
        &mut self,
        delta: CenterlineDelta,
        fault: Option<Fault>,
    ) -> Result<Frame, Error> {
        self.run_transaction(None, None, &[], Some(delta), false, fault)
    }
    pub fn step_centerline(
        &mut self,
        delta: Option<CenterlineDelta>,
        fault: Option<Fault>,
    ) -> Result<Frame, Error> {
        self.ensure_running()?;
        if self.grid.arms.is_empty() && !self.objects.is_empty() {
            return Err(Error::UnsupportedObject);
        }
        self.run_transaction(None, None, &[], delta, true, fault)
    }
    fn step_transaction(
        &mut self,
        edit: Option<Edit>,
        grid_edit: Option<GridEdit>,
        keys: &[LogicalKey],
        fault: Option<Fault>,
    ) -> Result<Frame, Error> {
        self.ensure_running()?;
        if (edit.is_some() || grid_edit.is_some()) && !self.grid.arms.is_empty() {
            return Err(Error::UnsupportedObject);
        }
        self.run_transaction(edit, grid_edit, keys, None, true, fault)
    }
    fn run_transaction(
        &mut self,
        edit: Option<Edit>,
        grid_edit: Option<GridEdit>,
        keys: &[LogicalKey],
        delta: Option<CenterlineDelta>,
        motion: bool,
        fault: Option<Fault>,
    ) -> Result<Frame, Error> {
        self.run_transaction_at_cut((edit, None), grid_edit, keys, delta, motion, fault)
    }
    fn run_transaction_at_cut(
        &mut self,
        edit: (Option<Edit>, Option<MetricBoundary>),
        grid_edit: Option<GridEdit>,
        keys: &[LogicalKey],
        delta: Option<CenterlineDelta>,
        motion: bool,
        fault: Option<Fault>,
    ) -> Result<Frame, Error> {
        let (edit, metric_boundary) = edit;
        let total = Instant::now();
        let reads_before = crate::item_queue::read_work();
        let geometry_before = crate::item_queue::geometry_read_work();
        let allocation_before = crate::allocation::trajectory_counts();
        let before = self.scalars;
        self.ensure_running()?;
        let editing = edit.is_some() || grid_edit.is_some() || delta.is_some();
        if editing {
            self.planning_cache.get_mut().invalidate();
        }
        let mut tx = Transaction {
            nodes: Journal::new(self.index.clone()),
            geometry: Journal::new(self.grid.index.clone()),
            retired: BTreeSet::new(),
            retired_neighbors: BTreeMap::new(),
            keys: keys.iter().copied().collect(),
            neighbors: 0,
            lines: GeometryJournal::new(self.grid.arm_index.clone()),
            map_writes: 0,
            original: BTreeMap::new(),
            editing,
            changed: false,
            metric_boundary,
        };
        let mut frame = Frame {
            before: before.stats,
            ..Frame::default()
        };
        let execute_start = Instant::now();
        let result = (|| {
            if let Some(delta) = delta {
                let t = Instant::now();
                frame.centerline_edit =
                    Some(self.edit_centerlines(delta, &mut tx, &mut frame.edit_work)?);
                self.update_edit_stats(&tx)?;
                frame.edit_ns = elapsed(t);
            }
            if motion {
                let edit_ns = frame.edit_ns;
                let result = self.execute(edit, grid_edit, fault, &mut tx, &mut frame);
                frame.edit_ns += edit_ns;
                result
            } else if let Some(edit) = edit {
                let t = Instant::now();
                frame.edit = Some(self.apply_edit(edit, &mut tx)?);
                if !tx.keys.is_empty() {
                    return Err(Error::InvalidConfig);
                }
                self.update_edit_stats(&tx)?;
                frame.edit_ns += elapsed(t);
                if matches!(fault, Some(Fault::AfterEdit | Fault::FinalCheck)) {
                    return Err(Error::Injected);
                }
                Ok(())
            } else if matches!(fault, Some(Fault::AfterEdit | Fault::FinalCheck)) {
                Err(Error::Injected)
            } else {
                Ok(())
            }
        })();
        frame.topology_neighbors = tx.neighbors;
        // execute's local scheduling containers have now been destroyed on
        // both success and error. Account for cleanup and timing scaffolding.
        let measured_steps = frame.edit_ns
            + frame.boundary_plan_ns
            + frame.motion_ns
            + frame.boundary_commit_ns
            + frame.stats_ns;
        frame.stats_ns += elapsed(execute_start).saturating_sub(measured_steps);
        frame.edit_work.map_writes = tx.map_writes;
        let t = Instant::now();
        let mutated = tx.changed
            || tx.map_writes > 0
            || tx.nodes.changed()
            || tx.geometry.changed()
            || tx.lines.changed();
        for id in tx.retired {
            self.objects.remove(&id);
        }
        frame.work = tx.nodes.commit();
        frame.geometry = tx.geometry.commit();
        frame.geometry += tx.lines.commit();
        frame.stats_ns += elapsed(t);
        if let Err(error) = result {
            frame.exchanges.clear();
            frame.transfers.clear();
            if mutated || error == Error::Injected {
                self.failure = Some(error.clone());
            }
            frame.error = Some(error.clone());
            frame.stats = self.stats();
            finish_counts(&mut frame, reads_before, allocation_before);
            geometry_counts(&mut frame, geometry_before);
            frame.frame_total_ns = elapsed(total);
            self.last_attempt = Some(frame);
            Err(error)
        } else {
            frame.success = true;
            frame.stats = self.stats();
            finish_counts(&mut frame, reads_before, allocation_before);
            geometry_counts(&mut frame, geometry_before);
            frame.frame_total_ns = elapsed(total);
            self.last_attempt = Some(frame.clone());
            Ok(frame)
        }
    }
}
fn geometry_counts(frame: &mut Frame, reads: crate::item_queue::ReadWork) {
    let after = crate::item_queue::geometry_read_work();
    frame.geometry.read_nodes = after.nodes - reads.nodes;
    frame.geometry.read_blocks = after.blocks - reads.blocks;
    frame.geometry.read_items = after.items - reads.items;
}
fn finish_counts(
    frame: &mut Frame,
    before: crate::item_queue::ReadWork,
    allocated: crate::allocation::TrajectoryCounts,
) {
    let after = crate::item_queue::read_work();
    frame.work.read_nodes = after.nodes - before.nodes;
    frame.work.read_blocks = after.blocks - before.blocks;
    frame.work.read_items = after.items - before.items;
    let after = crate::allocation::trajectory_counts();
    frame.planning.trajectory_bytes = after.bytes - allocated.bytes;
    frame.planning.trajectory_buffers = after.buffers - allocated.buffers;
    frame.planning.trajectory_buffers_released = after.released - allocated.released;
}
fn elapsed(t: Instant) -> u64 {
    t.elapsed().as_nanos().min(u64::MAX as u128) as u64
}
