from pathlib import Path
import hashlib
import subprocess

base = Path("/tmp/rust-conveyor-query-opt-20261121")
for scene in ["long_ring", "gate", "cohort"]:
    sums = []
    for variant in ["before", "after"]:
        output = base / f"check-{scene}-{variant}.states"
        command = [str(base / f"check-{variant}"), scene, str(output)]
        print(command, flush=True)
        with (base / f"check-{scene}-{variant}.log").open("wb") as log:
            subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, check=True)
        sums.append(hashlib.sha256(output.read_bytes()).hexdigest())
    assert sums[0] == sums[1], f"{scene}: different state snapshots {sums}"
    print("PASS", scene, sums[0], flush=True)
