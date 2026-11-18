//! All fallible frame work shares one local undo journal. External queries
//! are available only at frame boundaries.
use crate::item_queue::{Index, ItemQueue, Journal, Work};
use crate::motion_plan::{self, PlanningWork};
use crate::ports::{Input, Output};
use crate::segment::apply_motion;
use crate::topology::{Edit, EditResult};
use crate::{Error, ItemId, LogicalKey, SegmentId};
use std::collections::{BTreeMap, BTreeSet, LinkedList, VecDeque};
use std::time::Instant;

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

pub struct Object {
    pub queue: ItemQueue,
    pub length: u32,
    pub kind: ObjectKind,
    pub inputs: [Input; 2],
    pub output: Output,
    pub priority: usize,
    pub key: LogicalKey,
    active: bool,
}
impl Object {
    fn snapshot(&self) -> Self {
        Self {
            queue: self.queue.snapshot(),
            length: self.length,
            kind: self.kind,
            inputs: self.inputs,
            output: self.output,
            priority: self.priority,
            key: self.key,
            active: self.active,
        }
    }
    fn ordinary(length: u32, queue: ItemQueue, key: LogicalKey) -> Self {
        Self {
            queue,
            length,
            kind: ObjectKind::Ordinary,
            inputs: [Input::Free; 2],
            output: Output::Free,
            priority: 0,
            key,
            active: true,
        }
    }
    pub fn entrance_space(&self) -> f64 {
        self.queue.remaining_distance(self.length as f64).value()
    }
    fn has_entrance_space(&self, required: f64) -> bool {
        self.queue.space_excess(self.length as f64, required) >= 0.0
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    AfterEdit,
    AfterSeed,
    AfterReservation,
    AfterPlan,
    AfterMotion(usize),
    AfterCommit,
    FinalCheck,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub stats: Stats,
    pub work: Work,
    pub planning: PlanningWork,
    pub edit: Option<EditResult>,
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
}

#[derive(Clone, Debug)]
pub enum Diagnostic {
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

struct Transaction {
    nodes: Journal,
    objects: LinkedList<(SegmentId, Option<Object>)>,
    retired: BTreeSet<SegmentId>,
    keys: VecDeque<LogicalKey>,
    neighbors: u64,
}
impl Transaction {
    fn save(&mut self, id: SegmentId, object: &Object) {
        self.objects.push_back((id, Some(object.snapshot())));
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
    scalars: Scalars,
    last_attempt: Option<Frame>,
    capture: bool,
}
impl Simulator {
    pub fn new(config: Config) -> Result<Self, Error> {
        config.validate()?;
        Ok(Self {
            config,
            objects: BTreeMap::new(),
            keys: BTreeMap::new(),
            index: Index::default(),
            scalars: Scalars {
                stats: Stats::default(),
                last_segment: 0,
                last_item: 0,
            },
            last_attempt: None,
            capture: false,
        })
    }
    pub fn config(&self) -> Config {
        self.config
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
            .ok_or(Error::IdExhausted)?;
        Ok(ItemId(self.scalars.last_item))
    }
    /// Configuration of reserved ID ranges is allowed only in an empty instance.
    pub fn reserve_ids(&mut self, segments: u32, items: u64) -> Result<(), Error> {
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
        let object = self.object(id)?;
        if slot > 1 || (slot == 1 && object.kind != ObjectKind::Junction) {
            return Err(Error::UnsupportedObject);
        }
        if matches!(object.inputs[slot], Input::Upstream(_)) || matches!(input, Input::Upstream(_))
        {
            return Err(Error::OccupiedEndpoint);
        }
        if let Input::Producer { quota, .. } = input
            && (quota == 0 || quota > 64)
        {
            return Err(Error::InvalidConfig);
        }
        self.objects.get_mut(&id).unwrap().inputs[slot] = input;
        Ok(())
    }
    pub fn set_output(&mut self, id: SegmentId, output: Output) -> Result<(), Error> {
        if matches!(self.object(id)?.output, Output::Downstream { .. })
            || matches!(output, Output::Downstream { .. })
        {
            return Err(Error::OccupiedEndpoint);
        }
        if let Output::Consumer { quota, .. } = output
            && (quota == 0 || quota > 64)
        {
            return Err(Error::InvalidConfig);
        }
        self.objects.get_mut(&id).unwrap().output = output;
        Ok(())
    }
    pub fn link(
        &mut self,
        upstream: SegmentId,
        downstream: SegmentId,
        input: usize,
    ) -> Result<(), Error> {
        let a = self.object(upstream)?;
        let b = self.object(downstream)?;
        if input > 1 || (input == 1 && b.kind != ObjectKind::Junction) {
            return Err(Error::UnsupportedObject);
        }
        if a.output != Output::Free || b.inputs[input] != Input::Free {
            return Err(Error::OccupiedEndpoint);
        }
        if b.kind == ObjectKind::Ordinary
            && !b.queue.is_empty()
            && a.queue
                .translated_head_excess(b.queue.remaining_distance(b.length as f64))
                .is_some_and(|gap| gap < 0.0)
        {
            return Err(Error::InsufficientSpace);
        }
        if upstream == downstream {
            return Err(Error::Cycle);
        }
        self.objects.get_mut(&upstream).unwrap().output = Output::Downstream {
            segment: downstream,
            input,
        };
        self.objects.get_mut(&downstream).unwrap().inputs[input] = Input::Upstream(upstream);
        Ok(())
    }
    pub fn locate(&self, id: ItemId) -> Result<(SegmentId, f64), Error> {
        let (owner, distance) = self.index.locate(id)?;
        Ok((owner, self.object(owner)?.length as f64 - distance))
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
                    object.length as f64 - object.queue.prefix_distance(i + 1)?,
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
        for object in self.objects.values().filter(|o| o.active) {
            let sum = object.queue.distance_sum();
            if !sum.is_finite()
                || sum < 0.0
                || sum > object.length as f64 + tolerance(object.length as f64)
                || !object.queue.excess().is_finite()
                || object.queue.excess() < 0.0
            {
                return Err(Error::Numerical);
            }
            stats.blocks += object.length as u64;
            stats.items += object.queue.len();
            stats.objects += 1;
            stats.segments += usize::from(object.kind == ObjectKind::Ordinary);
            stats.junctions += usize::from(object.kind == ObjectKind::Junction);
            stats.storage_blocks += object.queue.blocks();
            stats.height = stats.height.max(object.queue.height());
        }
        if stats.items as u64 != stats.initial + stats.produced - stats.consumed {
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
            for i in 0..o.queue.len() {
                let item = o.queue.at(i)?.0;
                if self.index.locate(item)? != (id, o.queue.prefix_distance(i + 1)?) {
                    return Err(Error::Invariant);
                }
            }
            for (slot, input) in o.inputs.iter().enumerate() {
                if let Input::Upstream(source) = input
                    && self.object(*source)?.output
                        != (Output::Downstream {
                            segment: id,
                            input: slot,
                        })
                {
                    return Err(Error::Invariant);
                }
            }
            if let Output::Downstream { segment, input } = o.output
                && self.object(segment)?.inputs[input] != Input::Upstream(id)
            {
                return Err(Error::Invariant);
            }
        }
        Ok(())
    }
    fn insert(&mut self, object: Object, tx: &mut Transaction) -> Result<SegmentId, Error> {
        if object.length == 0
            || object.length > 1 << 30
            || self.config.minimum > object.length as f64
            || self.config.speed * self.config.dt >= object.length as f64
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
        tx.objects.push_back((id, None));
        object.queue.set_owner(id, &mut tx.nodes);
        self.keys.insert(object.key, id);
        self.objects.insert(id, object);
        Ok(id)
    }
    fn retire(&mut self, id: SegmentId, tx: &mut Transaction) -> Result<Object, Error> {
        let object = self.object(id)?.snapshot();
        tx.save(id, self.objects.get(&id).unwrap());
        self.objects.get_mut(&id).unwrap().active = false;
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
        let old_object = &self.objects[&old];
        let mut neighbors = BTreeSet::new();
        for input in old_object.inputs {
            if let Input::Upstream(id) = input {
                neighbors.insert(id);
            }
        }
        if let Output::Downstream { segment, .. } = old_object.output {
            neighbors.insert(segment);
        }
        for id in neighbors {
            tx.neighbors += 1;
            let object = self.objects.get_mut(&id).unwrap();
            if !object.active {
                continue;
            }
            let change = object.inputs.contains(&Input::Upstream(old))
                || matches!(object.output, Output::Downstream {segment,..} if segment==old);
            if change {
                tx.save(id, object);
                for input in &mut object.inputs {
                    if *input == Input::Upstream(old) {
                        *input = Input::Upstream(outgoing);
                    }
                }
                if let Output::Downstream { segment, .. } = &mut object.output
                    && *segment == old
                {
                    *segment = incoming;
                }
            }
        }
    }
    fn split_queue(
        &self,
        queue: ItemQueue,
        length: u32,
        at: f64,
        tx: &mut Transaction,
    ) -> Result<(ItemQueue, ItemQueue), Error> {
        let ordinal = queue.cut_ordinal(length as f64, at, &mut tx.nodes)?;
        let offset = if ordinal < queue.len() {
            Some(queue.prefix_offset(ordinal, length as f64 - at)?)
        } else {
            None
        };
        let (front, mut back) = queue.split_at(ordinal, &mut tx.nodes)?;
        if let Some(offset) = offset {
            back.shift_head_compensated(offset, tolerance(length as f64), &mut tx.nodes)?;
        }
        Ok((front, back))
    }
    fn apply_edit(&mut self, edit: Edit, tx: &mut Transaction) -> Result<EditResult, Error> {
        match edit {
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
                if old.kind != ObjectKind::Ordinary {
                    return Err(Error::UnsupportedObject);
                }
                if !at.is_finite() || at.fract() != 0.0 || at <= 0.0 || at >= old.length as f64 {
                    return Err(Error::InvalidCut);
                }
                let old = self.retire(segment, tx)?;
                let (front, back) = self.split_queue(old.queue, old.length, at, tx)?;
                let mut up = Object::ordinary(at as u32, back, old.key.child(1));
                up.inputs = old.inputs;
                let mut down = Object::ordinary(old.length - at as u32, front, old.key.child(2));
                down.output = old.output;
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
                if up.kind != ObjectKind::Ordinary || down.kind != ObjectKind::Ordinary {
                    return Err(Error::UnsupportedObject);
                }
                if up.output != Output::Free || down.inputs[0] != Input::Free {
                    return Err(Error::OccupiedEndpoint);
                }
                if upstream == downstream
                    || up.inputs.contains(&Input::Upstream(downstream))
                    || matches!(down.output, Output::Downstream { segment, .. } if segment == upstream)
                {
                    return Err(Error::Cycle);
                }
                let length = up
                    .length
                    .checked_add(down.length)
                    .filter(|&n| n <= 1 << 30)
                    .ok_or(Error::InvalidConfig)?;
                let offset = down.queue.remaining_distance(down.length as f64);
                let seam_excess = up.queue.translated_head_excess(offset);
                if !down.queue.is_empty() && seam_excess.is_some_and(|excess| excess < 0.0) {
                    return Err(Error::InsufficientSpace);
                }
                let mut up = self.retire(upstream, tx)?;
                let down = self.retire(downstream, tx)?;
                if seam_excess.is_some() {
                    up.queue.shift_head_compensated(
                        offset,
                        tolerance(length as f64),
                        &mut tx.nodes,
                    )?;
                }
                let queue = ItemQueue::join(down.queue, up.queue, &mut tx.nodes)?;
                let mut object = Object::ordinary(length, queue, up.key.child(down.key.0));
                object.inputs = up.inputs;
                object.output = down.output;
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
    fn create_junction(
        &mut self,
        segment: SegmentId,
        at: f64,
        side: Option<SegmentId>,
        tx: &mut Transaction,
    ) -> Result<EditResult, Error> {
        let old = self.object(segment)?;
        if old.kind != ObjectKind::Ordinary {
            return Err(Error::UnsupportedObject);
        }
        let c = crate::junction::validate_cell(old.length, at)?;
        if let Some(side) = side {
            if self.object(side)?.output != Output::Free {
                return Err(Error::OccupiedEndpoint);
            }
            if side == segment {
                return Err(Error::Cycle);
            }
        }
        let old = self.retire(segment, tx)?;
        let length = old.length;
        let (front, rest) = if c + 1 < length {
            let (front, rest) = self.split_queue(old.queue, length, (c + 1) as f64, tx)?;
            (Some(front), rest)
        } else {
            (None, old.queue)
        };
        let (cell, back) = if c > 0 {
            let (cell, back) = self.split_queue(rest, c + 1, c as f64, tx)?;
            (cell, Some(back))
        } else {
            (rest, None)
        };
        let mut object = Object::ordinary(1, cell, old.key.child(3));
        object.kind = ObjectKind::Junction;
        if back.is_none() {
            object.inputs[0] = old.inputs[0];
        }
        if front.is_none() {
            object.output = old.output;
        }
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
        let downstream = if let Some(queue) = front {
            let mut object = Object::ordinary(length - c - 1, queue, old.key.child(2));
            object.output = old.output;
            object.inputs[0] = Input::Upstream(node);
            let id = self.insert(object, tx)?;
            self.objects.get_mut(&node).unwrap().output = Output::Downstream {
                segment: id,
                input: 0,
            };
            Some(id)
        } else {
            None
        };
        self.replace_links(
            segment,
            upstream.unwrap_or(node),
            downstream.unwrap_or(node),
            tx,
        );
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
        fault: Option<Fault>,
        tx: &mut Transaction,
        frame: &mut Frame,
    ) -> Result<(), Error> {
        let t = Instant::now();
        let result = edit.map(|edit| self.apply_edit(edit, tx)).transpose();
        frame.edit_ns = elapsed(t);
        frame.edit = result?;
        if !tx.keys.is_empty() {
            return Err(Error::InvalidConfig);
        }
        if fault == Some(Fault::AfterEdit) {
            return Err(Error::Injected);
        }
        let t = Instant::now();
        let result = motion_plan::plan(self, fault, &mut frame.planning);
        frame.boundary_plan_ns = elapsed(t);
        let plan = result?;
        frame.diagnostics = plan.diagnostics.clone();
        if fault == Some(Fault::AfterPlan) {
            return Err(Error::Injected);
        }
        let winners: BTreeMap<_, _> = plan
            .objects
            .iter()
            .filter_map(|p| p.winner.map(|slot| (p.id, slot)))
            .collect();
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
                let output = self.object(planned.id)?.output;
                for event in &planned.motion.departures {
                    let item = event.item;
                    match output {
                        Output::Consumer { .. } => self.scalars.stats.consumed += 1,
                        Output::Downstream { segment, .. } => {
                            let o = self.objects.get_mut(&segment).ok_or(Error::Invariant)?;
                            tx.save(segment, o);
                            let distance = o
                                .queue
                                .remaining_distance(o.length as f64)
                                .minus(event.profile.end());
                            o.queue.push_compensated(item, distance, &mut tx.nodes)?;
                            o.queue.set_owner(segment, &mut tx.nodes);
                            if let Some(&slot) = winners.get(&segment) {
                                o.priority = 1 - slot;
                            }
                            self.scalars.stats.transferred += 1;
                        }
                        _ => return Err(Error::Invariant),
                    }
                }
            }
            for planned in &plan.objects {
                let id = planned.id;
                let o = self.object(id)?;
                let quota = if o.kind == ObjectKind::Junction {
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
                    let distance = if o.queue.is_empty() {
                        o.length as f64
                    } else {
                        self.config.minimum
                    };
                    o.queue.push(item, distance, &mut tx.nodes)?;
                    o.queue.set_owner(id, &mut tx.nodes);
                    if let Some(slot) = planned.winner {
                        o.priority = 1 - slot;
                    }
                    self.scalars.stats.produced += 1;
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
        let total = Instant::now();
        let reads_before = crate::item_queue::read_work();
        let allocation_before = crate::allocation::trajectory_counts();
        let before = self.scalars;
        let mut tx = Transaction {
            nodes: Journal::new(self.index.clone()),
            objects: LinkedList::new(),
            retired: BTreeSet::new(),
            keys: keys.iter().copied().collect(),
            neighbors: 0,
        };
        let mut frame = Frame {
            before: before.stats,
            ..Frame::default()
        };
        let execute_start = Instant::now();
        let result = self.execute(edit, fault, &mut tx, &mut frame);
        frame.topology_neighbors = tx.neighbors;
        // execute's local scheduling containers have now been destroyed on
        // both success and error. Account for cleanup and timing scaffolding.
        let measured_steps = frame.edit_ns
            + frame.boundary_plan_ns
            + frame.motion_ns
            + frame.boundary_commit_ns
            + frame.stats_ns;
        frame.stats_ns += elapsed(execute_start).saturating_sub(measured_steps);
        let object_entries = tx.objects.len() as u64;
        if let Err(error) = result {
            let t = Instant::now();
            frame.work = tx.nodes.rollback();
            frame.work.undo_entries += object_entries;
            while let Some((id, old)) = tx.objects.pop_back() {
                if let Some(current) = self.objects.get(&id)
                    && current.active
                {
                    self.keys.remove(&current.key);
                }
                if let Some(old) = old {
                    if old.active {
                        self.keys.insert(old.key, id);
                    }
                    self.objects.insert(id, old);
                } else {
                    self.objects.remove(&id);
                }
            }
            self.scalars = before;
            frame.rollback_ns = elapsed(t);
            frame.error = Some(error.clone());
            frame.stats = self.stats();
            finish_counts(&mut frame, reads_before, allocation_before);
            frame.frame_total_ns = elapsed(total);
            self.last_attempt = Some(frame);
            Err(error)
        } else {
            let t = Instant::now();
            for id in tx.retired {
                self.objects.remove(&id);
            }
            tx.objects.clear();
            frame.work = tx.nodes.commit();
            frame.work.undo_entries += object_entries;
            frame.stats_ns += elapsed(t);
            frame.success = true;
            frame.stats = self.stats();
            finish_counts(&mut frame, reads_before, allocation_before);
            frame.frame_total_ns = elapsed(total);
            self.last_attempt = Some(frame.clone());
            Ok(frame)
        }
    }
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
    frame.planning.trajectory_released = after.released - allocated.released;
    frame.planning.trajectory_bytes = after.bytes - allocated.bytes;
}
fn elapsed(t: Instant) -> u64 {
    t.elapsed().as_nanos().min(u64::MAX as u128) as u64
}
