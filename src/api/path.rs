//! Weighted stable identities using the shared mutable AVL structural kernel.
use super::*;
use crate::avl_rope::{self, Policy, Structure};
use crate::distance::Distance;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::{Rc, Weak};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PieceId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PieceSpec {
    pub id: PieceId,
    pub length: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PieceRecord {
    pub id: PieceId,
    pub length: Distance,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PieceLocation {
    pub segment: SegmentKey,
    pub rank: usize,
    pub start: f64,
    pub length: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathChange {
    pub retired: Vec<SegmentKey>,
    pub created: Vec<SegmentKey>,
    /// AVL mutations only; deleted items/identities are separately output-sized.
    pub visited_nodes: u64,
}

#[derive(Clone)]
struct PiecePolicy;
impl Policy for PiecePolicy {
    type Record = PieceRecord;
    type Leaf = ();
    type Summary = Summary;
    type Lazy = ();
    type Context = ();
    type Owner = SegmentKey;
}
#[derive(Clone, Copy, Default)]
struct Summary {
    count: usize,
    height: usize,
    length: Distance,
}
type Link = avl_rope::Link<PiecePolicy>;
type Root = avl_rope::Root<PiecePolicy>;
type Kind = avl_rope::Kind<PiecePolicy>;
type Tx = avl_rope::Journal<PieceId, PiecePolicy>;

#[derive(Default)]
pub(super) struct Paths {
    trees: BTreeMap<SegmentKey, Root>,
    index: avl_rope::IdentityIndex<PieceId, PiecePolicy>,
    pub(super) last_nodes: u64,
}

fn attach(node: &Link, parent: Option<&Link>, owner: Option<SegmentKey>, tx: &mut Tx) {
    tx.save(node);
    let mut n = node.borrow_mut();
    n.parent = parent.map_or_else(Weak::new, Rc::downgrade);
    n.owner = owner;
}
fn refresh(node: &Link, tx: &mut Tx) {
    tx.save(node);
    let mut n = node.borrow_mut();
    n.summary = match &n.kind {
        Kind::Leaf { records, .. } => Summary {
            count: 1,
            height: 1,
            length: records[0].length,
        },
        Kind::Branch { left, right } => {
            let a = left.borrow().summary;
            let b = right.borrow().summary;
            Summary {
                count: a.count + b.count,
                height: 1 + a.height.max(b.height),
                length: a.length.combine(b.length),
            }
        }
    };
}
struct TreeStructure<'a>(&'a mut Tx);
impl Structure for TreeStructure<'_> {
    type Link = Link;
    fn height(&self, node: &Link) -> usize {
        node.borrow().summary.height
    }
    fn count(&self, node: &Link) -> usize {
        node.borrow().summary.count
    }
    fn children(&mut self, node: &Link) -> Option<(Link, Link)> {
        match &node.borrow().kind {
            Kind::Branch { left, right } => Some((left.clone(), right.clone())),
            _ => None,
        }
    }
    fn replace(&mut self, node: &Link, left: Link, right: Link) {
        self.0.save(node);
        node.borrow_mut().kind = Kind::Branch {
            left: left.clone(),
            right: right.clone(),
        };
        attach(&left, Some(node), None, self.0);
        attach(&right, Some(node), None, self.0);
        refresh(node, self.0);
    }
    fn branch(&mut self, left: Link, right: Link) -> Link {
        let node = avl_rope::allocate(avl_rope::Node {
            kind: Kind::Branch {
                left: left.clone(),
                right: right.clone(),
            },
            summary: Summary::default(),
            lazy: (),
            parent: Weak::new(),
            owner: None,
            context: (),
        });
        self.0.work.allocated_nodes += 1;
        attach(&left, Some(&node), None, self.0);
        attach(&right, Some(&node), None, self.0);
        refresh(&node, self.0);
        node
    }
    fn split_leaf(&mut self, _: Link, _: usize) -> (Link, Link) {
        unreachable!("one piece per leaf; only piece boundaries can split")
    }
    fn visit(&mut self) {
        self.0.work.visited_nodes += 1;
    }
    fn retire_branch(&mut self) {
        self.0.work.released_nodes += 1;
    }
}

impl Paths {
    pub(super) fn length_compensated(&self, key: SegmentKey) -> Distance {
        self.trees
            .get(&key)
            .and_then(Clone::clone)
            .map(|node| node.borrow().summary.length)
            .unwrap_or_default()
    }
    pub(super) fn contains(&self, key: SegmentKey) -> bool {
        self.trees.contains_key(&key)
    }
    pub(super) fn maximum_id(&self) -> u64 {
        self.index
            .borrow()
            .last_key_value()
            .map_or(0, |(id, _)| id.0)
    }
    pub(super) fn preflight_units(
        &self,
        pieces: &[PieceRecord],
        maximum: u64,
        units_per_meter: u64,
    ) -> Result<Distance, Error> {
        if pieces.is_empty() {
            return Err(Error::InvalidConfig);
        }
        let mut seen = BTreeSet::new();
        let mut sum = Distance::ZERO;
        for piece in pieces {
            if piece.id.0 == 0
                || piece.id.0 > maximum
                || !seen.insert(piece.id)
                || self.index.borrow().contains_key(&piece.id)
            {
                return Err(Error::InvalidItem);
            }
            if piece.length.units() <= 0 {
                return Err(Error::InvalidConfig);
            }
            sum = sum.checked_combine(piece.length)?;
            if (sum.units() as u64).div_ceil(units_per_meter) > (1u64 << 30) {
                return Err(Error::InvalidConfig);
            }
        }
        Ok(sum)
    }
    pub(super) fn preflight(
        &self,
        pieces: &[PieceSpec],
        maximum: u64,
        config: Config,
    ) -> Result<(Vec<PieceRecord>, Distance), Error> {
        if pieces.is_empty() {
            return Err(Error::InvalidConfig);
        }
        let mut records = Vec::with_capacity(pieces.len());
        for piece in pieces {
            if !piece.length.is_finite() || piece.length <= 0.0 {
                return Err(Error::InvalidConfig);
            }
            let units = config.meters_to_units(piece.length)?;
            if units == 0 {
                return Err(Error::InvalidConfig);
            }
            records.push(PieceRecord {
                id: piece.id,
                length: Distance::from_units(units as i64),
            });
        }
        let sum = self.preflight_units(&records, maximum, config.units_per_meter)?;
        Ok((records, sum))
    }
    pub(super) fn build(&mut self, key: SegmentKey, pieces: &[PieceRecord]) {
        fn build(pieces: &[PieceRecord], tx: &mut Tx) -> Link {
            if pieces.len() == 1 {
                let node = avl_rope::allocate(avl_rope::Node {
                    kind: Kind::Leaf {
                        records: VecDeque::from([pieces[0]]),
                        meta: (),
                    },
                    summary: Summary::default(),
                    lazy: (),
                    parent: Weak::new(),
                    owner: None,
                    context: (),
                });
                tx.put_index(pieces[0].id, &node);
                tx.work.allocated_nodes += 1;
                refresh(&node, tx);
                node
            } else {
                let at = pieces.len() / 2;
                let left = build(&pieces[..at], tx);
                let right = build(&pieces[at..], tx);
                TreeStructure(tx).branch(left, right)
            }
        }
        let mut tx = Tx::new(self.index.clone());
        let node = build(pieces, &mut tx);
        attach(&node, None, Some(key), &mut tx);
        self.trees.insert(key, Some(node));
        self.last_nodes = tx.commit().visited_nodes;
    }
    fn prefix(root: &Root, mut rank: usize) -> Result<Distance, Error> {
        let mut current = root.clone().ok_or(Error::InvalidSegment)?;
        if rank > current.borrow().summary.count {
            return Err(Error::InvalidCut);
        }
        let mut sum = Distance::ZERO;
        loop {
            let next = match &current.borrow().kind {
                Kind::Leaf { records, .. } => {
                    if rank == 1 {
                        sum = sum.combine(records[0].length);
                    }
                    return Ok(sum);
                }
                Kind::Branch { left, right } => {
                    let s = left.borrow().summary;
                    if rank <= s.count {
                        left.clone()
                    } else {
                        rank -= s.count;
                        sum = sum.combine(s.length);
                        right.clone()
                    }
                }
            };
            current = next;
        }
    }
    pub(super) fn location_units(
        &self,
        id: PieceId,
    ) -> Result<(SegmentKey, usize, Distance, Distance), Error> {
        let (root, rank) = self
            .index
            .locate_rank(id, |p| p.id, |s| s.count, |_, _, _| {})
            .ok_or(Error::InvalidItem)?;
        let segment = root.borrow().owner.ok_or(Error::InvalidItem)?;
        let leaf = self
            .index
            .borrow()
            .get(&id)
            .and_then(Weak::upgrade)
            .ok_or(Error::InvalidItem)?;
        let length = match &leaf.borrow().kind {
            Kind::Leaf { records, .. } => records[0].length,
            _ => return Err(Error::Invariant),
        };
        let prefix = Self::prefix(&Some(root), rank)?;
        Ok((segment, rank, prefix, length))
    }
    fn at_compensated(
        &self,
        key: SegmentKey,
        position: Distance,
        terminal: bool,
    ) -> Result<(PieceRecord, Distance), Error> {
        let mut current = self
            .trees
            .get(&key)
            .and_then(Clone::clone)
            .ok_or(Error::InvalidSegment)?;
        let total = current.borrow().summary.length;
        if position.units() < 0 || (!terminal && position.cmp(total).is_gt()) {
            return Err(Error::InvalidConfig);
        }
        let mut start = Distance::ZERO;
        loop {
            let next = match &current.borrow().kind {
                Kind::Leaf { records, .. } => return Ok((records[0], start)),
                Kind::Branch { left, right } => {
                    let boundary = start.combine(left.borrow().summary.length);
                    if !terminal && position.cmp(boundary).is_lt() {
                        left.clone()
                    } else {
                        start = boundary;
                        right.clone()
                    }
                }
            };
            current = next;
        }
    }
    pub(super) fn split_rank(
        &mut self,
        key: SegmentKey,
        rank: usize,
        up: SegmentKey,
        down: SegmentKey,
    ) {
        let root = self.trees.remove(&key).expect("preflighted path");
        let mut tx = Tx::new(self.index.clone());
        let (a, b) = avl_rope::split(&mut TreeStructure(&mut tx), root, rank);
        for (root, owner) in [(&a, up), (&b, down)] {
            if let Some(node) = root {
                attach(node, None, Some(owner), &mut tx);
            }
        }
        self.trees.insert(up, a);
        self.trees.insert(down, b);
        self.last_nodes = tx.commit().visited_nodes;
    }
    pub(super) fn boundary(&self, key: SegmentKey, at: Distance) -> Result<usize, Error> {
        let total = self.length_compensated(key);
        let (piece, _) = self.at_compensated(key, at, at == total)?;
        let (_, rank, prefix, _) = self.location_units(piece.id)?;
        if rank == 0 || prefix != at {
            return Err(Error::InvalidCut);
        }
        Ok(rank)
    }
    pub(super) fn join(&mut self, up: SegmentKey, down: SegmentKey, joined: SegmentKey) {
        let a = self.trees.remove(&up).expect("preflighted path");
        let b = self.trees.remove(&down).expect("preflighted path");
        let mut tx = Tx::new(self.index.clone());
        let root = avl_rope::join(&mut TreeStructure(&mut tx), a, b);
        if let Some(node) = &root {
            attach(node, None, Some(joined), &mut tx);
        }
        self.trees.insert(joined, root);
        self.last_nodes = tx.commit().visited_nodes;
    }
    pub(super) fn remove(&mut self, key: SegmentKey) {
        if let Some(root) = self.trees.remove(&key) {
            let mut stack: Vec<_> = root.into_iter().collect();
            while let Some(node) = stack.pop() {
                match &node.borrow().kind {
                    Kind::Leaf { records, .. } => {
                        self.index.borrow_mut().remove(&records[0].id);
                    }
                    Kind::Branch { left, right } => {
                        stack.push(right.clone());
                        stack.push(left.clone());
                    }
                }
            }
        }
    }
    pub(super) fn records(&self) -> Vec<(SegmentKey, Vec<PieceRecord>)> {
        self.trees
            .iter()
            .map(|(&key, root)| {
                let mut stack: Vec<_> = root.iter().cloned().collect();
                let mut pieces = Vec::new();
                while let Some(node) = stack.pop() {
                    match &node.borrow().kind {
                        Kind::Leaf { records, .. } => pieces.push(records[0]),
                        Kind::Branch { left, right } => {
                            stack.push(right.clone());
                            stack.push(left.clone());
                        }
                    }
                }
                (key, pieces)
            })
            .collect()
    }
    pub(super) fn validate(&self) -> Result<(), Error> {
        fn visit(
            node: &Link,
            parent: Option<&Link>,
            tx_index: &avl_rope::IdentityIndex<PieceId, PiecePolicy>,
        ) -> Result<Summary, Error> {
            let n = node.borrow();
            match (n.parent.upgrade(), parent) {
                (None, None) => (),
                (Some(a), Some(b)) if Rc::ptr_eq(&a, b) && n.owner.is_none() => (),
                _ => return Err(Error::Invariant),
            }
            let s = match &n.kind {
                Kind::Leaf { records, .. } if records.len() == 1 => {
                    let indexed = tx_index
                        .borrow()
                        .get(&records[0].id)
                        .and_then(Weak::upgrade)
                        .ok_or(Error::Invariant)?;
                    if !Rc::ptr_eq(&indexed, node) {
                        return Err(Error::Invariant);
                    }
                    Summary {
                        count: 1,
                        height: 1,
                        length: records[0].length,
                    }
                }
                Kind::Leaf { .. } => return Err(Error::Invariant),
                Kind::Branch { left, right } => {
                    let a = visit(left, Some(node), tx_index)?;
                    let b = visit(right, Some(node), tx_index)?;
                    if a.height.abs_diff(b.height) > 1 {
                        return Err(Error::Invariant);
                    }
                    Summary {
                        count: a.count + b.count,
                        height: 1 + a.height.max(b.height),
                        length: a.length.combine(b.length),
                    }
                }
            };
            if s.count != n.summary.count
                || s.height != n.summary.height
                || s.length != n.summary.length
            {
                return Err(Error::Invariant);
            }
            Ok(s)
        }
        let mut count = 0;
        for (&key, root) in &self.trees {
            let node = root.as_ref().ok_or(Error::Invariant)?;
            if node.borrow().owner != Some(key) {
                return Err(Error::Invariant);
            }
            count += visit(node, None, &self.index)?.count;
        }
        if count != self.index.borrow().len() {
            return Err(Error::Invariant);
        }
        Ok(())
    }
}

impl Network {
    /// Imports stable weighted pieces in meters; individual pieces quantize to
    /// exact fixed-point integer units (must be >= 1 unit).
    pub fn add_path(
        &mut self,
        spec: SegmentSpec,
        pieces: &[PieceSpec],
        seeds: &[Seed],
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let config = self.config();
        let (records, total) = self.paths.preflight(pieces, self.sim.item_limit, config)?;
        let length_units = total.to_u64()?;
        let mut previous = total;
        let mut gaps = Vec::with_capacity(seeds.len());
        for seed in seeds {
            let pos = config
                .meters_to_distance(seed.position)
                .map_err(|_| Error::InsufficientSpace)?;
            if pos.units() > total.units() {
                return Err(Error::InsufficientSpace);
            }
            let gap = previous.minus(pos);
            if gap.units() < 0 {
                return Err(Error::InsufficientSpace);
            }
            gaps.push((seed.id, gap.units() as u64));
            previous = pos;
        }
        self.add_segment_gap_units(spec.key, length_units, spec.entry, spec.exit, &gaps)?;
        self.paths.build(spec.key, &records);
        Ok(())
    }
    pub fn add_path_gaps(
        &mut self,
        spec: SegmentSpec,
        pieces: &[PieceSpec],
        seeds: &[SeedGap],
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let config = self.config();
        let (records, total) = self.paths.preflight(pieces, self.sim.item_limit, config)?;
        let gaps = self.quantize_seed_gaps(seeds)?;
        self.add_segment_gap_units(spec.key, total.to_u64()?, spec.entry, spec.exit, &gaps)?;
        self.paths.build(spec.key, &records);
        Ok(())
    }
    /// Exact integer-unit weighted path import with zero float quantization.
    pub fn add_path_units(
        &mut self,
        key: SegmentKey,
        entry: EntryPolicy,
        exit: ExitPolicy,
        pieces: &[(PieceId, u64)],
        seeds: &[(ItemId, u64)],
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let config = self.config();
        let mut records = Vec::with_capacity(pieces.len());
        for &(id, len) in pieces {
            records.push(PieceRecord {
                id,
                length: Distance::from_u64(len)?,
            });
        }
        let total =
            self.paths
                .preflight_units(&records, self.sim.item_limit, config.units_per_meter)?;
        self.add_segment_units(key, total.to_u64()?, entry, exit, seeds)?;
        self.paths.build(key, &records);
        Ok(())
    }
    pub fn piece_location(&self, id: PieceId) -> Result<PieceLocation, Error> {
        let (segment, rank, prefix, length) = self.paths.location_units(id)?;
        let config = self.config();
        Ok(PieceLocation {
            segment,
            rank,
            start: config.distance_to_meters(prefix),
            length: config.distance_to_meters(length),
        })
    }
    /// Exact integer-unit piece location: `(segment, rank, start_units, length_units)`.
    pub fn piece_location_units(
        &self,
        id: PieceId,
    ) -> Result<(SegmentKey, usize, u64, u64), Error> {
        let (segment, rank, prefix, length) = self.paths.location_units(id)?;
        Ok((segment, rank, prefix.to_u64()?, length.to_u64()?))
    }
    /// Boundary equality belongs downstream, except the terminal outlet.
    pub fn piece_at(&self, key: SegmentKey, position: f64) -> Result<PieceSpec, Error> {
        let config = self.config();
        let at = config.meters_to_distance(position)?;
        let total = self.paths.length_compensated(key);
        let (record, _) = self.paths.at_compensated(key, at, at == total)?;
        Ok(PieceSpec {
            id: record.id,
            length: config.distance_to_meters(record.length),
        })
    }
    pub fn locate_on_path(&self, id: ItemId) -> Result<(PieceId, f64), Error> {
        let (piece_id, local_units) = self.locate_on_path_units(id)?;
        Ok((piece_id, self.config().units_to_meters(local_units)))
    }
    /// Exact integer-unit local offset along the owning weighted piece.
    pub fn locate_on_path_units(&self, id: ItemId) -> Result<(PieceId, u64), Error> {
        let (owner, remaining) = self.sim.index.locate_compensated(id)?;
        let position = self.sim.object(owner)?.length_distance().minus(remaining);
        let terminal = remaining == Distance::ZERO;
        let (piece, prefix) = self
            .paths
            .at_compensated(self.key(owner)?, position, terminal)?;
        Ok((
            piece.id,
            if terminal {
                piece.length.to_u64()?
            } else {
                position.minus(prefix).to_u64()?
            },
        ))
    }
    pub fn split_before(
        &mut self,
        piece: PieceId,
        up: SegmentKey,
        down: SegmentKey,
    ) -> Result<PathChange, Error> {
        self.sim.ensure_running()?;
        let (segment, rank, prefix, _) = self.paths.location_units(piece)?;
        self.split_resolved(segment, prefix, Some(rank), up, down)?;
        Ok(PathChange {
            retired: vec![segment],
            created: vec![up, down],
            visited_nodes: self.paths.last_nodes,
        })
    }
    pub fn join_paths(
        &mut self,
        up: SegmentKey,
        down: SegmentKey,
        joined: SegmentKey,
    ) -> Result<PathChange, Error> {
        self.sim.ensure_running()?;
        if !self.paths.contains(up) || !self.paths.contains(down) {
            return Err(Error::InvalidSegment);
        }
        self.join(up, down, joined)?;
        Ok(PathChange {
            retired: vec![up, down],
            created: vec![joined],
            visited_nodes: self.paths.last_nodes,
        })
    }

    /// Frame-boundary mid-belt insertion at `local_position in [0.0, piece.length]`
    /// on a weighted path piece. Uses exact fixed-point prefix addition to avoid
    /// large-coordinate float drift.
    pub fn insert_item_on_piece(
        &mut self,
        piece: PieceId,
        local_position: f64,
        id: ItemId,
    ) -> Result<(), Error> {
        self.insert_item_on_piece_with_tag(piece, local_position, id, ItemTag::DEFAULT)
    }

    /// Frame-boundary mid-belt insertion on a weighted piece with an explicit [`ItemTag`].
    pub fn insert_item_on_piece_with_tag(
        &mut self,
        piece: PieceId,
        local_position: f64,
        id: ItemId,
        tag: ItemTag,
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let local_units = self.config().meters_to_units(local_position)?;
        self.insert_item_on_piece_units_with_tag(piece, local_units, id, tag)
    }

    /// Exact integer-unit mid-belt insertion at `local_position_units in [0, piece_len]`
    /// on a weighted path piece.
    pub fn insert_item_on_piece_units(
        &mut self,
        piece: PieceId,
        local_position_units: u64,
        id: ItemId,
    ) -> Result<(), Error> {
        self.insert_item_on_piece_units_with_tag(piece, local_position_units, id, ItemTag::DEFAULT)
    }

    /// Exact integer-unit mid-belt insertion on a weighted piece with an explicit [`ItemTag`].
    pub fn insert_item_on_piece_units_with_tag(
        &mut self,
        piece: PieceId,
        local_position_units: u64,
        id: ItemId,
        tag: ItemTag,
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        let (segment, _rank, prefix, length) = self.paths.location_units(piece)?;
        let piece_len = length.to_u64()?;
        if local_position_units > piece_len {
            return Err(Error::InvalidConfig);
        }
        let global_units = prefix
            .to_u64()?
            .checked_add(local_position_units)
            .ok_or(Error::InvalidConfig)?;
        self.insert_item_at_units_with_tag(segment, global_units, id, tag)
    }

    /// Frame-boundary range extraction in piece-local `[start, end)` (inclusive of
    /// terminal outlet when `end == piece.length` on the segment's last piece).
    /// Returned positions are piece-local offsets.
    pub fn extract_items_on_piece(
        &mut self,
        piece: PieceId,
        start: f64,
        end: f64,
        limit: usize,
    ) -> Result<ExtractResult, Error> {
        self.sim.ensure_running()?;
        let config = self.config();
        let start_units = config.meters_to_units(start)?;
        let end_units = config.meters_to_units(end)?;
        let (segment, _rank, prefix, length) = self.paths.location_units(piece)?;
        let piece_len = length.to_u64()?;
        if start_units > end_units || end_units > piece_len {
            return Err(Error::InvalidConfig);
        }
        let prefix_units = prefix.to_u64()?;
        let global_start = prefix_units
            .checked_add(start_units)
            .ok_or(Error::InvalidConfig)?;
        let global_end = prefix_units
            .checked_add(end_units)
            .ok_or(Error::InvalidConfig)?;
        let seg_id = self.id(segment)?;
        let (raw, _) =
            self.sim
                .extract_range_units_tagged(seg_id, global_start, global_end, limit)?;
        for &(item, _, _) in &raw {
            self.routes.remove(&item);
        }
        let items: Vec<ExtractedItem> = raw
            .into_iter()
            .map(|(id, global_pos, tag)| {
                let position_units = global_pos - prefix_units;
                ExtractedItem {
                    id,
                    position: config.units_to_meters(position_units),
                    position_units,
                    tag,
                }
            })
            .collect();
        let count = items.len();
        Ok(ExtractResult { items, count })
    }

    /// Exact integer-unit range extraction in piece-local `[start_units, end_units)`.
    /// Returned offsets are piece-local units in `[0, piece_length_units]`.
    pub fn extract_items_on_piece_units(
        &mut self,
        piece: PieceId,
        start_units: u64,
        end_units: u64,
        limit: usize,
    ) -> Result<Vec<(ItemId, u64)>, Error> {
        self.sim.ensure_running()?;
        let (segment, _rank, prefix, length) = self.paths.location_units(piece)?;
        let piece_len = length.to_u64()?;
        if start_units > end_units || end_units > piece_len {
            return Err(Error::InvalidConfig);
        }
        let prefix_units = prefix.to_u64()?;
        let global_start = prefix_units
            .checked_add(start_units)
            .ok_or(Error::InvalidConfig)?;
        let global_end = prefix_units
            .checked_add(end_units)
            .ok_or(Error::InvalidConfig)?;
        let raw = self.extract_items_in_range_units(segment, global_start, global_end, limit)?;
        Ok(raw
            .into_iter()
            .map(|(id, global_pos)| (id, global_pos - prefix_units))
            .collect())
    }
}
