import hashlib
import json
import shutil
import subprocess
from pathlib import Path

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-long-ring-time")
SRC = OUT / "source"
names = [
    "total", "holds", "cache", "init", "candidates", "propagate",
    "fallback", "objects", "planner", "caller", "motion", "transfers",
    "producer_scan", "collect_stats", "sync", "execute_release",
    "tx_finalize", "finish_counts",
]
detail_names = ["permit", "predict_core", "finalize", "apply_motion", "owner", "dirty"]
for name in ["Cargo.toml", "Cargo.lock", "src", "examples", "viewer"]:
    source = ROOT / name
    dest = SRC / name
    if source.is_dir():
        shutil.copytree(source, dest, ignore=shutil.ignore_patterns("target", "results"))
    else:
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, dest)

original = {}
def edit(name, transform):
    p = SRC / name
    old = p.read_text()
    original[name] = hashlib.sha256(old.encode()).hexdigest()
    p.write_text(transform(old))

def replace(s, old, new):
    assert s.count(old) == 1, (old[:100], s.count(old))
    return s.replace(old, new)

def begin(var):
    return f"\n        // #region debug-point A,B,C:{var}\n        #[cfg(ring_probe)] let {var} = crate::metrics::probe_stamp();\n        // #endregion\n"
def end(var, idx):
    return f"\n        // #region debug-point A,B,C:{var}\n        #[cfg(ring_probe)] crate::metrics::probe_end({idx}, {var});\n        // #endregion\n"

def metrics(s):
    s = replace(s, "    finalize_ns: u64,\n}", """    finalize_ns: u64,
    // #region debug-point A,B,C:buffered evidence
    #[cfg(ring_probe)]
    probe: Probe,
    // #endregion
}""")
    s = replace(s, '        writeln!(writer)?;', '''        // #region debug-point A,B,C:CSV evidence header
        #[cfg(ring_probe)]
        write!(writer, ",{}", PROBE_HEADER)?;
        // #endregion
        writeln!(writer)?;''')
    s = replace(s, "            finalize_ns: 0,\n", """            finalize_ns: 0,
            // #region debug-point A,B,C:buffered evidence
            #[cfg(ring_probe)]
            probe: PROBE.with(|p| *p.borrow()),
            // #endregion
""")
    s = replace(s, "            writeln!(self.writer)?;", """            // #region debug-point A,B,C:CSV evidence after measurement
            #[cfg(ring_probe)]
            for v in r.probe.wall.into_iter().chain(r.probe.cpu).chain(r.probe.detail).chain(r.probe.samples) {
                write!(self.writer, ",{v}")?;
            }
            // #endregion
            writeln!(self.writer)?;""")
    header = ",".join([n + "_wall_ns" for n in names] + [n + "_cpu_ns" for n in names]
                      + [n + "_sample_ns" for n in detail_names] + [n + "_samples" for n in detail_names])
    return s + f'''
// #region debug-point A,B,C:in-memory measurement state
#[cfg(ring_probe)]
const PROBE_HEADER: &str = "{header}";
#[cfg(ring_probe)]
#[derive(Clone, Copy, Default)]
struct Probe {{
    wall: [u64; {len(names)}],
    cpu: [u64; {len(names)}],
    detail: [u64; {len(detail_names)}],
    samples: [u64; {len(detail_names)}],
}}
#[cfg(ring_probe)]
std::thread_local! {{
    static PROBE: std::cell::RefCell<Probe> = std::cell::RefCell::new(Probe::default());
}}
#[cfg(ring_probe)]
unsafe extern "C" {{ fn clock_gettime_nsec_np(clock_id: i32) -> u64; }}
#[cfg(ring_probe)]
pub(crate) fn probe_stamp() -> (u64, u64) {{
    unsafe {{ (clock_gettime_nsec_np(6), clock_gettime_nsec_np(16)) }}
}}
#[cfg(ring_probe)]
pub(crate) fn probe_end(i: usize, t: (u64, u64)) {{
    let e = probe_stamp();
    PROBE.with(|p| {{ let mut p = p.borrow_mut(); p.wall[i] += e.0 - t.0; p.cpu[i] += e.1 - t.1; }});
}}
#[cfg(ring_probe)]
pub(crate) fn probe_reset() {{ PROBE.with(|p| *p.borrow_mut() = Probe::default()); }}
#[cfg(ring_detail)]
pub(crate) fn detail_start(i: usize) -> Option<Instant> {{
    (i & 15 == 0).then(Instant::now)
}}
#[cfg(ring_detail)]
pub(crate) fn detail_end(i: usize, t: Option<Instant>) {{
    if let Some(t) = t {{
        let n = nanos(t);
        PROBE.with(|p| {{ let mut p = p.borrow_mut(); p.detail[i] += n; p.samples[i] += 1; }});
    }}
}}
// #endregion
'''

def dstart(var, i):
    return f"\n        // #region debug-point A,B:{var}\n        #[cfg(ring_detail)] let {var} = crate::metrics::detail_start({i});\n        // #endregion\n"
def dend(var, i):
    return f"\n        // #region debug-point A,B:{var}\n        #[cfg(ring_detail)] crate::metrics::detail_end({i}, {var});\n        // #endregion\n"

def planner(s):
    s = replace(s, "    let mut cache_work = PlanningWork::default();",
                begin("whole_plan") + begin("phase") + "    let mut cache_work = PlanningWork::default();")
    s = replace(s, "    let count = topology.ids.len();", end("phase", 2) + begin("phase") + "    let count = topology.ids.len();")
    s = replace(s, "        let seeds = sim.planning_cache.borrow().candidates();",
                end("phase", 3) + begin("phase") + "        let seeds = sim.planning_cache.borrow().candidates();")
    s = replace(s, "        for i in seeds {", end("phase", 4) + begin("phase") + "        for i in seeds {")
    s = replace(s, "        for i in 0..count {", end("phase", 5) + begin("phase") + "        for i in 0..count {")
    s = replace(s, "        planner.work.scratch_bytes += planner.ready.capacity()",
                end("phase", 6) + begin("phase") + "        planner.work.scratch_bytes += planner.ready.capacity()")
    s = replace(s, "        Ok(FramePlan {", end("phase", 7) + "        Ok(FramePlan {")
    s = replace(s, "    result\n}", """    // #region debug-point A:existing planner destruction
    #[cfg(ring_probe)] {
        drop(planner);
        crate::metrics::probe_end(8, whole_plan);
    }
    // #endregion
    result
}""")
    s = replace(s, "        let permit = self.permit(i)?;",
                dstart("point", "i") + "        let permit = self.permit(i)?;" + dend("point", 0) + dstart("point", "i"))
    s = replace(s, "        for event in &mut motion.departures {", dend("point", 1) + "        for event in &mut motion.departures {")
    s = replace(s, "    fn finalize(&mut self, i: usize, motion: Motion) -> Result<(), Error> {",
                "    fn finalize(&mut self, i: usize, motion: Motion) -> Result<(), Error> {" + dstart("point", "i"))
    anchor = "        Ok(())\n    }\n    fn drain"
    s = replace(s, anchor, dend("point", 2) + anchor)
    return s

def simulation(s):
    s = replace(s, "        self.prepare_center_holds(tx)?;",
                begin("phase") + "        self.prepare_center_holds(tx)?;" + end("phase", 1))
    s = replace(s, "        let plan = result?;", "        let plan = result?;" + begin("caller"))
    s = replace(s, "        let mut motion_result = Ok(());", end("caller", 9) + begin("phase") + "        let mut motion_result = Ok(());")
    s = replace(s, "            if let Err(e) = apply_motion(", dstart("point", "number") + "            if let Err(e) = apply_motion(")
    s = replace(s, "            o.queue.set_owner(id, &mut tx.nodes);\n            if !planned.motion.departures.is_empty()",
                dend("point", 3) + dstart("point", "number") + "            o.queue.set_owner(id, &mut tx.nodes);" +
                dend("point", 4) + dstart("point", "number") + "\n            if !planned.motion.departures.is_empty()")
    s = replace(s, "            if fault == Some(Fault::AfterMotion(number + 1)) {",
                dend("point", 5) + "            if fault == Some(Fault::AfterMotion(number + 1)) {")
    s = replace(s, "        frame.motion_ns = elapsed(t);", end("phase", 10) + "        frame.motion_ns = elapsed(t);")
    s = replace(s, "        let result = (|| {\n            for planned in &plan.objects {",
                begin("phase") + "        let result = (|| {\n            for planned in &plan.objects {")
    s = replace(s, "            for planned in &plan.objects {\n                let id = planned.id;",
                end("phase", 11) + begin("producer") + "            for planned in &plan.objects {\n                let id = planned.id;")
    s = replace(s, "        frame.boundary_commit_ns = elapsed(t);",
                end("producer", 12) + "        frame.boundary_commit_ns = elapsed(t);")
    # producer stamp must survive closure scope for its measurement.
    s = replace(s, "            Ok(())\n        })();\n" + end("producer", 12),
                end("producer", 12) + "            Ok(())\n        })();\n")
    s = replace(s, "        let result = self.collect_stats();",
                begin("phase") + "        let result = self.collect_stats();" + end("phase", 13))
    s = replace(s, "        for &id in &plan.objects.iter().map(|p| p.id).collect::<Vec<_>>() {",
                begin("phase") + "        for &id in &plan.objects.iter().map(|p| p.id).collect::<Vec<_>>() {")
    s = replace(s, "        if fault == Some(Fault::FinalCheck) {", end("phase", 14) + "        if fault == Some(Fault::FinalCheck) {")
    s = replace(s, "        let total = Instant::now();", """        // #region debug-point C:whole transaction wall/thread CPU
        #[cfg(ring_probe)] crate::metrics::probe_reset();
        #[cfg(ring_probe)] let probe_total = crate::metrics::probe_stamp();
        // #endregion
        let total = Instant::now();""")
    s = replace(s, "        let result = (|| {\n            if let Some(delta)", begin("execute_probe") + "        let result = (|| {\n            if let Some(delta)")
    s = replace(s, "        frame.topology_neighbors = tx.neighbors;", end("execute_probe", 15) + "        frame.topology_neighbors = tx.neighbors;")
    s = replace(s, "        let mutated = tx.changed", begin("phase") + "        let mutated = tx.changed")
    s = replace(s, "        frame.stats_ns += elapsed(t);", end("phase", 16) + "        frame.stats_ns += elapsed(t);")
    s = replace(s, "            frame.success = true;", begin("phase") + "            frame.success = true;")
    s = replace(s, "            self.last_attempt = Some(frame.clone());",
                end("phase", 17) + "            self.last_attempt = Some(frame.clone());" + end("probe_total", 0))
    return s

def driver(s):
    s = replace(s, "        for attempt in 0..frames {\n            let start = Instant::now();", """        let mut states = args.get(4).map(|p| File::create_new(p)).transpose()?;
        for attempt in 0..frames {
            let start = Instant::now();""")
    s = replace(s, "            recorder.record(label, 0, attempt, f, start)?;", """            recorder.record(label, 0, attempt, f, start)?;
            // #region debug-point A,B:outside timed frame state verification
            if let Some(states) = &mut states {
                if [0,1,7,8,15,463,6252,8191,9124,9367,9999].contains(&attempt) {
                    use std::io::Write;
                    writeln!(states, "attempt={attempt},stats={:?}", sim.stats())?;
                    for id in sim.active_ids() {
                        let o = sim.object(id)?;
                        write!(states, "{:?},{:?},{:?},{:?}", id, o.key, o.inputs, o.output)?;
                        for i in 0..o.queue.len() {
                            let (item, distance) = o.queue.at(i)?;
                            write!(states, ",{:?}:{:016x}", item, distance.to_bits())?;
                        }
                        writeln!(states)?;
                    }
                    sim.validate()?;
                }
            }
            // #endregion""")
    return s

edit("src/metrics.rs", metrics)
edit("src/motion_plan.rs", planner)
edit("src/simulation.rs", simulation)
edit("examples/trajectory_leaf_retest.rs", driver)
manifest = {
    "source_commit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
    "source_sha256": original,
    "probe_sha256": {n: hashlib.sha256((SRC / n).read_bytes()).hexdigest() for n in original},
    "coarse_points": names,
    "detail_points": detail_names,
    "detail_sampling": "slot/number modulo 16 == 0; 512 of 8192 segments per frame",
    "clocks": "clock_gettime_nsec_np(6)=CLOCK_MONOTONIC, (16)=CLOCK_THREAD_CPUTIME_ID",
    "overlap": "total/planner/execute_release are enclosing spans; subspans not additive to their parents",
}
(OUT / "manifest.json").write_text(json.dumps(manifest, indent=2))
