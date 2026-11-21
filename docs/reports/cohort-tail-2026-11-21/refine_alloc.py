from pathlib import Path
import os
import subprocess

OUT=Path("/tmp/rust-conveyor-cohort-tail")
A=OUT/"alloc"
f=A/"src/motion_plan.rs"
s=f.read_text()
s=s.replace("pub struct PlanningWork {","pub struct PlanningWork {\n"
            "    // #region debug-point C: all singleton batches\n"
            "    pub tail_single_allocs: u64,\n"
            "    pub tail_single_alloc_bytes: u64,\n"
            "    pub tail_single_frees: u64,\n    // #endregion\n")
f.write_text(s)
f=A/"src/branch_plan.rs"
s=f.read_text()
old="                let tail_t = std::time::Instant::now();\n                p.batch(&groups[group])?;"
assert s.count(old)==1
s=s.replace(old,"                let tail_a = crate::metrics::tail_alloc_snapshot();\n"+old)
old="                else { p.work.tail_single_ns += tail_ns; }"
assert s.count(old)==1
s=s.replace(old,"                else {\n"
            "                    p.work.tail_single_ns += tail_ns;\n"
            "                    let a = crate::metrics::tail_alloc_snapshot();\n"
            "                    p.work.tail_single_allocs += a[0]-tail_a[0];\n"
            "                    p.work.tail_single_alloc_bytes += a[1]-tail_a[1];\n"
            "                    p.work.tail_single_frees += a[2]-tail_a[2];\n"
            "                }")
f.write_text(s)
env=dict(os.environ,CARGO_TARGET_DIR=str(OUT/"target/alloc"))
with (OUT/"build-alloc-refined.log").open("w") as log:
    subprocess.run(["cargo","build","--release","--example","query_retest"],
                   cwd=A,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
with (OUT/"alloc-refined.log").open("w") as log:
    subprocess.run([str(OUT/"target/alloc/release/examples/query_retest"),"time","cohort",
                    str(OUT/"alloc-refined.csv"),"400"],
                   stdout=log,stderr=subprocess.STDOUT,check=True)
print("Refined singleton allocation counts completed.")
