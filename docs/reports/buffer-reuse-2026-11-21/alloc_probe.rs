use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

struct Counted;
#[global_allocator]
static ALLOCATOR: Counted = Counted;
static ENABLED: AtomicBool = AtomicBool::new(false);
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

fn add(index: usize, value: usize) {
    if ENABLED.load(Relaxed) {
        COUNTS[index].fetch_add(value as u64, Relaxed);
    }
}
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            add(0, 1);
            add(1, layout.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            add(0, 1);
            add(1, layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        add(2, 1);
        add(3, layout.size());
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let new = unsafe { System.realloc(p, layout, size) };
        if !new.is_null() {
            add(4, 1);
            add(1, size);
            add(3, layout.size());
        }
        new
    }
}
pub fn start() {
    for counter in &COUNTS {
        counter.store(0, Relaxed);
    }
    ENABLED.store(true, Relaxed);
}
pub fn stop() -> [u64; 5] {
    ENABLED.store(false, Relaxed);
    std::array::from_fn(|i| COUNTS[i].load(Relaxed))
}
