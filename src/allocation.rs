//! Lifetime accounting for owned trajectory buffers and opt-in AVL nodes.
//! General BTreeMap/Vec/LinkedList allocations are outside this scope.
use std::cell::Cell;

#[derive(Clone, Copy, Default)]
pub(crate) struct TrajectoryCounts {
    pub bytes: u64,
    pub released: u64,
    pub buffers: u64,
}
thread_local! {
    static TRAJECTORIES: Cell<TrajectoryCounts> = const { Cell::new(TrajectoryCounts {bytes: 0, released: 0, buffers: 0}) };
}
pub(crate) fn trajectory_counts() -> TrajectoryCounts {
    TRAJECTORIES.with(Cell::get)
}
pub(crate) fn trajectory_created(bytes: usize) {
    TRAJECTORIES.with(|c| {
        let mut n = c.get();
        n.bytes += bytes as u64;
        n.buffers += 1;
        c.set(n);
    });
}
pub(crate) fn trajectory_released() {
    TRAJECTORIES.with(|c| {
        let mut n = c.get();
        n.released += 1;
        c.set(n);
    });
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub allocated_nodes: u64,
    pub allocated_node_bytes: u64,
    pub released_nodes: u64,
    pub live_nodes: u64,
    pub peak_nodes: u64,
}
thread_local! {
    static ENABLED: Cell<bool> = const {Cell::new(false)};
    static COUNTS: Cell<Counts> = const {Cell::new(Counts {
        allocated_nodes:0,allocated_node_bytes:0,released_nodes:0,live_nodes:0,peak_nodes:0
    })};
}
/// Enable before building a world and keep enabled until that world is dropped.
pub fn enable() {
    ENABLED.with(|c| c.set(true));
}
pub fn counts() -> Counts {
    COUNTS.with(Cell::get)
}
pub(crate) fn created(bytes: usize) {
    ENABLED.with(|enabled| {
        if enabled.get() {
            COUNTS.with(|c| {
                let mut n = c.get();
                n.allocated_nodes += 1;
                n.allocated_node_bytes += bytes as u64;
                n.live_nodes += 1;
                n.peak_nodes = n.peak_nodes.max(n.live_nodes);
                c.set(n);
            });
        }
    });
}
pub(crate) fn released() {
    ENABLED.with(|enabled| {
        if enabled.get() {
            COUNTS.with(|c| {
                let mut n = c.get();
                n.released_nodes += 1;
                n.live_nodes = n.live_nodes.saturating_sub(1);
                c.set(n);
            });
        }
    });
}
