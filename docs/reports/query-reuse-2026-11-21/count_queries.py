from pathlib import Path
import os
import re
import shutil
import subprocess

OUT = Path("/tmp/rust-conveyor-query-reuse")
for label in ["before", "after"]:
    src = OUT / f"{label}-count"
    shutil.copytree(OUT / label, src, ignore=shutil.ignore_patterns("timing"))
    metrics = src / "src/metrics.rs"
    metrics.write_text(metrics.read_text() + """
#[cfg(query_probe)]
std::thread_local! {
    static QUERIES: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) };
}
#[cfg(query_probe)]
pub fn query_reset() { QUERIES.with(|v| v.set([0; 4])); }
#[cfg(query_probe)]
pub fn query_counts() -> [u64; 4] { QUERIES.with(|v| v.get()) }
#[cfg(query_probe)]
pub fn query_inc(i: usize) {
    QUERIES.with(|v| { let mut a = v.get(); a[i] += 1; v.set(a); });
}
#[cfg(query_probe)]
pub fn query_slot(i: usize) -> usize { query_inc(1); i }
""")
    sim = src / "src/simulation.rs"
    text = sim.read_text()
    needles = [
        ("    pub fn object(&self, id: SegmentId) -> Result<&Object, Error> {\n",
         "        #[cfg(query_probe)] crate::metrics::query_inc(3);\n"),
        ("    ) -> Result<crate::segment_view::SegmentView<'_>, Error> {\n",
         "        #[cfg(query_probe)] crate::metrics::query_inc(0);\n"),
    ]
    for needle, extra in needles:
        assert text.count(needle) == 1
        text = text.replace(needle, needle + extra)
    sim.write_text(text)
    for name in ["motion_plan.rs", "branch_plan.rs"]:
        path = src / "src" / name
        text = path.read_text()
        text = re.sub(r"\b(?:self\.)?slots\[&[a-z_]+\]",
                      lambda m: "crate::metrics::query_slot(" + m.group(0) + ")", text)
        path.write_text(text)
    cache = src / "src/planning_cache.rs"
    needle = "        let Some(&i) = t.slots.get(&id) else { return };"
    text = cache.read_text()
    assert text.count(needle) == 1
    cache.write_text(text.replace(needle, "        crate::metrics::query_inc(2);\n" + needle))
    env = dict(os.environ, CARGO_TARGET_DIR=str(OUT / f"{label}-count-target"),
               RUSTFLAGS="--cfg query_probe --check-cfg=cfg(query_probe)")
    with (OUT / f"build-{label}-count.log").open("w") as log:
        subprocess.run(["cargo", "build", "--release", "--example", "query_retest"],
                       cwd=src, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
    binary = OUT / f"{label}-count-target/release/examples/query_retest"
    shutil.copy2(binary, src / "counter")
    for case in ["long_ring", "centerline_long_ring", "centerline_merges", "cohort"]:
        output = OUT / f"count-{case}-{label}.csv"
        with (OUT / f"count-{case}-{label}.log").open("w") as log:
            subprocess.run([str(src / "counter"), "count", case, str(output), "1000"],
                           stdout=log, stderr=subprocess.STDOUT, check=True)
