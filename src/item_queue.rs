//! AVL rope with fixed-capacity circular leaves. All mutations have local undo.
use crate::{Error, ItemId, SegmentId};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, LinkedList, VecDeque};
use std::rc::{Rc, Weak};

pub const CAPACITY: usize = 64;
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
fn read(nodes: u64, blocks: u64, items: u64) {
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
type Link = Rc<NodeCell>;
type Root = Option<Link>;
struct NodeCell(RefCell<Node>);
impl std::ops::Deref for NodeCell {
    type Target = RefCell<Node>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for NodeCell {
    fn drop(&mut self) {
        crate::allocation::released();
    }
}
fn allocate_node(node: Node) -> Link {
    crate::allocation::created(std::mem::size_of::<NodeCell>() + 2 * std::mem::size_of::<usize>());
    Rc::new(NodeCell(RefCell::new(node)))
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Distance {
    main: f64,
    correction: f64,
}

impl Distance {
    pub(crate) fn new(value: f64) -> Self {
        Self {
            main: value,
            correction: 0.0,
        }
    }

    pub(crate) fn add(&mut self, change: f64) {
        let sum = self.main + change;
        let part = sum - self.main;
        let error = (self.main - (sum - part)) + (change - part);
        let low = self.correction + error;
        self.main = sum + low;
        self.correction = low - (self.main - sum);
    }

    pub(crate) fn combine(mut self, other: Self) -> Self {
        self.add(other.main);
        self.add(other.correction);
        self
    }
    pub(crate) fn scaled(count: usize, minimum: f64) -> Self {
        let main = count as f64 * minimum;
        Self {
            main,
            correction: (count as f64).mul_add(minimum, -main),
        }
    }
    pub(crate) fn value(self) -> f64 {
        self.main + self.correction
    }
    fn excess(self, minimum: f64) -> f64 {
        (self.main - minimum) + self.correction
    }
    pub(crate) fn minus(self, other: Self) -> Self {
        self.combine(Self {
            main: -other.main,
            correction: -other.correction,
        })
    }
    pub(crate) fn cmp(self, other: Self) -> std::cmp::Ordering {
        let diff = self.minus(other);
        diff.main
            .partial_cmp(&0.0)
            .expect("finite compensated distance")
            .then_with(|| {
                diff.correction
                    .partial_cmp(&0.0)
                    .expect("finite correction")
            })
    }
    pub(crate) fn min(self, other: Self) -> Self {
        if self.cmp(other).is_gt() { other } else { self }
    }
    pub(crate) fn max(self, other: Self) -> Self {
        if self.cmp(other).is_lt() { other } else { self }
    }
}

#[derive(Clone, Debug)]
struct Item {
    id: ItemId,
    distance: Distance,
}

#[derive(Clone)]
enum Kind {
    Leaf {
        items: VecDeque<Item>,
        has_head: bool,
    },
    Branch {
        left: Link,
        right: Link,
    },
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

#[derive(Clone)]
struct Node {
    kind: Kind,
    summary: Summary,
    tight: bool,
    parent: Weak<NodeCell>,
    owner: Option<SegmentId>,
    minimum: f64,
}

#[derive(Clone, Default)]
pub struct Index(Rc<RefCell<BTreeMap<ItemId, Weak<NodeCell>>>>);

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

    /// Uses the same root-to-leaf summation order as cut boundary queries.
    /// Reads lazy flags without materializing leaves.
    pub fn locate(&self, id: ItemId) -> Result<(SegmentId, f64), Error> {
        let (owner, distance) = self.locate_compensated(id)?;
        Ok((owner, distance.value()))
    }
    pub(crate) fn locate_compensated(&self, id: ItemId) -> Result<(SegmentId, Distance), Error> {
        let leaf = self
            .0
            .borrow()
            .get(&id)
            .and_then(Weak::upgrade)
            .ok_or(Error::InvalidItem)?;
        let slot = match &leaf.borrow().kind {
            Kind::Leaf { items, .. } => items
                .iter()
                .position(|x| x.id == id)
                .ok_or(Error::InvalidItem)?,
            _ => return Err(Error::Invariant),
        };
        let mut ordinal = slot;
        let mut current = leaf;
        loop {
            let parent = current.borrow().parent.upgrade();
            let Some(parent) = parent else { break };
            if let Kind::Branch { left, right } = &parent.borrow().kind
                && Rc::ptr_eq(right, &current)
            {
                ordinal += left.borrow().summary.count;
            }
            current = parent;
        }
        let owner = current.borrow().owner.ok_or(Error::InvalidItem)?;
        let minimum = current.borrow().minimum;
        Ok((owner, prefix_state(&current, ordinal + 1, false, minimum)?))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Work {
    pub read_nodes: u64,
    pub read_blocks: u64,
    pub read_items: u64,
    pub visited_nodes: u64,
    pub visited_blocks: u64,
    pub visited_items: u64,
    pub lazy_covers: u64,
    pub moved_items: u64,
    pub undo_entries: u64,
    pub undo_released: u64,
    pub undo_restored: u64,
    pub allocated_nodes: u64,
    pub released_nodes: u64,
    pub numerical_repairs: u64,
    pub pushes: u64,
    pub pops: u64,
}

enum Undo {
    Node(Link, Node),
    Index(ItemId, Option<Weak<NodeCell>>),
}

/// A linked log never relocates existing entries. Old nodes and consumed
/// index entries remain alive until all fallible checks have passed.
pub struct Journal {
    index: Index,
    entries: LinkedList<Undo>,
    retired: BTreeSet<ItemId>,
    work: Work,
}

impl Journal {
    pub fn new(index: Index) -> Self {
        Self {
            index,
            entries: LinkedList::new(),
            retired: BTreeSet::new(),
            work: Work::default(),
        }
    }
    pub fn work(&self) -> Work {
        self.work
    }
    pub fn numerical_repair(&mut self) {
        self.work.numerical_repairs += 1;
    }
    fn save(&mut self, node: &Link) {
        self.entries
            .push_back(Undo::Node(node.clone(), node.borrow().clone()));
        self.work.undo_entries += 1;
        self.work.visited_nodes += 1;
    }
    fn put_index(&mut self, id: ItemId, node: &Link) {
        let old = self.index.0.borrow_mut().insert(id, Rc::downgrade(node));
        self.entries.push_back(Undo::Index(id, old));
        self.work.undo_entries += 1;
        self.retired.remove(&id);
    }
    pub fn rollback(mut self) -> Work {
        self.work.undo_restored += self.entries.len() as u64;
        while let Some(entry) = self.entries.pop_back() {
            match entry {
                Undo::Node(node, old) => *node.borrow_mut() = old,
                Undo::Index(id, Some(old)) => {
                    self.index.0.borrow_mut().insert(id, old);
                }
                Undo::Index(id, None) => {
                    self.index.0.borrow_mut().remove(&id);
                }
            }
        }
        self.work
    }
    pub fn commit(mut self) -> Work {
        for id in &self.retired {
            self.index.0.borrow_mut().remove(id);
        }
        // Dropping snapshots releases only nodes touched by this transaction.
        self.work.undo_released += self.entries.len() as u64;
        self.entries.clear();
        self.work
    }
}

fn stats(root: &Root) -> Summary {
    read(u64::from(root.is_some()), 0, 0);
    root.as_ref()
        .map_or(Summary::default(), |n| n.borrow().summary)
}

fn distance_sum<'a>(items: impl Iterator<Item = &'a Item>) -> Distance {
    items.fold(Distance::default(), |sum, item| sum.combine(item.distance))
}

fn refresh(node: &Link, minimum: f64, journal: &mut Journal) {
    journal.save(node);
    let mut n = node.borrow_mut();
    n.summary = match &n.kind {
        Kind::Leaf { items, has_head } => {
            journal.work.visited_blocks += 1;
            journal.work.visited_items += items.len() as u64;
            Summary {
                height: 1,
                count: items.len(),
                blocks: 1,
                distance: distance_sum(items.iter()),
                excess: items
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !(*has_head && *i == 0))
                    .fold(Distance::default(), |sum, (_, x)| {
                        sum.combine(x.distance.minus(Distance::new(minimum)))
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

fn tight(node: &Link, minimum: f64, journal: &mut Journal) {
    journal.save(node);
    let mut n = node.borrow_mut();
    n.tight = true;
    n.summary.distance = Distance::scaled(n.summary.count, minimum);
    n.summary.excess = Distance::default();
    journal.work.lazy_covers += 1;
}

fn expose(node: &Link, minimum: f64, journal: &mut Journal) {
    if !node.borrow().tight {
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
        if let Kind::Leaf { items, has_head } = &mut node.borrow_mut().kind {
            debug_assert!(!*has_head);
            journal.work.visited_blocks += 1;
            journal.work.visited_items += items.len() as u64;
            for item in items {
                item.distance = Distance::new(minimum);
            }
        }
    }
    journal.save(node);
    node.borrow_mut().tight = false;
}

fn children(node: &Link, minimum: f64, journal: &mut Journal) -> (Link, Link) {
    expose(node, minimum, journal);
    match &node.borrow().kind {
        Kind::Branch { left, right } => (left.clone(), right.clone()),
        _ => unreachable!("branch required"),
    }
}

fn leaf(items: VecDeque<Item>, has_head: bool, minimum: f64, journal: &mut Journal) -> Link {
    let node = allocate_node(Node {
        kind: Kind::Leaf { items, has_head },
        summary: Summary::default(),
        tight: false,
        parent: Weak::new(),
        owner: None,
        minimum,
    });
    journal.work.allocated_nodes += 1;
    if let Kind::Leaf { items, .. } = &node.borrow().kind {
        for item in items {
            journal.put_index(item.id, &node);
        }
    }
    refresh(&node, minimum, journal);
    node
}

fn branch(left: Link, right: Link, minimum: f64, journal: &mut Journal) -> Link {
    let node = allocate_node(Node {
        kind: Kind::Branch {
            left: left.clone(),
            right: right.clone(),
        },
        summary: Summary::default(),
        tight: false,
        parent: Weak::new(),
        owner: None,
        minimum,
    });
    journal.work.allocated_nodes += 1;
    parent(&left, Some(&node), journal);
    parent(&right, Some(&node), journal);
    refresh(&node, minimum, journal);
    node
}

fn replace_children(node: &Link, left: Link, right: Link, minimum: f64, journal: &mut Journal) {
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

fn balance(node: Link, minimum: f64, journal: &mut Journal) -> Link {
    let (left, right) = children(&node, minimum, journal);
    let lh = left.borrow().summary.height;
    let rh = right.borrow().summary.height;
    if lh > rh + 1 {
        let (ll, lr) = children(&left, minimum, journal);
        if ll.borrow().summary.height >= lr.borrow().summary.height {
            replace_children(&node, lr, right, minimum, journal);
            replace_children(&left, ll, node, minimum, journal);
            left
        } else {
            let (lrl, lrr) = children(&lr, minimum, journal);
            replace_children(&left, ll, lrl, minimum, journal);
            replace_children(&node, lrr, right, minimum, journal);
            replace_children(&lr, left, node, minimum, journal);
            lr
        }
    } else if rh > lh + 1 {
        let (rl, rr) = children(&right, minimum, journal);
        if rr.borrow().summary.height >= rl.borrow().summary.height {
            replace_children(&node, left, rl, minimum, journal);
            replace_children(&right, node, rr, minimum, journal);
            right
        } else {
            let (rll, rlr) = children(&rl, minimum, journal);
            replace_children(&node, left, rll, minimum, journal);
            replace_children(&right, rlr, rr, minimum, journal);
            replace_children(&rl, node, right, minimum, journal);
            rl
        }
    } else {
        node
    }
}

fn join_roots(a: Root, b: Root, minimum: f64, journal: &mut Journal) -> Root {
    match (a, b) {
        (None, b) => b,
        (a, None) => a,
        (Some(a), Some(b)) => {
            journal.work.visited_nodes += 1;
            let ah = a.borrow().summary.height;
            let bh = b.borrow().summary.height;
            if ah > bh + 1 {
                let (left, right) = children(&a, minimum, journal);
                let new_right = join_roots(Some(right), Some(b), minimum, journal).unwrap();
                replace_children(&a, left, new_right, minimum, journal);
                Some(balance(a, minimum, journal))
            } else if bh > ah + 1 {
                let (left, right) = children(&b, minimum, journal);
                let new_left = join_roots(Some(a), Some(left), minimum, journal).unwrap();
                replace_children(&b, new_left, right, minimum, journal);
                Some(balance(b, minimum, journal))
            } else {
                Some(branch(a, b, minimum, journal))
            }
        }
    }
}

fn split_root(root: Root, at: usize, minimum: f64, journal: &mut Journal) -> (Root, Root) {
    let Some(node) = root else {
        return (None, None);
    };
    journal.work.visited_nodes += 1;
    let count = node.borrow().summary.count;
    if at == 0 {
        return (None, Some(node));
    }
    if at == count {
        return (Some(node), None);
    }
    expose(&node, minimum, journal);
    if matches!(node.borrow().kind, Kind::Leaf { .. }) {
        journal.save(&node);
        let (back, has_head) = match &mut node.borrow_mut().kind {
            Kind::Leaf { items, has_head } => {
                journal.work.moved_items += items.len() as u64;
                (items.split_off(at), *has_head)
            }
            _ => unreachable!(),
        };
        refresh(&node, minimum, journal);
        let back = leaf(back, false, minimum, journal);
        debug_assert!(!has_head || at > 0);
        (Some(node), Some(back))
    } else {
        let (left, right) = children(&node, minimum, journal);
        let left_count = left.borrow().summary.count;
        journal.work.released_nodes += 1;
        if at < left_count {
            let (a, b) = split_root(Some(left), at, minimum, journal);
            (a, join_roots(b, Some(right), minimum, journal))
        } else if at == left_count {
            (Some(left), Some(right))
        } else {
            let (a, b) = split_root(Some(right), at - left_count, minimum, journal);
            (join_roots(Some(left), a, minimum, journal), b)
        }
    }
}

fn first(node: &Link, minimum: f64, journal: &mut Journal) -> Link {
    journal.work.visited_nodes += 1;
    expose(node, minimum, journal);
    let next = match &node.borrow().kind {
        Kind::Branch { left, .. } => Some(left.clone()),
        _ => None,
    };
    next.map_or_else(|| node.clone(), |n| first(&n, minimum, journal))
}

fn last(node: &Link, minimum: f64, journal: &mut Journal) -> Link {
    journal.work.visited_nodes += 1;
    expose(node, minimum, journal);
    let next = match &node.borrow().kind {
        Kind::Branch { right, .. } => Some(right.clone()),
        _ => None,
    };
    next.map_or_else(|| node.clone(), |n| last(&n, minimum, journal))
}

fn refresh_path(node: &Link, minimum: f64, journal: &mut Journal) {
    refresh(node, minimum, journal);
    let mut current = node.borrow().parent.upgrade();
    while let Some(node) = current {
        refresh(&node, minimum, journal);
        current = node.borrow().parent.upgrade();
    }
}

fn make_head(root: &Root, is_head: bool, minimum: f64, journal: &mut Journal) {
    if let Some(root) = root {
        parent(root, None, journal);
        let node = first(root, minimum, journal);
        journal.save(&node);
        if let Kind::Leaf { has_head, .. } = &mut node.borrow_mut().kind {
            *has_head = is_head;
        }
        refresh_path(&node, minimum, journal);
    }
}

fn prefix(node: &Link, count: usize, inherited_tight: bool, minimum: f64) -> Result<f64, Error> {
    Ok(prefix_state(node, count, inherited_tight, minimum)?.value())
}

fn prefix_state(
    node: &Link,
    count: usize,
    inherited_tight: bool,
    minimum: f64,
) -> Result<Distance, Error> {
    read(1, 0, 0);
    let n = node.borrow();
    if count > n.summary.count {
        return Err(Error::InvalidItem);
    }
    if count == 0 {
        return Ok(Distance::default());
    }
    let is_tight = inherited_tight || n.tight;
    if is_tight {
        return Ok(Distance::scaled(count, minimum));
    }
    if count == n.summary.count {
        return Ok(n.summary.distance);
    }
    match &n.kind {
        Kind::Leaf { items, .. } => {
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
    minimum: f64,
) -> Result<(ItemId, f64), Error> {
    read(1, 0, 0);
    let n = node.borrow();
    if at >= n.summary.count {
        return Err(Error::InvalidItem);
    }
    let is_tight = inherited_tight || n.tight;
    match &n.kind {
        Kind::Leaf { items, .. } => {
            read(0, 1, 1);
            Ok((
                items[at].id,
                if is_tight {
                    minimum
                } else {
                    items[at].distance.value()
                },
            ))
        }
        Kind::Branch { left, right } => {
            read(1, 0, 0);
            let left_count = left.borrow().summary.count;
            if at < left_count {
                item_at(left, at, is_tight, minimum)
            } else {
                item_at(right, at - left_count, is_tight, minimum)
            }
        }
    }
}

// Find first excess strictly larger than budget and cover its entire prefix.
// Head-excluding zero-excess branches are skipped without opening leaves.
fn compress_node(
    node: &Link,
    budget: &mut Distance,
    minimum: f64,
    journal: &mut Journal,
) -> Result<bool, Error> {
    journal.work.visited_nodes += 1;
    let excess = node.borrow().summary.excess;
    if excess.value() == 0.0 {
        return Ok(false);
    }
    if !node.borrow().summary.has_head && !budget.cmp(excess).is_lt() {
        *budget = budget.minus(excess);
        tight(node, minimum, journal);
        return Ok(false);
    }
    expose(node, minimum, journal);
    if matches!(node.borrow().kind, Kind::Leaf { .. }) {
        journal.save(node);
        let mut stopped = false;
        if let Kind::Leaf { items, has_head } = &mut node.borrow_mut().kind {
            journal.work.visited_blocks += 1;
            for (i, item) in items.iter_mut().enumerate() {
                journal.work.visited_items += 1;
                if *has_head && i == 0 {
                    continue;
                }
                let gap = item.distance.minus(Distance::new(minimum));
                if gap.cmp(Distance::default()).is_lt() {
                    return Err(Error::Numerical);
                }
                if !gap.cmp(*budget).is_gt() {
                    *budget = budget.minus(gap);
                    item.distance = Distance::new(minimum);
                } else {
                    item.distance = item.distance.minus(*budget);
                    if item.distance.excess(minimum) < 0.0 {
                        if item.distance.excess(minimum) < -1e-7 {
                            return Err(Error::Numerical);
                        }
                        item.distance = Distance::new(minimum);
                        journal.work.numerical_repairs += 1;
                    }
                    *budget = Distance::default();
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
    minimum: f64,
}

impl ItemQueue {
    pub fn new(minimum: f64) -> Self {
        Self {
            root: None,
            minimum,
        }
    }
    pub(crate) fn snapshot(&self) -> Self {
        Self {
            root: self.root.clone(),
            minimum: self.minimum,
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
    pub fn distance_sum(&self) -> f64 {
        stats(&self.root).distance.value()
    }
    pub(crate) fn remaining_distance(&self, length: f64) -> Distance {
        let sum = stats(&self.root).distance;
        let mut remaining = Distance::new(length);
        remaining.add(-sum.main);
        remaining.add(-sum.correction);
        remaining
    }
    pub(crate) fn space_excess(&self, length: f64, required: f64) -> f64 {
        self.remaining_distance(length).excess(required)
    }
    pub(crate) fn prefix_offset(&self, count: usize, length: f64) -> Result<Distance, Error> {
        let mut sum = if count == 0 {
            Distance::default()
        } else {
            prefix_state(
                self.root.as_ref().ok_or(Error::InvalidItem)?,
                count,
                false,
                self.minimum,
            )?
        };
        sum.add(-length);
        Ok(sum)
    }
    pub(crate) fn translated_head_excess(&self, offset: Distance) -> Option<f64> {
        let root = self.root.as_ref()?;
        // The first prefix contains just the head and respects lazy state.
        let head = prefix_state(root, 1, false, self.minimum).ok()?;
        Some(head.combine(offset).excess(self.minimum))
    }
    pub fn excess(&self) -> f64 {
        stats(&self.root).excess.value()
    }
    pub(crate) fn excess_compensated(&self) -> Distance {
        stats(&self.root).excess
    }
    pub(crate) fn prefix_compensated(&self, count: usize) -> Result<Distance, Error> {
        if count == 0 {
            return Ok(Distance::default());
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
    pub fn at(&self, at: usize) -> Result<(ItemId, f64), Error> {
        item_at(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            at,
            false,
            self.minimum,
        )
    }
    pub fn prefix_distance(&self, count: usize) -> Result<f64, Error> {
        if count == 0 {
            return Ok(0.0);
        }
        prefix(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            count,
            false,
            self.minimum,
        )
    }
    pub fn head_distance(&self) -> Option<f64> {
        self.at(0).ok().map(|x| x.1)
    }
    pub fn set_owner(&mut self, owner: SegmentId, journal: &mut Journal) {
        if let Some(root) = &self.root {
            parent(root, None, journal);
            journal.save(root);
            root.borrow_mut().owner = Some(owner);
        }
    }
    pub fn set_head_distance(&mut self, distance: f64, journal: &mut Journal) -> Result<(), Error> {
        self.set_head_compensated(Distance::new(distance), journal)
    }
    pub(crate) fn set_head_compensated(
        &mut self,
        distance: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if !distance.value().is_finite() || distance.cmp(Distance::default()).is_lt() {
            return Err(Error::Numerical);
        }
        let node = first(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            self.minimum,
            journal,
        );
        journal.save(&node);
        if let Kind::Leaf { items, .. } = &mut node.borrow_mut().kind {
            items[0].distance = distance;
        }
        refresh_path(&node, self.minimum, journal);
        Ok(())
    }
    pub fn subtract_head(&mut self, movement: f64, journal: &mut Journal) -> Result<(), Error> {
        self.subtract_head_compensated(Distance::new(movement), journal)
    }
    pub(crate) fn subtract_head_compensated(
        &mut self,
        movement: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        let movement_value = movement.value();
        if !movement_value.is_finite() || movement_value < 0.0 {
            return Err(Error::Numerical);
        }
        let node = first(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            self.minimum,
            journal,
        );
        journal.save(&node);
        if let Kind::Leaf { items, .. } = &mut node.borrow_mut().kind {
            let before = items[0].distance;
            items[0].distance = items[0].distance.minus(movement);
            if items[0].distance.value() < 0.0 && items[0].distance.value() >= -1e-7 {
                items[0].distance = Distance::new(0.0);
                journal.work.numerical_repairs += 1;
            }
            if items[0].distance.value() < 0.0
                || !items[0].distance.value().is_finite()
                || (movement_value > 0.0
                    && items[0].distance.main == before.main
                    && items[0].distance.correction == before.correction)
            {
                return Err(Error::Numerical);
            }
        }
        refresh_path(&node, self.minimum, journal);
        Ok(())
    }
    /// Translate a boundary head without discarding accumulated low-order progress.
    pub fn shift_head_distance(
        &mut self,
        offset: f64,
        tolerance: f64,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        self.shift_head_compensated(Distance::new(offset), tolerance, journal)
    }
    pub(crate) fn shift_head_compensated(
        &mut self,
        offset: Distance,
        tolerance: f64,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if !offset.value().is_finite() {
            return Err(Error::Numerical);
        }
        let node = first(
            self.root.as_ref().ok_or(Error::InvalidItem)?,
            self.minimum,
            journal,
        );
        journal.save(&node);
        if let Kind::Leaf { items, .. } = &mut node.borrow_mut().kind {
            items[0].distance = items[0].distance.combine(offset);
            let value = items[0].distance.value();
            if !value.is_finite() || value < -tolerance {
                return Err(Error::Numerical);
            }
            if value < 0.0 {
                items[0].distance = Distance::new(0.0);
                journal.numerical_repair();
            }
        }
        refresh_path(&node, self.minimum, journal);
        Ok(())
    }
    pub fn push(&mut self, id: ItemId, distance: f64, journal: &mut Journal) -> Result<(), Error> {
        self.push_compensated(id, Distance::new(distance), journal)
    }
    pub(crate) fn push_compensated(
        &mut self,
        id: ItemId,
        distance: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if journal.index.0.borrow().contains_key(&id) && !journal.retired.contains(&id) {
            return Err(Error::InvalidItem);
        }
        if !distance.value().is_finite()
            || distance.excess(0.0) < 0.0
            || (!self.is_empty() && distance.excess(self.minimum) < 0.0)
        {
            return Err(Error::InsufficientSpace);
        }
        let item = Item { id, distance };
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
                if let Kind::Leaf { items, .. } = &mut tail.borrow_mut().kind {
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
        journal.work.pushes += 1;
        Ok(())
    }
    pub fn pop(&mut self, journal: &mut Journal) -> Result<Option<ItemId>, Error> {
        if self.is_empty() {
            return Ok(None);
        }
        if self.head_distance() != Some(0.0) {
            return Err(Error::Invariant);
        }
        let node = first(self.root.as_ref().unwrap(), self.minimum, journal);
        journal.save(&node);
        let (id, empty) = match &mut node.borrow_mut().kind {
            Kind::Leaf { items, .. } => (items.pop_front().unwrap().id, items.is_empty()),
            _ => unreachable!(),
        };
        journal.retired.insert(id);
        if empty {
            let (_, rest) = split_root(self.root.take(), 0, self.minimum, journal);
            // The leaf has zero count after mutation; remove it by the AVL boundary path.
            self.root = remove_empty_first(rest.unwrap(), self.minimum, journal);
            make_head(&self.root, true, self.minimum, journal);
            journal.work.released_nodes += 1;
        } else {
            refresh_path(&node, self.minimum, journal);
        }
        journal.work.pops += 1;
        Ok(Some(id))
    }
    /// Removes every identity in O(items + nodes); no repeated head deletion.
    /// Root ownership is restored by the object's frame snapshot on failure.
    pub(crate) fn clear(&mut self, journal: &mut Journal) {
        self.clear_with(journal, |_| {});
    }
    pub(crate) fn clear_with(&mut self, journal: &mut Journal, mut visit: impl FnMut(ItemId)) {
        let mut stack: Vec<_> = self.root.take().into_iter().collect();
        while let Some(node) = stack.pop() {
            journal.work.visited_nodes += 1;
            journal.work.released_nodes += 1;
            match &node.borrow().kind {
                Kind::Branch { left, right } => {
                    stack.push(left.clone());
                    stack.push(right.clone());
                }
                Kind::Leaf { items, .. } => {
                    journal.work.visited_blocks += 1;
                    journal.work.visited_items += items.len() as u64;
                    for item in items {
                        visit(item.id);
                        journal.retired.insert(item.id);
                        journal.work.pops += 1;
                    }
                }
            }
        }
    }
    pub fn compress(&mut self, movement: f64, journal: &mut Journal) -> Result<(), Error> {
        self.compress_compensated(Distance::new(movement), journal)
    }
    pub(crate) fn compress_compensated(
        &mut self,
        movement: Distance,
        journal: &mut Journal,
    ) -> Result<(), Error> {
        if !movement.value().is_finite() || movement.value() < 0.0 {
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
        if back.translated_head_excess(Distance::default()).unwrap() < 0.0 {
            return Err(Error::InsufficientSpace);
        }
        let minimum = front.minimum;
        make_head(&back.root, false, minimum, journal);
        // Extract at most two leaves from each side by block ordinal.
        let front_keep = front.blocks().saturating_sub(2);
        let (outside_front, seam_front) =
            split_blocks(front.root.take(), front_keep, minimum, journal);
        let back_take = back.blocks().min(2);
        let (seam_back, outside_back) = split_blocks(back.root.take(), back_take, minimum, journal);
        let mut records = VecDeque::with_capacity(4 * CAPACITY);
        drain_window(seam_front, &mut records, minimum, journal);
        drain_window(seam_back, &mut records, minimum, journal);
        journal.work.moved_items += records.len() as u64;
        let block_count = records.len().div_ceil(CAPACITY);
        let size = records.len() / block_count;
        let remainder = records.len() % block_count;
        let mut middle = None;
        for i in 0..block_count {
            let mut items = VecDeque::with_capacity(CAPACITY);
            for _ in 0..size + usize::from(i < remainder) {
                items.push_back(records.pop_front().unwrap());
            }
            let has_head = outside_front.is_none() && i == 0;
            let new_leaf = leaf(items, has_head, minimum, journal);
            middle = join_roots(middle, Some(new_leaf), minimum, journal);
        }
        let root = join_roots(
            join_roots(outside_front, middle, minimum, journal),
            outside_back,
            minimum,
            journal,
        );
        if let Some(root) = &root {
            parent(root, None, journal);
        }
        Ok(Self { root, minimum })
    }
    /// Single descent, followed by at most one local boundary correction using
    /// the exact position-query summation order.
    pub fn cut_ordinal(&self, length: f64, at: f64, journal: &mut Journal) -> Result<usize, Error> {
        let Some(root) = &self.root else { return Ok(0) };
        let mut ordinal = threshold(root, length - at, false, self.minimum, journal);
        let belongs =
            |i: usize| -> Result<bool, Error> { Ok(length - self.prefix_distance(i + 1)? >= at) };
        if ordinal > 0 && !belongs(ordinal - 1)? {
            ordinal -= 1;
        } else if ordinal < self.len() && belongs(ordinal)? {
            ordinal += 1;
        }
        if (ordinal > 0 && !belongs(ordinal - 1)?) || (ordinal < self.len() && belongs(ordinal)?) {
            return Err(Error::Numerical);
        }
        Ok(ordinal)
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

fn remove_empty_first(node: Link, minimum: f64, journal: &mut Journal) -> Root {
    expose(&node, minimum, journal);
    if matches!(node.borrow().kind, Kind::Leaf { .. }) {
        return None;
    }
    let (left, right) = children(&node, minimum, journal);
    let new_left = remove_empty_first(left, minimum, journal);
    if let Some(new_left) = new_left {
        replace_children(&node, new_left, right, minimum, journal);
        Some(balance(node, minimum, journal))
    } else {
        journal.work.released_nodes += 1;
        Some(right)
    }
}

fn split_blocks(root: Root, blocks: usize, minimum: f64, journal: &mut Journal) -> (Root, Root) {
    let Some(node) = &root else {
        return (None, None);
    };
    if blocks == 0 {
        return (None, root);
    }
    if blocks == node.borrow().summary.blocks {
        return (root, None);
    }
    let mut current = node.clone();
    let mut remaining = blocks;
    let mut count = 0;
    loop {
        journal.work.visited_nodes += 1;
        let next = match &current.borrow().kind {
            Kind::Leaf { .. } => {
                count += current.borrow().summary.count;
                None
            }
            Kind::Branch { left, right } => {
                if remaining <= left.borrow().summary.blocks {
                    Some(left.clone())
                } else {
                    remaining -= left.borrow().summary.blocks;
                    count += left.borrow().summary.count;
                    Some(right.clone())
                }
            }
        };
        if let Some(next) = next {
            current = next;
        } else {
            break;
        }
    }
    split_root(root, count, minimum, journal)
}

fn drain_window(root: Root, out: &mut VecDeque<Item>, minimum: f64, journal: &mut Journal) {
    if let Some(node) = root {
        expose(&node, minimum, journal);
        let kids = match &node.borrow().kind {
            Kind::Branch { left, right } => Some((left.clone(), right.clone())),
            Kind::Leaf { items, .. } => {
                journal.work.visited_blocks += 1;
                journal.work.visited_items += items.len() as u64;
                out.extend(items.iter().cloned());
                None
            }
        };
        journal.work.released_nodes += 1;
        if let Some((left, right)) = kids {
            drain_window(Some(left), out, minimum, journal);
            drain_window(Some(right), out, minimum, journal);
        }
    }
}

fn threshold(
    node: &Link,
    budget: f64,
    inherited_tight: bool,
    minimum: f64,
    journal: &mut Journal,
) -> usize {
    journal.work.visited_nodes += 1;
    let n = node.borrow();
    let is_tight = inherited_tight || n.tight;
    let sum = if is_tight {
        n.summary.count as f64 * minimum
    } else {
        n.summary.distance.value()
    };
    if sum <= budget {
        return n.summary.count;
    }
    match &n.kind {
        Kind::Leaf { items, .. } => {
            journal.work.visited_blocks += 1;
            let mut sum = Distance::default();
            let mut count = 0;
            for item in items {
                journal.work.visited_items += 1;
                sum = sum.combine(if is_tight {
                    Distance::new(minimum)
                } else {
                    item.distance
                });
                if sum.value() > budget {
                    break;
                }
                count += 1;
            }
            count
        }
        Kind::Branch { left, right } => {
            let a = if is_tight {
                left.borrow().summary.count as f64 * minimum
            } else {
                left.borrow().summary.distance.value()
            };
            if a > budget {
                threshold(left, budget, is_tight, minimum, journal)
            } else {
                left.borrow().summary.count
                    + threshold(right, budget - a, is_tight, minimum, journal)
            }
        }
    }
}

fn validate_node(
    node: &Link,
    expected_parent: Option<&Link>,
    inherited_tight: bool,
    minimum: f64,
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
    let is_tight = inherited_tight || n.tight;
    let actual = match &n.kind {
        Kind::Leaf { items, has_head } => {
            leaves.push((items.len(), *has_head));
            for (i, item) in items.iter().enumerate() {
                let distance = if is_tight {
                    minimum
                } else {
                    item.distance.value()
                };
                if !distance.is_finite()
                    || distance < 0.0
                    || ((!*has_head || i > 0)
                        && if is_tight {
                            false
                        } else {
                            item.distance.excess(minimum) < 0.0
                        })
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
                    Distance::default()
                } else {
                    items
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| !(*has_head && *i == 0))
                        .fold(Distance::default(), |sum, (_, x)| {
                            sum.combine(x.distance.minus(Distance::new(minimum)))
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
            && ((actual.distance.value() - n.summary.distance.value()).abs() > 1e-8
                || actual.excess.minus(n.summary.excess).value().abs() > 1e-15))
    {
        return Err(Error::Invariant);
    }
    Ok(actual)
}

#[cfg(test)]
mod seam_tests {
    use super::*;

    fn leaves(node: &Link, result: &mut Vec<Link>) {
        match &node.borrow().kind {
            Kind::Leaf { .. } => result.push(node.clone()),
            Kind::Branch { left, right } => {
                leaves(left, result);
                leaves(right, result);
            }
        }
    }
    fn records(node: &Link, inherited: bool, result: &mut Vec<(ItemId, u64, u64)>) {
        let n = node.borrow();
        let covered = inherited || n.tight;
        match &n.kind {
            Kind::Leaf { items, .. } => {
                for item in items {
                    let d = if covered {
                        Distance::new(0.25)
                    } else {
                        item.distance
                    };
                    result.push((item.id, d.main.to_bits(), d.correction.to_bits()));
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
                    distance: Distance {
                        main: 0.25 + 1e-9,
                        correction: 1e-18,
                    },
                });
            }
            let node = leaf(items, block == 0, 0.25, journal);
            // Some seam and outside leaves carry pending covers. Others retain
            // a nonzero correction which repacking must copy bit for bit.
            if block > 0 && block % 2 == 0 {
                tight(&node, 0.25, journal);
            }
            root = join_roots(root, Some(node), 0.25, journal);
        }
        make_head(&root, true, 0.25, journal);
        ItemQueue {
            root,
            minimum: 0.25,
        }
    }

    #[test]
    fn exact_four_leaf_window_preserves_outside_nodes_and_compensation() {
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
                    (n.borrow().tight, result)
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
                assert_eq!((node.borrow().tight, actual), old);
            }
            let moved: usize = front_sizes.iter().rev().take(2).sum::<usize>()
                + back_sizes.iter().take(2).sum::<usize>();
            assert_eq!(journal.work().moved_items, moved as u64);
            assert!(moved <= 256);
            joined.validate().unwrap();
            journal.commit();
        }
    }
}
