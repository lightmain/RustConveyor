//! Shared mutable AVL structure. Payload summaries and lazy state belong to
//! the domain policy; rotations and height-difference joins live here only.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, LinkedList, VecDeque};
use std::rc::{Rc, Weak};

pub(crate) const CAPACITY: usize = 64;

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
impl std::ops::AddAssign for Work {
    fn add_assign(&mut self, r: Self) {
        self.read_nodes += r.read_nodes;
        self.read_blocks += r.read_blocks;
        self.read_items += r.read_items;
        self.visited_nodes += r.visited_nodes;
        self.visited_blocks += r.visited_blocks;
        self.visited_items += r.visited_items;
        self.lazy_covers += r.lazy_covers;
        self.moved_items += r.moved_items;
        self.undo_entries += r.undo_entries;
        self.undo_released += r.undo_released;
        self.undo_restored += r.undo_restored;
        self.allocated_nodes += r.allocated_nodes;
        self.released_nodes += r.released_nodes;
        self.numerical_repairs += r.numerical_repairs;
        self.pushes += r.pushes;
        self.pops += r.pops;
    }
}

pub(crate) trait Policy: Clone {
    type Record: Clone;
    type Leaf: Clone;
    type Summary: Clone;
    type Lazy: Clone;
    type Context: Clone;
    type Owner: Copy;
}

pub(crate) type Link<P> = Rc<NodeCell<P>>;
pub(crate) type Root<P> = Option<Link<P>>;

#[derive(Clone)]
pub(crate) enum Kind<P: Policy> {
    Leaf {
        records: VecDeque<P::Record>,
        meta: P::Leaf,
    },
    Branch {
        left: Link<P>,
        right: Link<P>,
    },
}

#[derive(Clone)]
pub(crate) struct Node<P: Policy> {
    pub kind: Kind<P>,
    pub summary: P::Summary,
    pub lazy: P::Lazy,
    pub parent: Weak<NodeCell<P>>,
    pub owner: Option<P::Owner>,
    pub context: P::Context,
}

pub(crate) struct NodeCell<P: Policy>(RefCell<Node<P>>);
impl<P: Policy> std::ops::Deref for NodeCell<P> {
    type Target = RefCell<Node<P>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<P: Policy> Drop for NodeCell<P> {
    fn drop(&mut self) {
        crate::allocation::released();
    }
}
pub(crate) fn allocate<P: Policy>(node: Node<P>) -> Link<P> {
    crate::allocation::created(
        std::mem::size_of::<NodeCell<P>>() + 2 * std::mem::size_of::<usize>(),
    );
    Rc::new(NodeCell(RefCell::new(node)))
}

#[derive(Clone)]
pub(crate) struct IdentityIndex<K: Ord, P: Policy>(
    pub(crate) Rc<RefCell<BTreeMap<K, Weak<NodeCell<P>>>>>,
);
impl<K: Ord, P: Policy> Default for IdentityIndex<K, P> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(BTreeMap::new())))
    }
}
impl<K: Ord, P: Policy> std::ops::Deref for IdentityIndex<K, P> {
    type Target = RefCell<BTreeMap<K, Weak<NodeCell<P>>>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<K: Ord + Copy, P: Policy> IdentityIndex<K, P> {
    /// Returns the current root and rank. No absolute rank or forwarding chain
    /// is cached, so retained leaves need no index rewrite after rotations.
    pub(crate) fn locate_rank(
        &self,
        key: K,
        record_key: impl Fn(&P::Record) -> K,
        count: impl Fn(&P::Summary) -> usize,
        mut read: impl FnMut(u64, u64, u64),
    ) -> Option<(Link<P>, usize)> {
        let leaf = self.0.borrow().get(&key)?.upgrade()?;
        let slot = match &leaf.borrow().kind {
            Kind::Leaf { records, .. } => {
                read(1, 1, records.len() as u64);
                records.iter().position(|r| record_key(r) == key)?
            }
            _ => return None,
        };
        let mut rank = slot;
        let mut current = leaf;
        loop {
            read(1, 0, 0);
            let parent = current.borrow().parent.upgrade();
            let Some(parent) = parent else { break };
            if let Kind::Branch { left, right } = &parent.borrow().kind
                && Rc::ptr_eq(right, &current)
            {
                read(1, 0, 0);
                rank += count(&left.borrow().summary);
            }
            current = parent;
        }
        Some((current, rank))
    }
}

enum Undo<K: Ord, P: Policy> {
    Node(Link<P>, Node<P>),
    Index(K, Option<Weak<NodeCell<P>>>),
}

/// Domain wrappers keep this token opaque. Node snapshots and index writes
/// use one linked undo implementation shared by both geometry and items.
pub(crate) struct Journal<K: Ord, P: Policy> {
    pub(crate) index: IdentityIndex<K, P>,
    entries: LinkedList<Undo<K, P>>,
    pub(crate) retired: BTreeSet<K>,
    pub(crate) work: Work,
}
impl<K: Ord + Copy, P: Policy> Journal<K, P> {
    pub(crate) fn new(index: IdentityIndex<K, P>) -> Self {
        Self {
            index,
            entries: LinkedList::new(),
            retired: BTreeSet::new(),
            work: Work::default(),
        }
    }
    pub(crate) fn save(&mut self, node: &Link<P>) {
        self.entries
            .push_back(Undo::Node(node.clone(), node.borrow().clone()));
        self.work.undo_entries += 1;
        self.work.visited_nodes += 1;
    }
    pub(crate) fn put_index(&mut self, key: K, node: &Link<P>) {
        let old = self.index.0.borrow_mut().insert(key, Rc::downgrade(node));
        self.entries.push_back(Undo::Index(key, old));
        self.work.undo_entries += 1;
        self.retired.remove(&key);
    }
    pub(crate) fn rollback(mut self) -> Work {
        self.work.undo_restored += self.entries.len() as u64;
        while let Some(entry) = self.entries.pop_back() {
            match entry {
                Undo::Node(node, old) => *node.borrow_mut() = old,
                Undo::Index(key, Some(old)) => {
                    self.index.0.borrow_mut().insert(key, old);
                }
                Undo::Index(key, None) => {
                    self.index.0.borrow_mut().remove(&key);
                }
            }
        }
        self.work
    }
    pub(crate) fn commit(mut self) -> Work {
        for key in &self.retired {
            self.index.0.borrow_mut().remove(key);
        }
        self.work.undo_released += self.entries.len() as u64;
        self.entries.clear();
        self.work
    }
}

/// All writes, including policy down-push and leaf indexing, pass through the
/// caller's journal. The structural kernel never interprets domain distances.
pub(crate) trait Structure {
    type Link: Clone;
    fn height(&self, node: &Self::Link) -> usize;
    fn count(&self, node: &Self::Link) -> usize;
    fn children(&mut self, node: &Self::Link) -> Option<(Self::Link, Self::Link)>;
    fn replace(&mut self, node: &Self::Link, left: Self::Link, right: Self::Link);
    fn branch(&mut self, left: Self::Link, right: Self::Link) -> Self::Link;
    fn split_leaf(&mut self, node: Self::Link, at: usize) -> (Self::Link, Self::Link);
    fn visit(&mut self);
    fn retire_branch(&mut self);
}

fn balance<S: Structure>(s: &mut S, node: S::Link) -> S::Link {
    let (left, right) = s.children(&node).expect("branch required");
    let lh = s.height(&left);
    let rh = s.height(&right);
    if lh > rh + 1 {
        let (ll, lr) = s.children(&left).expect("left branch required");
        if s.height(&ll) >= s.height(&lr) {
            s.replace(&node, lr, right);
            s.replace(&left, ll, node);
            left
        } else {
            let (lrl, lrr) = s.children(&lr).expect("inner branch required");
            s.replace(&left, ll, lrl);
            s.replace(&node, lrr, right);
            s.replace(&lr, left, node);
            lr
        }
    } else if rh > lh + 1 {
        let (rl, rr) = s.children(&right).expect("right branch required");
        if s.height(&rr) >= s.height(&rl) {
            s.replace(&node, left, rl);
            s.replace(&right, node, rr);
            right
        } else {
            let (rll, rlr) = s.children(&rl).expect("inner branch required");
            s.replace(&node, left, rll);
            s.replace(&right, rlr, rr);
            s.replace(&rl, node, right);
            rl
        }
    } else {
        node
    }
}

pub(crate) fn join<S: Structure>(
    s: &mut S,
    a: Option<S::Link>,
    b: Option<S::Link>,
) -> Option<S::Link> {
    match (a, b) {
        (None, b) => b,
        (a, None) => a,
        (Some(a), Some(b)) => {
            s.visit();
            let ah = s.height(&a);
            let bh = s.height(&b);
            if ah > bh + 1 {
                let (left, right) = s.children(&a).expect("tall left branch");
                let new_right = join(s, Some(right), Some(b)).unwrap();
                s.replace(&a, left, new_right);
                Some(balance(s, a))
            } else if bh > ah + 1 {
                let (left, right) = s.children(&b).expect("tall right branch");
                let new_left = join(s, Some(a), Some(left)).unwrap();
                s.replace(&b, new_left, right);
                Some(balance(s, b))
            } else {
                Some(s.branch(a, b))
            }
        }
    }
}

/// Only one rank path is descended. Reconstruction joins have telescoping
/// height differences, so their total descent is O(height), not O(height²).
pub(crate) fn split<S: Structure>(
    s: &mut S,
    root: Option<S::Link>,
    at: usize,
) -> (Option<S::Link>, Option<S::Link>) {
    let Some(node) = root else {
        return (None, None);
    };
    s.visit();
    let count = s.count(&node);
    debug_assert!(at <= count);
    if at == 0 {
        return (None, Some(node));
    }
    if at == count {
        return (Some(node), None);
    }
    let Some((left, right)) = s.children(&node) else {
        let (a, b) = s.split_leaf(node, at);
        return (Some(a), Some(b));
    };
    let left_count = s.count(&left);
    s.retire_branch();
    if at < left_count {
        let (a, b) = split(s, Some(left), at);
        (a, join(s, b, Some(right)))
    } else if at == left_count {
        (Some(left), Some(right))
    } else {
        let (a, b) = split(s, Some(right), at - left_count);
        (join(s, Some(left), a), b)
    }
}

pub(crate) fn remove_first<S: Structure>(s: &mut S, node: S::Link) -> Option<S::Link> {
    let (left, right) = s.children(&node)?;
    if let Some(new_left) = remove_first(s, left) {
        s.replace(&node, new_left, right);
        Some(balance(s, node))
    } else {
        s.retire_branch();
        Some(right)
    }
}

pub(crate) trait Window: Structure {
    type Record;
    fn blocks(&self, node: &Self::Link) -> usize;
    fn records(&mut self, node: &Self::Link) -> VecDeque<Self::Record>;
    fn leaf(&mut self, records: VecDeque<Self::Record>, first: bool) -> Self::Link;
    fn moved(&mut self, count: usize);
}

fn split_blocks<S: Window>(
    s: &mut S,
    root: Option<S::Link>,
    blocks: usize,
) -> (Option<S::Link>, Option<S::Link>) {
    let Some(node) = &root else {
        return (None, None);
    };
    if blocks == 0 {
        return (None, root);
    }
    if blocks == s.blocks(node) {
        return (root, None);
    }
    let mut current = node.clone();
    let mut remaining = blocks;
    let mut count = 0;
    loop {
        s.visit();
        if let Some((left, right)) = s.children(&current) {
            if remaining <= s.blocks(&left) {
                current = left;
            } else {
                remaining -= s.blocks(&left);
                count += s.count(&left);
                current = right;
            }
        } else {
            count += s.count(&current);
            break;
        }
    }
    split(s, root, count)
}

fn drain<S: Window>(s: &mut S, root: Option<S::Link>, out: &mut VecDeque<S::Record>) {
    if let Some(node) = root {
        if let Some((left, right)) = s.children(&node) {
            drain(s, Some(left), out);
            drain(s, Some(right), out);
        } else {
            out.extend(s.records(&node));
        }
        s.retire_branch();
    }
}

/// Repack at most two leaves per side. Outside records and their index entries
/// are untouched; every newly internal leaf has at least CAPACITY/2 records.
pub(crate) fn join_packed<S: Window>(
    s: &mut S,
    a: Option<S::Link>,
    b: Option<S::Link>,
) -> Option<S::Link> {
    let (Some(a), Some(b)) = (a, b) else {
        unreachable!("packed join requires two nonempty roots");
    };
    let keep = s.blocks(&a).saturating_sub(2);
    let take = s.blocks(&b).min(2);
    let (outside_a, seam_a) = split_blocks(s, Some(a), keep);
    let (seam_b, outside_b) = split_blocks(s, Some(b), take);
    let mut records = VecDeque::with_capacity(4 * CAPACITY);
    drain(s, seam_a, &mut records);
    drain(s, seam_b, &mut records);
    debug_assert!(records.len() <= 4 * CAPACITY);
    s.moved(records.len());
    let blocks = records.len().div_ceil(CAPACITY);
    let size = records.len() / blocks;
    let remainder = records.len() % blocks;
    let mut middle = None;
    for i in 0..blocks {
        let mut leaf_records = VecDeque::with_capacity(CAPACITY);
        for _ in 0..size + usize::from(i < remainder) {
            leaf_records.push_back(records.pop_front().unwrap());
        }
        let new_leaf = s.leaf(leaf_records, outside_a.is_none() && i == 0);
        middle = join(s, middle, Some(new_leaf));
    }
    let front = join(s, outside_a, middle);
    join(s, front, outside_b)
}
