from pathlib import Path
import shutil

OUT = Path("/tmp/rust-conveyor-cohort-tail")
A = OUT / "alloc"
shutil.copytree(OUT / "probe", A)

def replace(path, old, new, n=1):
    f=A/path
    s=f.read_text()
    assert s.count(old)==n,(path,old,s.count(old))
    f.write_text(s.replace(old,new))

alloc_fields=["tail_frame_allocs","tail_frame_alloc_bytes","tail_frame_frees",
              "tail_frame_reallocs"]
for phase in ["candidate","arbitrate","predict","handoff","publish","cleanup"]:
    alloc_fields += [f"tail_big_{phase}_allocs",f"tail_big_{phase}_alloc_bytes",
                     f"tail_big_{phase}_frees"]
replace("src/motion_plan.rs","pub struct PlanningWork {",
        "pub struct PlanningWork {\n    // #region debug-point C: untimed allocation counts\n"
        +"".join(f"    pub {field}: u64,\n" for field in alloc_fields)+"    // #endregion")

metrics=A/"src/metrics.rs"
metrics.write_text(metrics.read_text()+"""

// #region debug-point C: enabled only in the separate allocation replay copy.
thread_local! {
    static TAIL_ALLOCS: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) };
    static TAIL_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
struct TailAllocator;
#[global_allocator]
static TAIL_ALLOCATOR: TailAllocator = TailAllocator;
fn tail_count(index: usize, bytes: usize) {
    if TAIL_ENABLED.try_with(|v| v.get()).unwrap_or(false) {
        let _ = TAIL_ALLOCS.try_with(|v| {
            let mut counts = v.get();
            counts[index] += 1;
            if index == 0 || index == 3 { counts[1] += bytes as u64; }
            v.set(counts);
        });
    }
}
unsafe impl std::alloc::GlobalAlloc for TailAllocator {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        tail_count(0, layout.size());
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        tail_count(0, layout.size());
        unsafe { std::alloc::System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        tail_count(2, 0);
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        tail_count(3, new_size);
        unsafe { std::alloc::System.realloc(ptr, layout, new_size) }
    }
}
pub fn tail_alloc_reset() {
    TAIL_ALLOCS.with(|v| v.set([0; 4]));
    TAIL_ENABLED.with(|v| v.set(true));
}
pub fn tail_alloc_snapshot() -> [u64; 4] { TAIL_ALLOCS.with(|v| v.get()) }
// #endregion
""")
replace("src/branch_plan.rs","        let tail_detail = members.len() > 1;",
        "        let tail_detail = members.len() > 1;\n"
        "        let mut tail_a = crate::metrics::tail_alloc_snapshot();")
for phase in ["candidate","arbitrate","predict","handoff","publish","cleanup"]:
    needle=f"            self.work.tail_big_{phase}_ns += tail_t.elapsed().as_nanos() as u64;"
    replace("src/branch_plan.rs",needle,needle+
            "\n            // #region debug-point C\n"
            "            let a = crate::metrics::tail_alloc_snapshot();\n"
            f"            self.work.tail_big_{phase}_allocs += a[0]-tail_a[0];\n"
            f"            self.work.tail_big_{phase}_alloc_bytes += a[1]-tail_a[1];\n"
            f"            self.work.tail_big_{phase}_frees += a[2]-tail_a[2];\n"
            "            tail_a = a;\n            // #endregion")
replace("examples/query_retest.rs","            let f = step(&mut sim, name, tick, None)?;\n            clocks.push(",
        "            rust_conveyor::metrics::tail_alloc_reset();\n"
        "            let mut f = step(&mut sim, name, tick, None)?;\n"
        "            let a = rust_conveyor::metrics::tail_alloc_snapshot();\n"
        "            f.planning.tail_frame_allocs = a[0];\n"
        "            f.planning.tail_frame_alloc_bytes = a[1];\n"
        "            f.planning.tail_frame_frees = a[2];\n"
        "            f.planning.tail_frame_reallocs = a[3];\n"
        "            clocks.push(")

phase = r'''
#[allow(dead_code)]
#[path = "trajectory_leaf_retest.rs"]
mod ordinary;
use std::collections::BTreeMap;
use rust_conveyor::ports::EntryPolicy;
fn main() {
    let mut s = ordinary::cohort().unwrap();
    for tick in 0..160 {
        if tick < 3 || tick % 15 < 3 || [59,60,61,119,120,121,135,136].contains(&tick) {
            let mut groups = BTreeMap::new();
            for id in s.active_ids() {
                let o = s.object(id).unwrap();
                let key = (o.entry == EntryPolicy::Merge, o.queue.len(),
                           o.queue.head_distance().map(f64::to_bits));
                *groups.entry(key).or_insert(0usize) += 1;
            }
            for ((merge,len,head),count) in groups {
                println!("{tick},{merge},{len},{},{count}",head.map(f64::from_bits).map(|v|format!("{v:.18}")).unwrap_or("empty".into()));
            }
        }
        s.step(None,None).unwrap();
    }
    s.validate().unwrap();
}
'''
(OUT/"clean/examples/cohort_phases.rs").write_text(phase)
print("Prepared separate allocation and public phase observations; no builds or timing run.")
