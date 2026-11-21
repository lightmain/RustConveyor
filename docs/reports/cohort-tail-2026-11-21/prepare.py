from pathlib import Path
import shutil
import hashlib
import json
import subprocess
import os

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-cohort-tail")
hashes = json.loads((ROOT / "docs/reports/query-reuse-2026-11-21/after-sources.json").read_text())
assert all(hashlib.sha256((ROOT / p).read_bytes()).hexdigest() == h for p, h in hashes.items())
(OUT / "source-hashes.json").write_text(json.dumps(hashes, indent=2))

for label in ["clean", "probe"]:
    dest = OUT / label
    dest.mkdir(exist_ok=False)
    shutil.copytree(ROOT / "src", dest / "src")
    shutil.copytree(ROOT / "examples", dest / "examples")
    manifest = (ROOT / "Cargo.toml").read_text().split("[workspace]")[0]
    (dest / "Cargo.toml").write_text(manifest)
    shutil.copy2(ROOT / "Cargo.lock", dest / "Cargo.lock")
    center = (dest / "examples/centerline_ring_retest.rs").read_text()
    (dest / "examples/query_centerline_fixture.rs").write_text(
        center.replace("fn build(case: &str)", "pub fn build(case: &str)"))
    driver = (ROOT / "docs/reports/query-reuse-2026-11-21/query_retest.rs").read_text()
    # Buffered counters are exported after step timing. Detailed phases live in
    # PlanningWork in the probe copy, keeping all observations frame-local.
    driver = driver.replace("let mut clocks = Vec::with_capacity(frames);",
        "let mut clocks = Vec::with_capacity(frames);\n"
        "        let mut work = Vec::with_capacity(frames);")
    driver = driver.replace("recorder.record(label, 0, tick, f, start)?;",
        "work.push(f.planning);\n            recorder.record(label, 0, tick, f, start)?;")
    driver = driver.replace("for (wall, cpu) in clocks {",
        'let mut details = BufWriter::new(File::create_new(format!("{output}.work"))?);\n'
        '        for (tick, w) in work.iter().enumerate() {\n'
        '            writeln!(details, "{tick}|{w:?}")?;\n'
        '        }\n        for (wall, cpu) in clocks {')
    # Check replay exports all ordinary counters as well as exact public state.
    driver = driver.replace(
        "(f.planning.predictions, f.planning.seeds, f.planning.reservations,\n"
        "                          f.planning.requests, f.planning.retries, f.planning.candidate_checks,\n"
        "                          f.planning.candidate_updates, f.planning.graph_visits)",
        "f.planning")
    (dest / "examples/query_retest.rs").write_text(driver)

P = OUT / "probe"
def replace(path, old, new, count=1):
    file = P / path
    text = file.read_text()
    assert text.count(old) == count, (path, old, text.count(old))
    file.write_text(text.replace(old, new))

fields = ["tail_big_candidate_ns", "tail_big_arbitrate_ns", "tail_big_predict_ns",
          "tail_big_handoff_ns", "tail_big_publish_ns", "tail_big_cleanup_ns",
          "tail_big_ns", "tail_single_ns", "tail_graph_ns", "tail_groups",
          "tail_largest_group", "tail_components", "tail_cyclic",
          "tail_motion_depart_ns", "tail_motion_other_ns",
          "tail_commit_depart_ns", "tail_commit_produce_ns", "tail_collect_ns",
          "tail_drop_ns", "tail_journal_ns",
          "tail_big_candidate_queries", "tail_big_predict_queries"]
replace("src/motion_plan.rs", "pub struct PlanningWork {",
        "pub struct PlanningWork {\n    // #region debug-point A B C: frame-local phase measurements\n"
        + "".join(f"    pub {f}: u64,\n" for f in fields)
        + "    // #endregion\n")
replace("src/branch_plan.rs",
        "        self.work.competition_batches += 1;",
        "        // #region debug-point B C: only the large cohort gets detailed clocks\n"
        "        let tail_detail = members.len() > 1;\n"
        "        let mut tail_t = std::time::Instant::now();\n"
        "        let tail_q = self.work.trajectory_queries;\n"
        "        // #endregion\n"
        "        self.work.competition_batches += 1;")
replace("src/branch_plan.rs",
        "        let mut held: BTreeMap<usize, (Option<usize>, usize, Distance)> = BTreeMap::new();",
        "        // #region debug-point C\n"
        "        if tail_detail {\n"
        "            self.work.tail_big_candidate_ns += tail_t.elapsed().as_nanos() as u64;\n"
        "            self.work.tail_big_candidate_queries += self.work.trajectory_queries - tail_q;\n"
        "            tail_t = std::time::Instant::now();\n"
        "        }\n        // #endregion\n"
        "        let mut held: BTreeMap<usize, (Option<usize>, usize, Distance)> = BTreeMap::new();")
replace("src/branch_plan.rs", "        let batch_bytes = candidates.capacity()",
        "        // #region debug-point B\n"
        "        if tail_detail {\n"
        "            self.work.tail_big_arbitrate_ns += tail_t.elapsed().as_nanos() as u64;\n"
        "            tail_t = std::time::Instant::now();\n"
        "        }\n        let tail_q = self.work.trajectory_queries;\n"
        "        // #endregion\n"
        "        let batch_bytes = candidates.capacity()")
replace("src/branch_plan.rs",
        "        // Handoff is planned before any frontier is published.",
        "        // #region debug-point C\n"
        "        if tail_detail {\n"
        "            self.work.tail_big_predict_ns += tail_t.elapsed().as_nanos() as u64;\n"
        "            self.work.tail_big_predict_queries += self.work.trajectory_queries - tail_q;\n"
        "            tail_t = std::time::Instant::now();\n"
        "        }\n        // #endregion\n"
        "        // Handoff is planned before any frontier is published.")
replace("src/branch_plan.rs", "        if self.fault == Some(Fault::AfterReservation)",
        "        // #region debug-point C\n"
        "        if tail_detail {\n"
        "            self.work.tail_big_handoff_ns += tail_t.elapsed().as_nanos() as u64;\n"
        "            tail_t = std::time::Instant::now();\n"
        "        }\n        // #endregion\n"
        "        if self.fault == Some(Fault::AfterReservation)")
replace("src/branch_plan.rs",
        "        Ok(())\n    }\n\n    fn preferred(",
        "        // #region debug-point C: include temporary container destruction\n"
        "        if tail_detail {\n"
        "            self.work.tail_big_publish_ns += tail_t.elapsed().as_nanos() as u64;\n"
        "            tail_t = std::time::Instant::now();\n"
        "        }\n"
        "        drop(candidates); drop(targets); drop(held); drop(next); drop(selected); drop(queue);\n"
        "        if tail_detail {\n"
        "            self.work.tail_big_cleanup_ns += tail_t.elapsed().as_nanos() as u64;\n"
        "        }\n        // #endregion\n"
        "        Ok(())\n    }\n\n    fn preferred(")
replace("src/branch_plan.rs", "    let old = sim.planning_cache.borrow().branch.clone();",
        "    // #region debug-point B C\n"
        "    let tail_graph_t = std::time::Instant::now();\n    // #endregion\n"
        "    let old = sim.planning_cache.borrow().branch.clone();")
replace("src/branch_plan.rs", "    let count = graph.ids.len();",
        "    // #region debug-point B\n"
        "    work.tail_graph_ns = tail_graph_t.elapsed().as_nanos() as u64;\n"
        "    work.tail_groups = graph.groups.len() as u64;\n"
        "    work.tail_largest_group = graph.groups.iter().map(|g| g.len()).max().unwrap_or(0) as u64;\n"
        "    work.tail_components = graph.components.len() as u64;\n"
        "    // #endregion\n"
        "    let count = graph.ids.len();")
replace("src/branch_plan.rs", "            if cyclic {\n                p.work.conservative_components",
        "            // #region debug-point B\n"
        "            p.work.tail_cyclic += u64::from(cyclic);\n            // #endregion\n"
        "            if cyclic {\n                p.work.conservative_components")
replace("src/branch_plan.rs", "                p.batch(&groups[group])?;",
        "                // #region debug-point B C: complete large/singleton batch time\n"
        "                let tail_t = std::time::Instant::now();\n"
        "                p.batch(&groups[group])?;\n"
        "                let tail_ns = tail_t.elapsed().as_nanos() as u64;\n"
        "                if groups[group].len() > 1 { p.work.tail_big_ns += tail_ns; }\n"
        "                else { p.work.tail_single_ns += tail_ns; }\n"
        "                // #endregion")

# Motion calls are sampled (64/8192 objects) to avoid per-object clock overhead.
# Counts separately identify objects with departures, while phase estimates
# scale the representative samples by 128 in postprocessing.
replace("src/simulation.rs", "            if let Err(e) = apply_motion(",
        "            // #region debug-point A: sample one in 128 logical slots\n"
        "            let tail_sample = planned.slot % 128 == 0;\n"
        "            let tail_t = tail_sample.then(Instant::now);\n"
        "            // #endregion\n"
        "            if let Err(e) = apply_motion(")
replace("src/simulation.rs", "            o.queue.set_owner(id, &mut tx.nodes);\n            if !planned.motion.departures.is_empty()",
        "            // #region debug-point A\n"
        "            if let Some(t) = tail_t {\n"
        "                if planned.motion.departures.is_empty() { frame.planning.tail_motion_other_ns += elapsed(t); }\n"
        "                else { frame.planning.tail_motion_depart_ns += elapsed(t); }\n"
        "            }\n            // #endregion\n"
        "            o.queue.set_owner(id, &mut tx.nodes);\n            if !planned.motion.departures.is_empty()")
replace("src/simulation.rs",
        "        let result = (|| {\n            for planned in &plan.objects {",
        "        let result = (|| {\n            // #region debug-point A\n"
        "            let tail_t = Instant::now();\n            // #endregion\n"
        "            for planned in &plan.objects {")
replace("src/simulation.rs",
        "            for planned in &plan.objects {\n                let id = planned.id;",
        "            // #region debug-point A\n"
        "            frame.planning.tail_commit_depart_ns = elapsed(tail_t);\n"
        "            let tail_t = Instant::now();\n            // #endregion\n"
        "            for planned in &plan.objects {\n                let id = planned.id;")
replace("src/simulation.rs",
        "            Ok(())\n        })();\n        frame.boundary_commit_ns",
        "            // #region debug-point A\n"
        "            frame.planning.tail_commit_produce_ns = elapsed(tail_t);\n            // #endregion\n"
        "            Ok(())\n        })();\n        frame.boundary_commit_ns")
replace("src/simulation.rs", "        frame.stats_ns = elapsed(t);\n        result?;",
        "        frame.stats_ns = elapsed(t);\n"
        "        // #region debug-point A\n"
        "        frame.planning.tail_collect_ns = frame.stats_ns;\n        // #endregion\n"
        "        result?;")
replace("src/simulation.rs", "        frame.stats_ns += elapsed(execute_start).saturating_sub(measured_steps);",
        "        // #region debug-point A C\n"
        "        frame.planning.tail_drop_ns = elapsed(execute_start).saturating_sub(measured_steps);\n"
        "        frame.stats_ns += frame.planning.tail_drop_ns;\n        // #endregion")
replace("src/simulation.rs", "        frame.stats_ns += elapsed(t);\n        if let Err(error)",
        "        // #region debug-point A\n"
        "        frame.planning.tail_journal_ns = elapsed(t);\n"
        "        frame.stats_ns += frame.planning.tail_journal_ns;\n        // #endregion\n"
        "        if let Err(error)")

with (OUT / "instrumentation.patch").open("w") as f:
    for path in ["src/motion_plan.rs", "src/branch_plan.rs", "src/simulation.rs"]:
        subprocess.run(["diff", "-u", str(OUT / "clean" / path), str(P / path)],
                       stdout=f, check=False)
(OUT / "fields.json").write_text(json.dumps(fields))
for label in ["clean", "probe"]:
    env = dict(os.environ, CARGO_TARGET_DIR=str(OUT / "target" / label))
    with (OUT / f"build-{label}.log").open("w") as f:
        subprocess.run(["cargo", "build", "--release", "--example", "query_retest"],
                       cwd=OUT / label, env=env, stdout=f, stderr=subprocess.STDOUT, check=True)
print("Source hashes match archive; clean and probe builds succeeded.")
