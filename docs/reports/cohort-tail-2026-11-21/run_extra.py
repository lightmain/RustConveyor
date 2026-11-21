from pathlib import Path
import os
import subprocess
import json

OUT = Path("/tmp/rust-conveyor-cohort-tail")
for label, example in [("alloc","query_retest"),("clean","cohort_phases")]:
    env=dict(os.environ,CARGO_TARGET_DIR=str(OUT/"target"/label))
    with (OUT/f"build-{label}-{example}.log").open("w") as log:
        subprocess.run(["cargo","build","--release","--example",example],
                       cwd=OUT/label,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
command=[str(OUT/"target/alloc/release/examples/query_retest"),
         "time","cohort",str(OUT/"alloc-observation.csv"),"400"]
with (OUT/"alloc-observation.log").open("w") as log:
    subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,check=True)
(OUT/"alloc-run.json").write_text(json.dumps(dict(command=command,frames=400,
                                  purpose="allocation counts; excluded from performance results"),indent=2))
with (OUT/"public-phases.csv").open("w") as data, (OUT/"public-phases.log").open("w") as log:
    data.write("attempt,merge,items_per_queue,head_distance,count\n")
    data.flush()
    subprocess.run([str(OUT/"target/clean/release/examples/cohort_phases")],
                   stdout=data,stderr=log,check=True)
print("Completed allocation counts and public head-phase observations.")
