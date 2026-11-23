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
    type Record = PieceSpec;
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
            length: Distance::new(records[0].length),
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
    pub(super) fn preflight(&self, pieces: &[PieceSpec], maximum: u64) -> Result<Distance, Error> {
        if pieces.is_empty() {
            return Err(Error::InvalidConfig);
        }
        let mut seen = BTreeSet::new();
        let mut sum = Distance::default();
        for piece in pieces {
            if piece.id.0 == 0
                || piece.id.0 > maximum
                || !seen.insert(piece.id)
                || self.index.borrow().contains_key(&piece.id)
            {
                return Err(Error::InvalidItem);
            }
            if !piece.length.is_finite() || piece.length <= 0.0 {
                return Err(Error::InvalidConfig);
            }
            sum = sum.combine(Distance::new(piece.length));
            if !sum.value().is_finite() || sum.value() > (1u64 << 30) as f64 {
                return Err(Error::InvalidConfig);
            }
        }
        Ok(sum)
    }
    pub(super) fn build(&mut self, key: SegmentKey, pieces: &[PieceSpec]) {
        fn build(pieces: &[PieceSpec], tx: &mut Tx) -> Link {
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
        let mut sum = Distance::default();
        loop {
            let next = match &current.borrow().kind {
                Kind::Leaf { records, .. } => {
                    if rank == 1 {
                        sum = sum.combine(Distance::new(records[0].length));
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
    pub(super) fn location(&self, id: PieceId) -> Result<PieceLocation, Error> {
        self.location_and_prefix(id).map(|(location, _)| location)
    }
    fn location_and_prefix(&self, id: PieceId) -> Result<(PieceLocation, Distance), Error> {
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
        Ok((
            PieceLocation {
                segment,
                rank,
                start: prefix.value(),
                length,
            },
            prefix,
        ))
    }
    pub(super) fn at(&self, key: SegmentKey, position: f64) -> Result<PieceSpec, Error> {
        self.at_compensated(key, Distance::new(position), position == self.length(key))
            .map(|(piece, _)| piece)
    }
    fn at_compensated(
        &self,
        key: SegmentKey,
        position: Distance,
        terminal: bool,
    ) -> Result<(PieceSpec, Distance), Error> {
        let mut current = self
            .trees
            .get(&key)
            .and_then(Clone::clone)
            .ok_or(Error::InvalidSegment)?;
        if !position.main.is_finite()
            || !position.correction.is_finite()
            || position.cmp(Distance::default()).is_lt()
            || !terminal
                && position
                    .cmp(Distance::new(current.borrow().summary.length.value()))
                    .is_gt()
        {
            return Err(Error::InvalidConfig);
        }
        let mut start = Distance::default();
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
    pub(super) fn boundary(&self, key: SegmentKey, at: f64) -> Result<usize, Error> {
        let piece = self.at(key, at)?;
        let (location, prefix) = self.location_and_prefix(piece.id)?;
        let root = self.trees.get(&key).ok_or(Error::InvalidSegment)?;
        if location.rank == 0
            || !prefix.cmp(Distance::new(at)).is_eq()
            || Self::prefix(root, location.rank - 1)?.value() == at
            || Self::prefix(root, location.rank + 1)?.value() == at
        {
            return Err(Error::InvalidCut);
        }
        Ok(location.rank)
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
    pub(super) fn records(&self) -> Vec<(SegmentKey, Vec<PieceSpec>)> {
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
    pub(super) fn length(&self, key: SegmentKey) -> f64 {
        self.trees[&key]
            .as_ref()
            .unwrap()
            .borrow()
            .summary
            .length
            .value()
    }
    pub(super) fn is_empty(&self) -> bool {
        self.trees.is_empty()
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
                        length: Distance::new(records[0].length),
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
                || !s.length.cmp(n.summary.length).is_eq()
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
    /// Imports stable weighted pieces. The compensated piece sum replaces
    /// spec.length; individual pieces may be shorter than one tick.
    pub fn add_path(
        &mut self,
        mut spec: SegmentSpec,
        pieces: &[PieceSpec],
        seeds: &[Seed],
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        spec.length = self.paths.preflight(pieces, self.sim.item_limit)?.value();
        self.add_segment(spec, seeds)?;
        self.paths.build(spec.key, pieces);
        Ok(())
    }
    pub fn add_path_gaps(
        &mut self,
        mut spec: SegmentSpec,
        pieces: &[PieceSpec],
        seeds: &[SeedGap],
    ) -> Result<(), Error> {
        self.sim.ensure_running()?;
        spec.length = self.paths.preflight(pieces, self.sim.item_limit)?.value();
        self.add_segment_gaps(spec, seeds)?;
        self.paths.build(spec.key, pieces);
        Ok(())
    }
    pub fn piece_location(&self, id: PieceId) -> Result<PieceLocation, Error> {
        self.paths.location(id)
    }
    /// Boundary equality belongs downstream, except the terminal outlet.
    pub fn piece_at(&self, key: SegmentKey, position: f64) -> Result<PieceSpec, Error> {
        let spec = self.segment_spec(key)?;
        let at = if position == spec.length && self.paths.contains(key) {
            self.paths.length(key)
        } else {
            position
        };
        self.paths.at(key, at)
    }
    pub fn locate_on_path(&self, id: ItemId) -> Result<(PieceId, f64), Error> {
        let (owner, remaining) = self.sim.index.locate_compensated(id)?;
        let position = Distance::new(self.sim.object(owner)?.metric_length()).minus(remaining);
        let terminal = remaining.cmp(Distance::default()).is_eq();
        let (piece, prefix) = self
            .paths
            .at_compensated(self.key(owner)?, position, terminal)?;
        Ok((
            piece.id,
            if terminal {
                piece.length
            } else {
                position.minus(prefix).value()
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
        let (location, prefix) = self.paths.location_and_prefix(piece)?;
        self.split_resolved(location.segment, prefix, Some(location.rank), up, down)?;
        Ok(PathChange {
            retired: vec![location.segment],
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
}
