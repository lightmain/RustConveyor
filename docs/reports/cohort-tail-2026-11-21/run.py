from pathlib import Path
import subprocess
import json
import time

OUT = Path("/tmp/rust-conveyor-cohort-tail")
runs = []
for label, repeat in [("clean", 1), ("probe", 1), ("probe", 2), ("clean", 2)]:
    output = OUT / f"time-{label}-r{repeat}.csv"
    command = [str(OUT / "target" / label / "release/examples/query_retest"),
               "time", "cohort", str(output), "1000"]
    start = time.time_ns()
    with (OUT / f"time-{label}-r{repeat}.log").open("w") as log:
        result = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT)
    runs.append(dict(label=label, repeat=repeat, start=start, end=time.time_ns(),
                     returncode=result.returncode, command=command))
    (OUT / "runs.json").write_text(json.dumps(runs, indent=2))
    result.check_returncode()
    print(f"DONE time {label} r{repeat}", flush=True)
for label in ["clean", "probe"]:
    command = [str(OUT / "target" / label / "release/examples/query_retest"),
               "check", "cohort", str(OUT / f"check-{label}.states"), "1000"]
    with (OUT / f"check-{label}.log").open("w") as log:
        subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, check=True)
    print(f"DONE exact check {label}", flush=True)
