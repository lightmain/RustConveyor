from pathlib import Path
import subprocess
import sys
import time

base = Path("/tmp/rust-conveyor-query-opt-20261121")
scenes = {
    "long_ring": 10000,
    "segments_stable": 10000,
    "segments_empty": 10000,
    "empty_ring": 10000,
    "long_chain": 10000,
    "topology": 3100,
    "cohort": 256,
}
for scene in sys.argv[1:]:
    reverse = scene == "long_ring_reverse"
    name = "long_ring" if reverse else scene
    for variant in (["after", "before"] if reverse else ["before", "after"]):
        prefix = base / f"{scene}-{variant}"
        command = [str(base / variant), name, str(prefix.with_suffix(".csv")), str(scenes[name])]
        print(time.strftime("%Y-%m-%d %H:%M:%S"), command, flush=True)
        with prefix.with_suffix(".log").open("wb") as log:
            subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, check=True)
        print(time.strftime("%Y-%m-%d %H:%M:%S"), "DONE", scene, variant, flush=True)
