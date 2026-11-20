//! Ordered half-cell geometry backed by the shared AVL kernel.
//! Roots are mutable transaction handles, not persistent world snapshots.
use crate::avl_rope::{self, Policy, Structure, Window};
use crate::grid::{CellId, LineArm};
use crate::{Error, SegmentId};
use std::collections::{BTreeSet, VecDeque};
use std::rc::{Rc, Weak};

pub const CAPACITY: usize = avl_rope::CAPACITY;
const MAX_ARMS: usize = 1 << 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ArmId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmRecord {
    pub id: ArmId,
    pub cell: CellId,
    pub arm: LineArm,
}
impl std::ops::Deref for ArmRecord {
    type Target = LineArm;
    fn deref(&self) -> &LineArm {
        &self.arm
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmLocation {
    pub segment: SegmentId,
    pub rank: usize,
}

#[derive(Clone)]
struct ArmPolicy;
impl Policy for ArmPolicy {
    type Record = ArmRecord;
    type Leaf = ();
    type Summary = Summary;
    type Lazy = ();
    type Context = ();
    type Owner = SegmentId;
}
type Link = avl_rope::Link<ArmPolicy>;
type Root = avl_rope::Root<ArmPolicy>;
type Kind = avl_rope::Kind<ArmPolicy>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Summary {
    count: usize,
    height: usize,
    blocks: usize,
    first: Option<ArmRecord>,
    last: Option<ArmRecord>,
}
fn read(nodes: u64, blocks: u64, arms: u64) {
    crate::item_queue::with_geometry(|| crate::item_queue::read(nodes, blocks, arms));
}
fn summary(root: &Root) -> Summary {
    read(u64::from(root.is_some()), 0, 0);
    root.as_ref()
        .map_or(Summary::default(), |n| n.borrow().summary)
}
fn combined(a: Summary, b: Summary) -> Summary {
    Summary {
        count: a.count + b.count,
        height: 1 + a.height.max(b.height),
        blocks: a.blocks + b.blocks,
        first: a.first,
        last: b.last,
    }
}

#[derive(Clone, Default)]
pub struct ArmIndex(avl_rope::IdentityIndex<ArmId, ArmPolicy>);
impl ArmIndex {
    pub fn locate(&self, id: ArmId) -> Result<ArmLocation, Error> {
        let (root, rank) = self
            .0
            .locate_rank(id, |r| r.id, |s| s.count, read)
            .ok_or(Error::InvalidCell)?;
        let segment = root.borrow().owner.ok_or(Error::InvalidCell)?;
        Ok(ArmLocation { segment, rank })
    }
    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The same undo implementation as ItemQueue, with typed geometry records.
pub struct GeometryJournal(avl_rope::Journal<ArmId, ArmPolicy>);
impl GeometryJournal {
    pub fn new(index: ArmIndex) -> Self {
        Self(avl_rope::Journal::new(index.0))
    }
    pub fn work(&self) -> avl_rope::Work {
        self.0.work
    }
    pub fn rollback(self) -> avl_rope::Work {
        self.0.rollback()
    }
    pub fn commit(self) -> avl_rope::Work {
        self.0.commit()
    }
}

fn parent(node: &Link, p: Option<&Link>, tx: &mut GeometryJournal) {
    tx.0.save(node);
    let mut n = node.borrow_mut();
    n.parent = p.map_or_else(Weak::new, Rc::downgrade);
    if p.is_some() {
        n.owner = None;
    }
}
fn refresh(node: &Link, tx: &mut GeometryJournal) {
    tx.0.save(node);
    let mut n = node.borrow_mut();
    n.summary = match &n.kind {
        Kind::Leaf { records, .. } => {
            tx.0.work.visited_blocks += 1;
            tx.0.work.visited_items += records.len() as u64;
            Summary {
                count: records.len(),
                height: 1,
                blocks: 1,
                first: records.front().copied(),
                last: records.back().copied(),
            }
        }
        Kind::Branch { left, right } => {
            read(2, 0, 0);
            combined(left.borrow().summary, right.borrow().summary)
        }
    };
}
fn leaf(records: VecDeque<ArmRecord>, tx: &mut GeometryJournal) -> Link {
    let node = avl_rope::allocate(avl_rope::Node {
        kind: Kind::Leaf { records, meta: () },
        summary: Summary::default(),
        lazy: (),
        parent: Weak::new(),
        owner: None,
        context: (),
    });
    tx.0.work.allocated_nodes += 1;
    if let Kind::Leaf { records, .. } = &node.borrow().kind {
        for r in records {
            tx.0.put_index(r.id, &node);
        }
    }
    refresh(&node, tx);
    node
}
fn branch(left: Link, right: Link, tx: &mut GeometryJournal) -> Link {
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
    tx.0.work.allocated_nodes += 1;
    parent(&left, Some(&node), tx);
    parent(&right, Some(&node), tx);
    refresh(&node, tx);
    node
}

struct ArmStructure<'a>(&'a mut GeometryJournal);
impl Structure for ArmStructure<'_> {
    type Link = Link;
    fn height(&self, n: &Link) -> usize {
        read(1, 0, 0);
        n.borrow().summary.height
    }
    fn count(&self, n: &Link) -> usize {
        read(1, 0, 0);
        n.borrow().summary.count
    }
    fn children(&mut self, n: &Link) -> Option<(Link, Link)> {
        read(1, 0, 0);
        match &n.borrow().kind {
            Kind::Branch { left, right } => Some((left.clone(), right.clone())),
            Kind::Leaf { .. } => None,
        }
    }
    fn replace(&mut self, n: &Link, left: Link, right: Link) {
        self.0.0.save(n);
        n.borrow_mut().kind = Kind::Branch {
            left: left.clone(),
            right: right.clone(),
        };
        parent(&left, Some(n), self.0);
        parent(&right, Some(n), self.0);
        refresh(n, self.0);
    }
    fn branch(&mut self, left: Link, right: Link) -> Link {
        branch(left, right, self.0)
    }
    fn split_leaf(&mut self, n: Link, at: usize) -> (Link, Link) {
        self.0.0.save(&n);
        self.0.0.work.visited_blocks += 1;
        let tail = match &mut n.borrow_mut().kind {
            Kind::Leaf { records, .. } => {
                self.0.0.work.visited_items += records.len() as u64;
                records.split_off(at)
            }
            _ => unreachable!(),
        };
        self.0.0.work.moved_items += tail.len() as u64;
        refresh(&n, self.0);
        (n, leaf(tail, self.0))
    }
    fn visit(&mut self) {
        self.0.0.work.visited_nodes += 1;
    }
    fn retire_branch(&mut self) {
        self.0.0.work.released_nodes += 1;
    }
}
impl Window for ArmStructure<'_> {
    type Record = ArmRecord;
    fn blocks(&self, n: &Link) -> usize {
        read(1, 0, 0);
        n.borrow().summary.blocks
    }
    fn records(&mut self, n: &Link) -> VecDeque<ArmRecord> {
        match &n.borrow().kind {
            Kind::Leaf { records, .. } => {
                self.0.0.work.visited_blocks += 1;
                self.0.0.work.visited_items += records.len() as u64;
                records.clone()
            }
            _ => unreachable!(),
        }
    }
    fn leaf(&mut self, records: VecDeque<ArmRecord>, _: bool) -> Link {
        leaf(records, self.0)
    }
    fn moved(&mut self, count: usize) {
        self.0.0.work.moved_items += count as u64;
    }
}

#[derive(Default)]
pub struct LinePath {
    root: Root,
}
impl std::fmt::Debug for LinePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
impl LinePath {
    /// Explicit import, with cost proportional to the input and index writes.
    pub fn build(records: &[ArmRecord], tx: &mut GeometryJournal) -> Result<Self, Error> {
        if records.len() > MAX_ARMS {
            return Err(Error::InvalidCell);
        }
        let mut ids = BTreeSet::new();
        for (i, r) in records.iter().enumerate() {
            if !ids.insert(r.id) || tx.0.index.borrow().contains_key(&r.id) {
                return Err(Error::InvalidCell);
            }
            if i > 0 && records[i - 1].arm.point(0.5) != r.arm.point(0.0) {
                return Err(Error::InvalidCell);
            }
        }
        fn build(records: &[ArmRecord], tx: &mut GeometryJournal) -> Root {
            if records.is_empty() {
                None
            } else if records.len() <= CAPACITY {
                Some(leaf(records.iter().copied().collect(), tx))
            } else {
                let blocks = records.len().div_ceil(CAPACITY);
                let at = (blocks / 2) * CAPACITY;
                Some(branch(
                    build(&records[..at], tx).unwrap(),
                    build(&records[at..], tx).unwrap(),
                    tx,
                ))
            }
        }
        Ok(Self {
            root: build(records, tx),
        })
    }
    pub(crate) fn snapshot(&self) -> Self {
        Self {
            root: self.root.clone(),
        }
    }
    pub fn len(&self) -> usize {
        summary(&self.root).count
    }
    pub fn arm_count(&self) -> usize {
        self.len()
    }
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }
    pub fn metric_length(&self) -> f64 {
        self.len() as f64 * 0.5
    }
    pub fn height(&self) -> usize {
        summary(&self.root).height
    }
    pub fn blocks(&self) -> usize {
        summary(&self.root).blocks
    }
    pub fn first(&self) -> Option<ArmRecord> {
        summary(&self.root).first
    }
    pub fn last(&self) -> Option<ArmRecord> {
        summary(&self.root).last
    }
    pub fn arm_at(&self, mut rank: usize) -> Result<ArmRecord, Error> {
        if rank >= self.len() {
            return Err(Error::InvalidCell);
        }
        let mut current = self.root.clone().unwrap();
        loop {
            read(1, 0, 0);
            let next = match &current.borrow().kind {
                Kind::Leaf { records, .. } => {
                    read(0, 1, 1);
                    return records.get(rank).copied().ok_or(Error::InvalidCell);
                }
                Kind::Branch { left, right } => {
                    read(1, 0, 0);
                    let count = left.borrow().summary.count;
                    if rank < count {
                        left.clone()
                    } else {
                        rank -= count;
                        right.clone()
                    }
                }
            };
            current = next;
        }
    }
    pub fn bind_owner(&mut self, owner: SegmentId, tx: &mut GeometryJournal) {
        if let Some(root) = &self.root {
            parent(root, None, tx);
            tx.0.save(root);
            root.borrow_mut().owner = Some(owner);
        }
    }
    pub fn split_at(
        mut self,
        rank: usize,
        tx: &mut GeometryJournal,
    ) -> Result<(Self, Self), Error> {
        if rank > self.len() {
            return Err(Error::InvalidCut);
        }
        let (a, b) = avl_rope::split(&mut ArmStructure(tx), self.root.take(), rank);
        for root in [&a, &b].into_iter().flatten() {
            parent(root, None, tx);
            tx.0.save(root);
            root.borrow_mut().owner = None;
        }
        Ok((Self { root: a }, Self { root: b }))
    }
    pub fn join(mut up: Self, mut down: Self, tx: &mut GeometryJournal) -> Result<Self, Error> {
        if up
            .len()
            .checked_add(down.len())
            .is_none_or(|n| n > MAX_ARMS)
        {
            return Err(Error::InvalidCell);
        }
        if let (Some(a), Some(b)) = (up.last(), down.first())
            && a.arm.point(0.5) != b.arm.point(0.0)
        {
            return Err(Error::InvalidCell);
        }
        let root = match (up.root.take(), down.root.take()) {
            (Some(a), Some(b)) => avl_rope::join_packed(&mut ArmStructure(tx), Some(a), Some(b)),
            (a, b) => a.or(b),
        };
        if let Some(n) = &root {
            parent(n, None, tx);
            tx.0.save(n);
            n.borrow_mut().owner = None;
        }
        Ok(Self { root })
    }
    /// Traverses only records that are actually deleted.
    pub fn retire(self, tx: &mut GeometryJournal) {
        for record in self.iter() {
            tx.0.retired.insert(record.id);
            tx.0.work.visited_items += 1;
        }
    }
    pub fn iter(&self) -> LinePathIter<'_> {
        LinePathIter {
            stack: self.root.iter().cloned().collect(),
            records: VecDeque::new(),
            marker: std::marker::PhantomData,
        }
    }
    pub fn validate(&self) -> Result<(), Error> {
        fn visit(n: &Link, p: Option<&Link>, leaves: &mut Vec<usize>) -> Result<Summary, Error> {
            let nref = n.borrow();
            match (nref.parent.upgrade(), p) {
                (None, None) => (),
                (Some(a), Some(b)) if Rc::ptr_eq(&a, b) && nref.owner.is_none() => (),
                _ => return Err(Error::Invariant),
            }
            let s = match &nref.kind {
                Kind::Leaf { records, .. } => {
                    if records.is_empty() || records.len() > CAPACITY {
                        return Err(Error::Invariant);
                    }
                    let mut last = None;
                    for record in records {
                        if last
                            .is_some_and(|a: ArmRecord| a.arm.point(0.5) != record.arm.point(0.0))
                        {
                            return Err(Error::Invariant);
                        }
                        last = Some(*record);
                    }
                    leaves.push(records.len());
                    Summary {
                        count: records.len(),
                        blocks: 1,
                        height: 1,
                        first: records.front().copied(),
                        last: records.back().copied(),
                    }
                }
                Kind::Branch { left, right } => {
                    let a = visit(left, Some(n), leaves)?;
                    let b = visit(right, Some(n), leaves)?;
                    if a.height.abs_diff(b.height) > 1
                        || a.last.unwrap().arm.point(0.5) != b.first.unwrap().arm.point(0.0)
                    {
                        return Err(Error::Invariant);
                    }
                    combined(a, b)
                }
            };
            if s != nref.summary {
                return Err(Error::Invariant);
            }
            Ok(s)
        }
        if let Some(root) = &self.root {
            let mut leaves = Vec::new();
            visit(root, None, &mut leaves)?;
            if leaves
                .iter()
                .skip(1)
                .take(leaves.len().saturating_sub(2))
                .any(|&n| n < CAPACITY / 2)
            {
                return Err(Error::Invariant);
            }
        }
        Ok(())
    }
}

/// A linear explicit-stack traversal with at most one copied leaf buffered.
pub struct LinePathIter<'a> {
    stack: Vec<Link>,
    records: VecDeque<ArmRecord>,
    marker: std::marker::PhantomData<&'a LinePath>,
}
impl Iterator for LinePathIter<'_> {
    type Item = ArmRecord;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(r) = self.records.pop_front() {
                return Some(r);
            }
            let n = self.stack.pop()?;
            read(1, 0, 0);
            match &n.borrow().kind {
                Kind::Leaf { records, .. } => {
                    read(0, 1, records.len() as u64);
                    self.records = records.clone();
                }
                Kind::Branch { left, right } => {
                    self.stack.push(right.clone());
                    self.stack.push(left.clone());
                }
            }
        }
    }
}
impl<'a> IntoIterator for &'a LinePath {
    type Item = ArmRecord;
    type IntoIter = LinePathIter<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::{Coord, Direction};

    #[test]
    fn rollback_restores_original_root_and_index_after_multiple_splits() {
        let records: Vec<_> = (0..2049)
            .map(|rank| ArmRecord {
                id: ArmId(rank as u64 + 1),
                cell: CellId(rank as u64 / 2 + 1),
                arm: LineArm {
                    position: Coord { x: rank / 2, y: 0 },
                    side: if rank % 2 == 0 {
                        Direction::West
                    } else {
                        Direction::East
                    },
                    incoming: rank % 2 == 0,
                },
            })
            .collect();
        let index = ArmIndex::default();
        let mut tx = GeometryJournal::new(index.clone());
        let mut path = LinePath::build(&records, &mut tx).unwrap();
        path.bind_owner(SegmentId(1), &mut tx);
        tx.commit();
        let original = path.snapshot();
        let mut tx = GeometryJournal::new(index.clone());
        let (a, b) = path.split_at(517, &mut tx).unwrap();
        let (deleted, c) = b.split_at(131, &mut tx).unwrap();
        deleted.retire(&mut tx);
        drop((a, c));
        let work = tx.rollback();
        assert!(work.undo_restored > 0);
        original.validate().unwrap();
        assert_eq!(original.iter().collect::<Vec<_>>(), records);
        assert_eq!(index.len(), records.len());
        for (rank, record) in records.iter().enumerate() {
            assert_eq!(
                index.locate(record.id).unwrap(),
                ArmLocation {
                    segment: SegmentId(1),
                    rank
                }
            );
        }
    }
}
