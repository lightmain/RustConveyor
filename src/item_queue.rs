//! AVL rope with fixed-capacity circular leaves. All mutations have local undo.
use crate::avl_rope::{self, Policy, Structure};
pub(crate) use crate::distance::Distance;
use crate::{Error, ItemId, ItemTag, SegmentId};
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

pub const CAPACITY: usize = avl_rope::CAPACITY;
#[derive(Clone, Copy, Default)]
pub(crate) struct ReadWork {
    pub nodes: u64,
    pub blocks: u64,
    pub items: u64,
}
thread_local! {
    static READ_WORK: Cell<ReadWork> = const {Cell::new(ReadWork {nodes: 0, blocks: 0, items: 0})};
    static GEOMETRY_WORK: Cell<ReadWork> = const {Cell::new(ReadWork {nodes: 0, blocks: 0, items: 0})};
    static GEOMETRY_READ: Cell<bool> = const {Cell::new(false)};
}
pub(crate) fn read_work() -> ReadWork {
    READ_WORK.with(Cell::get)
}
pub(crate) fn geometry_read_work() -> ReadWork {
    GEOMETRY_WORK.with(Cell::get)
}
pub(crate) fn with_geometry<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            GEOMETRY_READ.with(|c| c.set(self.0));
        }
    }
    let previous = GEOMETRY_READ.with(|c| c.replace(true));
    let _restore = Restore(previous);
    f()
}
pub(crate) fn read(nodes: u64, blocks: u64, items: u64) {
    let record = |c: &Cell<ReadWork>| {
        let mut n = c.get();
        n.nodes += nodes;
        n.blocks += blocks;
        n.items += items;
        c.set(n);
    };
    if GEOMETRY_READ.with(Cell::get) {
        GEOMETRY_WORK.with(record);
    } else {
        READ_WORK.with(record);
    }
}
type Link = avl_rope::Link<ItemPolicy>;
type Root = avl_rope::Root<ItemPolicy>;
type Node = avl_rope::Node<ItemPolicy>;
type Kind = avl_rope::Kind<ItemPolicy>;
use avl_rope::allocate as allocate_node;

#[derive(Clone)]
struct ItemPolicy;
impl Policy for ItemPolicy {
    type Record = Item;
    type Leaf = bool;
    type Summary = Summary;
    type Lazy = bool;
    type Context = Distance;
    type Owner = SegmentId;
}

#[derive(Clone, Debug)]
struct Item {
    id: ItemId,
    distance: Distance,
    tag: ItemTag,
}

#[derive(Clone, Copy, Default)]
struct Summary {
    height: usize,
    count: usize,
    blocks: usize,
    distance: Distance,
    excess: Distance,
    has_head: bool,
}

#[derive(Clone, Default)]
pub struct Index(avl_rope::IdentityIndex<ItemId, ItemPolicy>);

impl Index {
    pub(crate) fn absorb(&self, other: Index) {
        let entries = std::mem::take(&mut *other.0.borrow_mut());
        let mut index = self.0.borrow_mut();
        for (id, node) in entries {
            index.insert(id, node);
        }
    }
    pub(crate) fn remove(&self, id: ItemId) {
        self.0.borrow_mut().remove(&id);
    }
    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reads lazy flags without materializing leaves; exact integer prefix sum.
    pub fn locate(&self, id: ItemId) -> Result<(SegmentId, i64), Error> {
        let (owner, distance) = self.locate_compensated(id)?;
        Ok((owner, distance.units()))
    }
    pub(crate) fn locate_compensated(&self, id: ItemId) -> Result<(SegmentId, Distance), Error> {
        let (owner, _, distance) = self.locate_with_rank(id)?;
        Ok((owner, distance))
    }
    pub(crate) fn locate_with_rank(
        &self,
        id: ItemId,
    ) -> Result<(SegmentId, usize, Distance), Error> {
        let (owner, ordinal, dist, _) = self.locate_with_rank_and_tag(id)?;
        Ok((owner, ordinal, dist))
    }
    pub(crate) fn locate_with_rank_and_tag(
        &self,
        id: ItemId,
    ) -> Result<(SegmentId, usize, Distance, ItemTag), Error> {
        let (current, ordinal) = self
            .0
            .locate_rank(id, |item| item.id, |summary| summary.count, read)
            .ok_or(Error::InvalidItem)?;
        let owner = current.borrow().owner.ok_or(Error::InvalidItem)?;
        let minimum = current.borrow().context;
        let (_, _, tag) = item_at_tagged(&current, ordinal, false, minimum)?;
        Ok((
            owner,
            ordinal,
            prefix_state(&current, ordinal + 1, false, minimum)?,
            tag,
        ))
    }
    pub fn tag_of(&self, id: ItemId) -> Result<ItemTag, Error> {
        let (_, _, _, tag) = self.locate_with_rank_and_tag(id)?;
        Ok(tag)
    }
}

pub use avl_rope::Work;

/// Records mutation work and removes consumed identities at frame completion.
pub struct Journal(avl_rope::Journal<ItemId, ItemPolicy>);

impl Journal {
    pub(crate) fn changed(&self) -> bool {
        self.0.changed
    }
    pub fn new(index: Index) -> Self {
        Self(avl_rope::Journal::new(index.0))
    }
    pub fn work(&self) -> Work {
        self.0.work
    }
    #[allow(dead_code)]
    pub fn numerical_repair(&mut self) {
        self.0.work.numerical_repairs += 1;
    }
    fn save(&mut self, node: &Link) {
        self.0.save(node);
    }
    fn put_index(&mut self, id: ItemId, node: &Link) {
        self.0.put_index(id, node);
    }
    pub fn commit(self) -> Work {
        self.0.commit()
    }
}

fn stats(root: &Root) -> Summary {
    read(u64::from(root.is_some()), 0, 0);
    root.as_ref()
        .map_or(Summary::default(), |n| n.borrow().summary)
}

fn distance_sum<'a>(items: impl Iterator<Item = &'a Item>) -> Distance {
    items.fold(Distance::ZERO, |sum, item| sum.combine(item.distance))
}

fn refresh(node: &Link, minimum: Distance, journal: &mut Journal) {
    journal.save(node);
    let mut n = node.borrow_mut();
    n.summary = match &n.kind {
        Kind::Leaf {
            records: items,
            meta: has_head,
        } => {
            journal.0.work.visited_blocks += 1;
            journal.0.work.visited_items += items.len() as u64;
            Summary {
                height: 1,
                count: items.len(),
                blocks: 1,
                distance: distance_sum(items.iter()),
                excess: items
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !(*has_head && *i == 0))
                    .fold(Distance::ZERO, |sum, (_, x)| {
                        sum.combine(x.distance.minus(minimum))
                    }),
                has_head: *has_head,
            }
        }
        Kind::Branch { left, right } => {
            let a = left.borrow().summary;
            let b = right.borrow().summary;
            Summary {
                height: 1 + a.height.max(b.height),
                count: a.count + b.count,
                blocks: a.blocks + b.blocks,
                distance: a.distance.combine(b.distance),
                excess: a.excess.combine(b.excess),
                has_head: a.has_head || b.has_head,
            }
        }
    };
}

fn parent(node: &Link, p: Option<&Link>, journal: &mut Journal) {
    journal.save(node);
    let mut n = node.borrow_mut();
    n.parent = p.map_or_else(Weak::new, Rc::downgrade);
    if p.is_some() {
        n.owner = None;
    }
}

fn tight(node: &Link, minimum: Distance, journal: &mut Journal) {
    journal.save(node);
    let mut n = node.borrow_mut();
    n.lazy = true;
    n.summary.distance = Distance::scaled(n.summary.count, minimum);
    n.summary.excess = Distance::ZERO;
    journal.0.work.lazy_covers += 1;
}

fn expose(node: &Link, minimum: Distance, journal: &mut Journal) {
    if !node.borrow().lazy {
        return;
    }
    let children = match &node.borrow().kind {
        Kind::Branch { left, right } => Some((left.clone(), right.clone())),
        _ => None,
    };
    if let Some((left, right)) = children {
        tight(&left, minimum, journal);
        tight(&right, minimum, journal);
    } else {
        journal.save(node);
        if let Kind::Leaf {
            records: items,
            meta: has_head,
        } = &mut node.borrow_mut().kind
        {
            debug_assert!(!*has_head);
            journal.0.work.visited_blocks += 1;
            journal.0.work.visited_items += items.len() as u64;
            for item in items {
                item.distance = minimum;
            }
        }
    }
    journal.save(node);
    node.borrow_mut().lazy = false;
}

fn children(node: &Link, minimum: Distance, journal: &mut Journal) -> (Link, Link) {
    expose(node, minimum, journal);
    match &node.borrow().kind {
        Kind::Branch { left, right } => (left.clone(), right.clone()),
        _ => unreachable!("branch required"),
    }
}

fn leaf(items: VecDeque<Item>, has_head: bool, minimum: Distance, journal: &mut Journal) -> Link {
    let node = allocate_node(Node {
        kind: Kind::Leaf {
            records: items,
            meta: has_head,
        },
        summary: Summary::default(),
        lazy: false,
        parent: Weak::new(),
        owner: None,
        context: minimum,
    });
    journal.0.work.allocated_nodes += 1;
    if let Kind::Leaf { records: items, .. } = &node.borrow().kind {
        for item in items {
            journal.put_index(item.id, &node);
        }
    }
    refresh(&node, minimum, journal);
    node
}

fn branch(left: Link, right: Link, minimum: Distance, journal: &mut Journal) -> Link {
    let node = allocate_node(Node {
        kind: Kind::Branch {
            left: left.clone(),
            right: right.clone(),
        },
        summary: Summary::default(),
        lazy: false,
        parent: Weak::new(),
        owner: None,
        context: minimum,
    });
    journal.0.work.allocated_nodes += 1;
    parent(&left, Some(&node), journal);
    parent(&right, Some(&node), journal);
    refresh(&node, minimum, journal);
    node
}

fn replace_children(
    node: &Link,
    left: Link,
    right: Link,
    minimum: Distance,
    journal: &mut Journal,
) {
    expose(node, minimum, journal);
    journal.save(node);
    node.borrow_mut().kind = Kind::Branch {
        left: left.clone(),
        right: right.clone(),
    };
    parent(&left, Some(node), journal);
    parent(&right, Some(node), journal);
    refresh(node, minimum, journal);
}

struct ItemStructure<'a> {
    minimum: Distance,
    journal: &'a mut Journal,
}
impl Structure for ItemStructure<'_> {
    type Link = Link;
    fn height(&self, node: &Link) -> usize {
        node.borrow().summary.height
    }
    fn count(&self, node: &Link) -> usize {
        node.borrow().summary.count
    }
    fn children(&mut self, node: &Link) -> Option<(Link, Link)> {
        expose(node, self.minimum, self.journal);
        match &node.borrow().kind {
            Kind::Branch { left, right } => Some((left.clone(), right.clone())),
            Kind::Leaf { .. } => None,
        }
    }
    fn replace(&mut self, node: &Link, left: Link, right: Link) {
        replace_children(node, left, right, self.minimum, self.journal);
    }
    fn branch(&mut self, left: Link, right: Link) -> Link {
        branch(left, right, self.minimum, self.journal)
    }
    fn split_leaf(&mut self, node: Link, at: usize) -> (Link, Link) {
        self.journal.save(&node);
        let back = match &mut node.borrow_mut().kind {
            Kind::Leaf { records, .. } => {
                self.journal.0.work.moved_items += records.len() as u64;
                records.split_off(at)
            }
            _ => unreachable!(),
        };
        refresh(&node, self.minimum, self.journal);
        let back = leaf(back, false, self.minimum, self.journal);
        (node, back)
    }
    fn visit(&mut self) {
        self.journal.0.work.visited_nodes += 1;
    }
    fn retire_branch(&mut self) {
        self.journal.0.work.released_nodes += 1;
    }
}
impl avl_rope::Window for ItemStructure<'_> {
    type Record = Item;
    fn blocks(&self, node: &Link) -> usize {
        node.borrow().summary.blocks
    }
    fn records(&mut self, node: &Link) -> VecDeque<Item> {
        match &node.borrow().kind {
            Kind::Leaf { records, .. } => {
                self.journal.0.work.visited_blocks += 1;
                self.journal.0.work.visited_items += records.len() as u64;
                records.clone()
            }
            _ => unreachable!(),
        }
    }
    fn leaf(&mut self, records: VecDeque<Item>, first: bool) -> Link {
        leaf(records, first, self.minimum, self.journal)
    }
    fn moved(&mut self, count: usize) {
        self.journal.0.work.moved_items += count as u64;
    }
}
fn join_roots(a: Root, b: Root, minimum: Distance, journal: &mut Journal) -> Root {
    avl_rope::join(&mut ItemStructure { minimum, journal }, a, b)
}
fn split_root(root: Root, at: usize, minimum: Distance, journal: &mut Journal) -> (Root, Root) {
    avl_rope::split(&mut ItemStructure { minimum, journal }, root, at)
}

fn first(node: &Link, minimum: Distance, journal: &mut Journal) -> Link {
    journal.0.work.visited_nodes += 1;
    expose(node, minimum, journal);
    let next = match &node.borrow().kind {
        Kind::Branch { left, .. } => Some(left.clone()),
        _ => None,
    };
    next.map_or_else(|| node.clone(), |n| first(&n, minimum, journal))
}

fn last(node: &Link, minimum: Distance, journal: &mut Journal) -> Link {
    journal.0.work.visited_nodes += 1;
    expose(node, minimum, journal);
    let next = match &node.borrow().kind {
        Kind::Branch { right, .. } => Some(right.clone()),
        _ => None,
    };
    next.map_or_else(|| node.clone(), |n| last(&n, minimum, journal))
}

fn refresh_path(node: &Link, minimum: Distance, journal: &mut Journal) {
    refresh(node, minimum, journal);
    let mut current = node.borrow().parent.upgrade();
    while let Some(node) = current {
        refresh(&node, minimum, journal);
        current = node.borrow().parent.upgrade();
    }
}

fn make_head(root: &Root, is_head: bool, minimum: Distance, journal: &mut Journal) {
    if let Some(root) = root {
        parent(root, None, journal);
        let node = first(root, minimum, journal);
        journal.save(&node);
        if let Kind::Leaf { meta: has_head, .. } = &mut node.borrow_mut().kind {
            *has_head = is_head;
        }
        refresh_path(&node, minimum, journal);
    }
}

fn prefix(
    node: &Link,
    count: usize,
    inherited_tight: bool,
    minimum: Distance,
) -> Result<i64, Error> {
    Ok(prefix_state(node, count, inherited_tight, minimum)?.units())
}

fn prefix_state(
    node: &Link,
    count: usize,
    inherited_tight: bool,
    minimum: Distance,
) -> Result<Distance, Error> {
    read(1, 0, 0);
    let n = node.borrow();
    if count > n.summary.count {
        return Err(Error::InvalidItem);
    }
    if count == 0 {
        return Ok(Distance::ZERO);
    }
    let is_tight = inherited_tight || n.lazy;
    if is_tight {
        return Ok(Distance::scaled(count, minimum));
    }
    if count == n.summary.count {
        return Ok(n.summary.distance);
    }
    match &n.kind {
        Kind::Leaf { records: items, .. } => {
            read(0, 1, count as u64);
            Ok(distance_sum(items.iter().take(count)))
        }
        Kind::Branch { left, right } => {
            read(1, 0, 0);
            let left_count = left.borrow().summary.count;
            if count <= left_count {
                prefix_state(left, count, false, minimum)
            } else {
                read(1, 0, 0);
                Ok(left.borrow().summary.distance.combine(prefix_state(
                    right,
                    count - left_count,
                    false,
                    minimum,
                )?))
            }
        }
    }
}

fn item_at(
    node: &Link,
    at: usize,
    inherited_tight: bool,
    minimum: Distance,
) -> Result<(ItemId, i64), Error> {
    let (id, distance) = item_at_compensated(node, at, inherited_tight, minimum)?;
    Ok((id, distance.units()))
}

fn item_at_compensated(
    node: &Link,
    at: usize,
    inherited_tight: bool,
    minimum: Distance,
) -> Result<(ItemId, Distance), Error> {
    let (id, distance, _) = item_at_tagged(node, at, inherited_tight, minimum)?;
    Ok((id, distance))
}

fn item_at_tagged(
    node: &Link,
    at: usize,
    inherited_tight: bool,
    minimum: Distance,
) -> Result<(ItemId, Distance, ItemTag), Error> {
    read(1, 0, 0);
    let n = node.borrow();
    if at >= n.summary.count {
        return Err(Error::InvalidItem);
    }
    let is_tight = inherited_tight || n.lazy;
    match &n.kind {
        Kind::Leaf { records: items, .. } => {
            read(0, 1, 1);
            Ok((
                items[at].id,
                if is_tight {
                    minimum
                } else {
                    items[at].distance
                },
                items[at].tag,
            ))
        }
        Kind::Branch { left, right } => {
            read(1, 0, 0);
            let left_count = left.borrow().summary.count;
            if at < left_count {
                item_at_tagged(left, at, is_tight, minimum)
            } else {
                item_at_tagged(right, at - left_count, is_tight, minimum)
            }
        }
    }
}

/// Append node-local prefixes without exposing lazy covers or walking unrelated
/// leaves.
fn range_prefixes_tagged(
    node: &Link,
    first: usize,
    last: usize,
    inherited_tight: bool,
    minimum: Distance,
    result: &mut Vec<(ItemId, Distance, ItemTag)>,
) {
    if first == last {
        return;
    }
    read(1, 0, 0);
    let n = node.borrow();
    let is_tight = inherited_tight || n.lazy;
    let output_start = result.len();
    match &n.kind {
        Kind::Leaf { records, .. } => {
            read(0, 1, last as u64);
            let mut prefix = Distance::ZERO;
            for (rank, item) in records.iter().take(last).enumerate() {
                prefix = if is_tight {
                    Distance::scaled(rank + 1, minimum)
                } else {
                    prefix.combine(item.distance)
                };
                if rank >= first {
                    result.push((item.id, prefix, item.tag));
                }
            }
        }
        Kind::Branch { left, right } => {
            read(1, 0, 0);
            let left_summary = left.borrow().summary;
            if first < left_summary.count {
                range_prefixes_tagged(
                    left,
                    first,
                    last.min(left_summary.count),
                    is_tight,
                    minimum,
                    result,
                );
            }
            if last > left_summary.count {
                let right_start = result.len();
                range_prefixes_tagged(
                    right,
                    first.saturating_sub(left_summary.count),
                    last - left_summary.count,
                    is_tight,
                    minimum,
                    result,
                );
                if !is_tight {
                    for (_, prefix, _) in &mut result[right_start..] {
                        *prefix = left_summary.distance.combine(*prefix);
                    }
                }
            }
            if is_tight {
                for (offset, (_, prefix, _)) in result[output_start..].iter_mut().enumerate() {
                    *prefix = Distance::scaled(first + offset + 1, minimum);
                }
            }
        }
    }
}

// Find first excess strictly larger than budget and cover its entire prefix.
// Head-excluding zero-excess branches are skipped without opening leaves.
fn compress_node(
    node: &Link,
    budget: &mut Distance,
    minimum: Distance,
    journal: &mut Journal,
) -> Result<bool, Error> {
    journal.0.work.visited_nodes += 1;
    let excess = node.borrow().summary.excess;
    if excess.units() == 0 {
        return Ok(false);
    }
    if !node.borrow().summary.has_head && !(*budget).cmp(excess).is_lt() {
        *budget = budget.minus(excess);
        tight(node, minimum, journal);
        return Ok(false);
    }
    expose(node, minimum, journal);
    if matches!(node.borrow().kind, Kind::Leaf { .. }) {
        journal.save(node);
        let mut stopped = false;
        if let Kind::Leaf {
            records: items,
            meta: has_head,
        } = &mut node.borrow_mut().kind
        {
            journal.0.work.visited_blocks += 1;
            for (i, item) in items.iter_mut().enumerate() {
                journal.0.work.visited_items += 1;
                if *has_head && i == 0 {
                    continue;
                }
                let gap = item.distance.minus(minimum);
                if gap.units() < 0 {
                    return Err(Error::Numerical);
                }
                if !gap.cmp(*budget).is_gt() {
                    *budget = budget.minus(gap);
                    item.distance = minimum;
                } else {
                    item.distance = item.distance.minus(*budget);
                    debug_assert!(item.distance.excess(minimum) >= 0);
                    *budget = Distance::ZERO;
                    stopped = true;
                    break;
                }
            }
        }
        refresh(node, minimum, journal);
        Ok(stopped)
    } else {
        let (left, right) = children(node, minimum, journal);
        let stopped = compress_node(&left, budget, minimum, journal)?
            || compress_node(&right, budget, minimum, journal)?;
        refresh(node, minimum, journal);
        Ok(stopped)
    }
}

/// A queue owns its root. Shallow copies are restricted to the simulator's undo.
pub struct ItemQueue {
    root: Root,
    minimum: Distance,
}

impl ItemQueue {
    pub fn new(minimum_units: i64) -> Self {
        Self {
            root: None,
            minimum: Distance::from_units(minimum_units),
        }
    }
    pub(crate) fn with_minimum(minimum: Distance) -> Self {
        Self {
            root: None,
            minimum,
        }
    }
    pub fn len(&self) -> usize {
        stats(&self.root).count
    }
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }
    pub fn blocks(&self) -> usize {
        stats(&self.root).blocks
    }
    pub fn height(&self) -> usize {
        stats(&self.root).height
    }
    pub fn distance_sum(&self) -> i64 {
        stats(&self.root).distance.units()
    }
    pub(crate) fn remaining_distance(&self, length: Distance) -> Distance {
        length.minus(stats(&self.root).distance)
    }
    pub(crate) fn space_excess(&self, length: Distance, required: Distance) -> i64 {
        self.remaining_distance(length).excess(required)
    }
    pub(crate) fn prefix_offset(&self, count: usize, length: Distance) -> Result<Distance, Error> {
        let sum = if count == 0 {
            Distance::ZERO
        } else {
            prefix_state(
                self.root.as_ref().ok_or(Error::InvalidItem)?,
                count,
                false,
                self.minimum,
            )?
        };
        Ok(sum.minus(length))
    }
    pub(crate) fn translated_head_excess(&self, offset: Distance) -> Option<i64> {
        let root = self.root.as_ref()?;
        let head = prefix_state(root, 1, false, self.minimum).ok()?;
        Some(head.combine(offset).excess(self.minimum))
    }
    pub fn excess(&self) -> i64 {
        stats(&self.root).excess.units()
    }
    pub(crate) fn excess_compensated(&self) -> Distance {
        stats(&self.root).excess
    }
    pub(crate) fn prefix_compensated(&self, count: usize) -> Result<Distance, Error> {
        if count == 0 {
            return Ok(Distance::ZERO);
        }
        prefix_state(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            count,
            false,
            self.minimum,
        )
    }
    pub(crate) fn head_compensated(&self) -> Option<Distance> {
        self.prefix_compensated(1).ok()
    }
    /// Exact read-only descent counting items with `prefix <= dist` from outlet.
    pub(crate) fn ordinal_at_distance(&self, dist: Distance) -> usize {
        fn descend(n: &Link, budget: Distance, tight: bool, minimum: Distance) -> usize {
            read(1, 0, 0);
            let n = n.borrow();
            let tight = tight || n.lazy;
            let sum = if tight {
                Distance::scaled(n.summary.count, minimum)
            } else {
                n.summary.distance
            };
            if sum.cmp(budget).is_le() {
                return n.summary.count;
            }
            match &n.kind {
                Kind::Leaf { records, .. } => {
                    read(0, 1, 0);
                    let mut sum = Distance::ZERO;
                    let mut count = 0;
                    for r in records {
                        read(0, 0, 1);
                        sum = sum.combine(if tight { minimum } else { r.distance });
                        if sum.cmp(budget).is_gt() {
                            break;
                        }
                        count += 1;
                    }
                    count
                }
                Kind::Branch { left, right } => {
                    let a = left.borrow().summary;
                    let sum = if tight {
                        Distance::scaled(a.count, minimum)
                    } else {
                        a.distance
                    };
                    if sum.cmp(budget).is_gt() {
                        descend(left, budget, tight, minimum)
                    } else {
                        a.count + descend(right, budget.minus(sum), tight, minimum)
                    }
                }
            }
        }
        let Some(root) = &self.root else { return 0 };
        descend(root, dist, false, self.minimum)
    }
    /// Preflight and check whether an item can be inserted at `dist` from outlet.
    /// Returns `(ordinal, gap_from_previous, upstream_neighbor_prefix)` if valid.
    pub(crate) fn plan_insert_at(
        &self,
        distance_from_outlet: Distance,
    ) -> Result<(usize, Distance, Option<Distance>), Error> {
        if distance_from_outlet.units() < 0 {
            return Err(Error::InsufficientSpace);
        }
        let ordinal = self.ordinal_at_distance(distance_from_outlet);
        let before = if ordinal == 0 {
            Distance::ZERO
        } else {
            self.prefix_compensated(ordinal)?
        };
        let after = if ordinal < self.len() {
            Some(self.prefix_compensated(ordinal + 1)?)
        } else {
            None
        };
        let gap = distance_from_outlet.minus(before);
        if ordinal > 0 && gap.excess(self.minimum) < 0 {
            return Err(Error::InsufficientSpace);
        }
        if after.is_some_and(|a| a.minus(distance_from_outlet).excess(self.minimum) < 0) {
            return Err(Error::InsufficientSpace);
        }
        Ok((ordinal, gap, after))
    }
    /// O(log B) random-position insertion at exact integer distance from outlet.
    /// Does not modify any tree nodes if validation fails.
    pub fn insert_at(
        &mut self,
        distance_from_outlet: i64,
        id: ItemId,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        self.insert_at_compensated(Distance::from_units(distance_from_outlet), id, journal)
    }
    pub(crate) fn insert_at_compensated(
        &mut self,
        distance_from_outlet: Distance,
        id: ItemId,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        self.insert_at_compensated_tagged(distance_from_outlet, id, ItemTag::DEFAULT, journal)
    }
    pub(crate) fn insert_at_compensated_tagged(
        &mut self,
        distance_from_outlet: Distance,
        id: ItemId,
        tag: ItemTag,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if journal.0.index.0.borrow().contains_key(&id) && !journal.0.retired.contains(&id) {
            return Err(Error::InvalidItem);
        }
        let (ordinal, gap, after) = self.plan_insert_at(distance_from_outlet)?;
        let queue = std::mem::replace(self, Self::with_minimum(self.minimum));
        let (mut front, mut back) = queue.split_at(ordinal, journal)?;
        front.push_compensated_tagged(id, gap, tag, journal)?;
        if let Some(after) = after {
            back.set_head_compensated(after.minus(distance_from_outlet), journal)?;
        }
        *self = Self::join(front, back, journal)?;
        Ok(())
    }
    /// O(log B) removal of a single item by ordinal, preserving exact distances
    /// of all remaining items. Returns `(removed_id, distance_from_outlet, tag)`.
    pub(crate) fn remove_at_tagged(
        &mut self,
        ordinal: usize,
        journal: &mut Journal,
    ) -> Result<(ItemId, Distance, ItemTag), Error> {
        if ordinal >= self.len() {
            return Err(Error::InvalidItem);
        }
        let mut removed = self.remove_range_tagged(ordinal, ordinal + 1, journal)?;
        removed.pop().ok_or(Error::Invariant)
    }
    /// O(log B + (last - first)) removal of contiguous ordinals `[first, last)`,
    /// preserving exact distances of all remaining items.
    pub(crate) fn remove_range_tagged(
        &mut self,
        first: usize,
        last: usize,
        journal: &mut Journal,
    ) -> Result<Vec<(ItemId, Distance, ItemTag)>, Error> {
        if first > last || last > self.len() {
            return Err(Error::InvalidItem);
        }
        if first == last {
            return Ok(Vec::new());
        }
        let removed = self.range_prefixes_tagged(first, last)?;
        let before = if first == 0 {
            Distance::ZERO
        } else {
            self.prefix_compensated(first)?
        };
        let after_removed = self.prefix_compensated(last)?;
        let removed_span = after_removed.minus(before);
        let queue = std::mem::replace(self, Self::with_minimum(self.minimum));
        let (front, rest) = queue.split_at(first, journal)?;
        let (mut middle, mut back) = rest.split_at(last - first, journal)?;
        middle.clear(journal);
        if !back.is_empty() {
            back.shift_head_compensated(removed_span, journal)?;
        }
        *self = Self::join(front, back, journal)?;
        Ok(removed)
    }
    /// Exact integer boundary cut. Equality belongs to the downstream fragment
    /// at an internal boundary.
    pub(crate) fn boundary_ordinal_compensated(
        &self,
        length: Distance,
        at: Distance,
        journal: &mut Journal,
    ) -> Result<usize, Error> {
        fn descend(
            n: &Link,
            budget: Distance,
            tight: bool,
            minimum: Distance,
            j: &mut Journal,
        ) -> usize {
            j.0.work.visited_nodes += 1;
            let n = n.borrow();
            let tight = tight || n.lazy;
            let sum = if tight {
                Distance::scaled(n.summary.count, minimum)
            } else {
                n.summary.distance
            };
            if sum.cmp(budget).is_le() {
                return n.summary.count;
            }
            match &n.kind {
                Kind::Leaf { records, .. } => {
                    j.0.work.visited_blocks += 1;
                    let mut sum = Distance::ZERO;
                    let mut count = 0;
                    for r in records {
                        j.0.work.visited_items += 1;
                        sum = sum.combine(if tight { minimum } else { r.distance });
                        if sum.cmp(budget).is_gt() {
                            break;
                        }
                        count += 1;
                    }
                    count
                }
                Kind::Branch { left, right } => {
                    let a = left.borrow().summary;
                    let sum = if tight {
                        Distance::scaled(a.count, minimum)
                    } else {
                        a.distance
                    };
                    if sum.cmp(budget).is_gt() {
                        descend(left, budget, tight, minimum, j)
                    } else {
                        a.count + descend(right, budget.minus(sum), tight, minimum, j)
                    }
                }
            }
        }
        let Some(root) = &self.root else { return Ok(0) };
        let ordinal = descend(root, length.minus(at), false, self.minimum, journal);
        Ok(ordinal)
    }
    pub fn at(&self, at: usize) -> Result<(ItemId, i64), Error> {
        item_at(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            at,
            false,
            self.minimum,
        )
    }
    pub(crate) fn at_tagged(&self, at: usize) -> Result<(ItemId, Distance, ItemTag), Error> {
        item_at_tagged(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            at,
            false,
            self.minimum,
        )
    }
    pub fn head_tag(&self) -> Option<ItemTag> {
        self.at_tagged(0).ok().map(|x| x.2)
    }
    pub fn prefix_distance(&self, count: usize) -> Result<i64, Error> {
        if count == 0 {
            return Ok(0);
        }
        prefix(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            count,
            false,
            self.minimum,
        )
    }
    pub(crate) fn range_prefixes_tagged(
        &self,
        first: usize,
        last: usize,
    ) -> Result<Vec<(ItemId, Distance, ItemTag)>, Error> {
        if first > last || last > self.len() {
            return Err(Error::InvalidItem);
        }
        let mut result = Vec::with_capacity(last - first);
        if first != last {
            range_prefixes_tagged(
                self.root.as_ref().ok_or(Error::InvalidItem)?,
                first,
                last,
                false,
                self.minimum,
                &mut result,
            );
        }
        Ok(result)
    }
    pub fn head_distance(&self) -> Option<i64> {
        self.at(0).ok().map(|x| x.1)
    }
    pub fn set_owner(&mut self, owner: SegmentId, journal: &mut Journal) {
        if let Some(root) = &self.root {
            parent(root, None, journal);
            journal.save(root);
            root.borrow_mut().owner = Some(owner);
        }
    }
    pub fn set_head_distance(&mut self, distance: i64, journal: &mut Journal) -> Result<(), Error> {
        self.set_head_compensated(Distance::from_units(distance), journal)
    }
    pub(crate) fn set_head_compensated(
        &mut self,
        distance: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if distance.units() < 0 {
            return Err(Error::Numerical);
        }
        let node = first(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            self.minimum,
            journal,
        );
        journal.save(&node);
        if let Kind::Leaf { records: items, .. } = &mut node.borrow_mut().kind {
            items[0].distance = distance;
        }
        refresh_path(&node, self.minimum, journal);
        Ok(())
    }
    pub fn subtract_head(&mut self, movement: i64, journal: &mut Journal) -> Result<(), Error> {
        self.subtract_head_compensated(Distance::from_units(movement), journal)
    }
    pub(crate) fn subtract_head_compensated(
        &mut self,
        movement: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if movement.units() < 0 {
            return Err(Error::Numerical);
        }
        let node = first(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            self.minimum,
            journal,
        );
        journal.save(&node);
        if let Kind::Leaf { records: items, .. } = &mut node.borrow_mut().kind {
            items[0].distance = items[0].distance.minus(movement);
            if items[0].distance.units() < 0 {
                return Err(Error::Numerical);
            }
        }
        refresh_path(&node, self.minimum, journal);
        Ok(())
    }
    /// Translate a boundary head in exact integer units.
    pub(crate) fn shift_head_compensated(
        &mut self,
        offset: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        let node = first(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            self.minimum,
            journal,
        );
        journal.save(&node);
        if let Kind::Leaf { records: items, .. } = &mut node.borrow_mut().kind {
            items[0].distance = items[0].distance.combine(offset);
            if items[0].distance.units() < 0 {
                return Err(Error::Numerical);
            }
        }
        refresh_path(&node, self.minimum, journal);
        Ok(())
    }
    pub fn push(&mut self, id: ItemId, distance: i64, journal: &mut Journal) -> Result<(), Error> {
        self.push_compensated(id, Distance::from_units(distance), journal)
    }
    pub(crate) fn push_compensated(
        &mut self,
        id: ItemId,
        distance: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        self.push_compensated_tagged(id, distance, ItemTag::DEFAULT, journal)
    }
    pub(crate) fn push_compensated_tagged(
        &mut self,
        id: ItemId,
        distance: Distance,
        tag: ItemTag,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if journal.0.index.0.borrow().contains_key(&id) && !journal.0.retired.contains(&id) {
            return Err(Error::InvalidItem);
        }
        if distance.units() < 0 || (!self.is_empty() && distance.excess(self.minimum) < 0) {
            return Err(Error::InsufficientSpace);
        }
        let item = Item { id, distance, tag };
        if let Some(root) = &self.root {
            let tail = last(root, self.minimum, journal);
            let full = tail.borrow().summary.count == CAPACITY;
            if full {
                let mut items = VecDeque::with_capacity(CAPACITY);
                items.push_back(item);
                let new_leaf = leaf(items, false, self.minimum, journal);
                self.root = join_roots(self.root.take(), Some(new_leaf), self.minimum, journal);
                parent(self.root.as_ref().unwrap(), None, journal);
            } else {
                journal.save(&tail);
                if let Kind::Leaf { records: items, .. } = &mut tail.borrow_mut().kind {
                    items.push_back(item);
                }
                journal.put_index(id, &tail);
                refresh_path(&tail, self.minimum, journal);
            }
        } else {
            let mut items = VecDeque::with_capacity(CAPACITY);
            items.push_back(item);
            self.root = Some(leaf(items, true, self.minimum, journal));
        }
        journal.0.work.pushes += 1;
        Ok(())
    }
    pub fn pop(&mut self, journal: &mut Journal) -> Result<Option<ItemId>, Error> {
        if self.is_empty() {
            return Ok(None);
        }
        if self.head_distance() != Some(0) {
            return Err(Error::Invariant);
        }
        let node = first(self.root.as_ref().unwrap(), self.minimum, journal);
        journal.save(&node);
        let (id, empty) = match &mut node.borrow_mut().kind {
            Kind::Leaf { records: items, .. } => (items.pop_front().unwrap().id, items.is_empty()),
            _ => unreachable!(),
        };
        journal.0.retired.insert(id);
        if empty {
            let (_, rest) = split_root(self.root.take(), 0, self.minimum, journal);
            // The leaf has zero count after mutation; remove it by the AVL boundary path.
            self.root = remove_empty_first(rest.unwrap(), self.minimum, journal);
            make_head(&self.root, true, self.minimum, journal);
            journal.0.work.released_nodes += 1;
        } else {
            refresh_path(&node, self.minimum, journal);
        }
        journal.0.work.pops += 1;
        Ok(Some(id))
    }
    /// Removes every identity in O(items + nodes); no repeated head deletion.
    /// Clear the mutable root and defer identity deletion to frame completion.
    pub(crate) fn clear(&mut self, journal: &mut Journal) {
        self.clear_with(journal, |_| {});
    }
    pub(crate) fn clear_with(&mut self, journal: &mut Journal, mut visit: impl FnMut(ItemId)) {
        let mut stack: Vec<_> = self.root.take().into_iter().collect();
        while let Some(node) = stack.pop() {
            journal.0.work.visited_nodes += 1;
            journal.0.work.released_nodes += 1;
            match &node.borrow().kind {
                Kind::Branch { left, right } => {
                    stack.push(left.clone());
                    stack.push(right.clone());
                }
                Kind::Leaf { records: items, .. } => {
                    journal.0.work.visited_blocks += 1;
                    journal.0.work.visited_items += items.len() as u64;
                    for item in items {
                        visit(item.id);
                        journal.0.retired.insert(item.id);
                        journal.0.work.pops += 1;
                    }
                }
            }
        }
    }
    pub fn compress(&mut self, movement: i64, journal: &mut Journal) -> Result<(), Error> {
        self.compress_compensated(Distance::from_units(movement), journal)
    }
    pub(crate) fn compress_compensated(
        &mut self,
        movement: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if movement.units() < 0 {
            return Err(Error::Numerical);
        }
        if let Some(root) = &self.root {
            let mut budget = movement;
            compress_node(root, &mut budget, self.minimum, journal)?;
        }
        Ok(())
    }
    pub fn split_at(mut self, at: usize, journal: &mut Journal) -> Result<(Self, Self), Error> {
        if at > self.len() {
            return Err(Error::InvalidCut);
        }
        let (front, back) = split_root(self.root.take(), at, self.minimum, journal);
        make_head(&front, true, self.minimum, journal);
        make_head(&back, true, self.minimum, journal);
        Ok((
            Self {
                root: front,
                minimum: self.minimum,
            },
            Self {
                root: back,
                minimum: self.minimum,
            },
        ))
    }
    pub fn join(mut front: Self, mut back: Self, journal: &mut Journal) -> Result<Self, Error> {
        if front.minimum != back.minimum {
            return Err(Error::InvalidConfig);
        }
        if front.is_empty() {
            return Ok(back);
        }
        if back.is_empty() {
            return Ok(front);
        }
        if back.translated_head_excess(Distance::ZERO).unwrap() < 0 {
            return Err(Error::InsufficientSpace);
        }
        let minimum = front.minimum;
        make_head(&back.root, false, minimum, journal);
        let root = avl_rope::join_packed(
            &mut ItemStructure { minimum, journal },
            front.root.take(),
            back.root.take(),
        );
        if let Some(root) = &root {
            parent(root, None, journal);
        }
        Ok(Self { root, minimum })
    }
    /// Exact integer single descent for segment cuts.
    pub(crate) fn cut_ordinal(
        &self,
        length: Distance,
        at: Distance,
        journal: &mut Journal,
    ) -> Result<usize, Error> {
        self.boundary_ordinal_compensated(length, at, journal)
    }
    /// Explicit full diagnostic; never called on the frame/edit hot path.
    pub fn validate(&self) -> Result<(), Error> {
        let Some(root) = &self.root else {
            return Ok(());
        };
        let mut leaves = Vec::new();
        validate_node(root, None, false, self.minimum, &mut leaves)?;
        for (i, (count, has_head)) in leaves.iter().enumerate() {
            if *count == 0
                || *count > CAPACITY
                || (i > 0 && i + 1 < leaves.len() && *count < CAPACITY / 2)
                || *has_head != (i == 0)
            {
                return Err(Error::Invariant);
            }
        }
        Ok(())
    }
}

fn remove_empty_first(node: Link, minimum: Distance, journal: &mut Journal) -> Root {
    avl_rope::remove_first(&mut ItemStructure { minimum, journal }, node)
}

fn validate_node(
    node: &Link,
    expected_parent: Option<&Link>,
    inherited_tight: bool,
    minimum: Distance,
    leaves: &mut Vec<(usize, bool)>,
) -> Result<Summary, Error> {
    let n = node.borrow();
    if match (n.parent.upgrade(), expected_parent) {
        (None, None) => false,
        (Some(p), Some(expected)) => !Rc::ptr_eq(&p, expected),
        _ => true,
    } {
        return Err(Error::Invariant);
    }
    let is_tight = inherited_tight || n.lazy;
    let actual = match &n.kind {
        Kind::Leaf {
            records: items,
            meta: has_head,
        } => {
            leaves.push((items.len(), *has_head));
            for (i, item) in items.iter().enumerate() {
                let distance = if is_tight { minimum } else { item.distance };
                if distance.units() < 0
                    || ((!*has_head || i > 0) && !is_tight && item.distance.excess(minimum) < 0)
                {
                    return Err(Error::Numerical);
                }
            }
            Summary {
                height: 1,
                count: items.len(),
                blocks: 1,
                distance: if is_tight {
                    Distance::scaled(items.len(), minimum)
                } else {
                    distance_sum(items.iter())
                },
                excess: if is_tight {
                    Distance::ZERO
                } else {
                    items
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| !(*has_head && *i == 0))
                        .fold(Distance::ZERO, |sum, (_, x)| {
                            sum.combine(x.distance.minus(minimum))
                        })
                },
                has_head: *has_head,
            }
        }
        Kind::Branch { left, right } => {
            let a = validate_node(left, Some(node), is_tight, minimum, leaves)?;
            let b = validate_node(right, Some(node), is_tight, minimum, leaves)?;
            if a.height.abs_diff(b.height) > 1 {
                return Err(Error::Invariant);
            }
            Summary {
                height: 1 + a.height.max(b.height),
                count: a.count + b.count,
                blocks: a.blocks + b.blocks,
                distance: a.distance.combine(b.distance),
                excess: a.excess.combine(b.excess),
                has_head: a.has_head || b.has_head,
            }
        }
    };
    if actual.height != n.summary.height
        || actual.count != n.summary.count
        || actual.blocks != n.summary.blocks
        || (!inherited_tight
            && (actual.distance != n.summary.distance || actual.excess != n.summary.excess))
    {
        return Err(Error::Invariant);
    }
    Ok(actual)
}

#[cfg(test)]
mod seam_tests {
    use super::*;

    const MIN: Distance = Distance::from_units(960_000);

    #[test]
    fn sequential_prefixes_preserve_exact_units_and_lazy_tree_state() {
        let index = Index::default();
        let mut journal = Journal::new(index);
        let mut next = 0;
        let queue = built(&[64; 16], &mut next, &mut journal);
        let root = queue.root.as_ref().unwrap();
        if let Kind::Branch { right, .. } = &root.borrow().kind {
            tight(right, MIN, &mut journal);
        }
        refresh(root, MIN, &mut journal);
        journal.commit();
        let mut original = Vec::new();
        records(root, false, &mut original);
        let mut original_leaves = Vec::new();
        leaves(root, &mut original_leaves);
        let flags: Vec<bool> = original_leaves
            .iter()
            .map(|leaf| leaf.borrow().lazy)
            .collect();
        for (first, last) in [(0, 0), (0, 1024), (61, 67), (125, 701), (1000, 1024)] {
            let expected: Vec<_> = (first..last)
                .map(|rank| {
                    let prefix = queue.prefix_compensated(rank + 1).unwrap();
                    (queue.at(rank).unwrap().0, prefix.units())
                })
                .collect();
            let actual: Vec<_> = queue
                .range_prefixes_tagged(first, last)
                .unwrap()
                .into_iter()
                .map(|(id, prefix, _)| (id, prefix.units()))
                .collect();
            assert_eq!(actual, expected, "range {first}..{last}");
        }
        let mut after = Vec::new();
        records(root, false, &mut after);
        assert_eq!(after, original);
        assert_eq!(
            flags,
            original_leaves
                .iter()
                .map(|leaf| leaf.borrow().lazy)
                .collect::<Vec<_>>()
        );
    }

    fn leaves(node: &Link, result: &mut Vec<Link>) {
        match &node.borrow().kind {
            Kind::Leaf { .. } => result.push(node.clone()),
            Kind::Branch { left, right } => {
                leaves(left, result);
                leaves(right, result);
            }
        }
    }
    fn records(node: &Link, inherited: bool, result: &mut Vec<(ItemId, i64)>) {
        let n = node.borrow();
        let covered = inherited || n.lazy;
        match &n.kind {
            Kind::Leaf { records: items, .. } => {
                for item in items {
                    let d = if covered { MIN } else { item.distance };
                    result.push((item.id, d.units()));
                }
            }
            Kind::Branch { left, right } => {
                records(left, covered, result);
                records(right, covered, result);
            }
        }
    }
    fn built(sizes: &[usize], next: &mut u64, journal: &mut Journal) -> ItemQueue {
        let mut root = None;
        for (block, &size) in sizes.iter().enumerate() {
            let mut items = VecDeque::with_capacity(CAPACITY);
            for _ in 0..size {
                *next += 1;
                items.push_back(Item {
                    id: ItemId(*next),
                    distance: Distance::from_units(MIN.units() + 7),
                    tag: ItemTag::DEFAULT,
                });
            }
            let node = leaf(items, block == 0, MIN, journal);
            if block > 0 && block % 2 == 0 {
                tight(&node, MIN, journal);
            }
            root = join_roots(root, Some(node), MIN, journal);
        }
        make_head(&root, true, MIN, journal);
        ItemQueue { root, minimum: MIN }
    }

    #[test]
    fn exact_four_leaf_window_preserves_outside_nodes_and_units() {
        for (front_sizes, back_sizes, expected) in [
            (vec![1], vec![1], vec![2]),
            (vec![32, 1], vec![1, 32], vec![33, 33]),
            (vec![64, 1], vec![1, 64], vec![44, 43, 43]),
            (vec![64, 32, 1], vec![1, 32, 64], vec![64, 33, 33, 64]),
            (vec![64, 64, 1], vec![1, 64, 64], vec![64, 44, 43, 43, 64]),
            (vec![10], vec![20, 64], vec![47, 47]),
        ] {
            let index = Index::default();
            let mut journal = Journal::new(index.clone());
            let mut next = 0;
            let front = built(&front_sizes, &mut next, &mut journal);
            let back = built(&back_sizes, &mut next, &mut journal);
            let mut original = Vec::new();
            records(front.root.as_ref().unwrap(), false, &mut original);
            records(back.root.as_ref().unwrap(), false, &mut original);
            let mut old_front = Vec::new();
            let mut old_back = Vec::new();
            leaves(front.root.as_ref().unwrap(), &mut old_front);
            leaves(back.root.as_ref().unwrap(), &mut old_back);
            let outside: Vec<_> = old_front
                .iter()
                .take(old_front.len().saturating_sub(2))
                .chain(old_back.iter().skip(2))
                .cloned()
                .collect();
            let outside_records: Vec<_> = outside
                .iter()
                .map(|n| {
                    let mut result = Vec::new();
                    records(n, false, &mut result);
                    (n.borrow().lazy, result)
                })
                .collect();
            journal.commit();
            let mut journal = Journal::new(index);
            let joined = ItemQueue::join(front, back, &mut journal).unwrap();
            let mut actual = Vec::new();
            records(joined.root.as_ref().unwrap(), false, &mut actual);
            assert_eq!(actual, original);
            let mut new_leaves = Vec::new();
            leaves(joined.root.as_ref().unwrap(), &mut new_leaves);
            assert_eq!(
                new_leaves
                    .iter()
                    .map(|n| n.borrow().summary.count)
                    .collect::<Vec<_>>(),
                expected
            );
            for (node, old) in outside.iter().zip(outside_records) {
                assert!(new_leaves.iter().any(|new| Rc::ptr_eq(new, node)));
                let mut actual = Vec::new();
                records(node, false, &mut actual);
                assert_eq!((node.borrow().lazy, actual), old);
            }
            let moved: usize = front_sizes.iter().rev().take(2).sum::<usize>()
                + back_sizes.iter().take(2).sum::<usize>();
            assert_eq!(journal.work().moved_items, moved as u64);
            assert!(moved <= 256);
            joined.validate().unwrap();
            journal.commit();
        }
    }

    #[test]
    fn item_size_stays_compact_with_tag() {
        assert_eq!(std::mem::size_of::<Item>(), 24);
    }
}
