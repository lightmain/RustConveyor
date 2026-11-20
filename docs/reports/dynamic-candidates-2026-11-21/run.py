from pathlib import Path
import json
import subprocess
import sys
import time

BASE = Path("/tmp/rust-conveyor-dynamic-no-recovery-20261121")
SCENES = {
    "long_ring": 10000, "long_ring_reverse": 10000, "segments_stable": 10000,
    "segments_empty": 10000, "empty_ring": 10000, "long_chain": 10000,
    "topology": 3100, "cohort": 256, "candidate_changes": 1500,
    "zero_speed": 1500, "multi_gaps": 1500,
}
mode = sys.argv[1]
assert mode in ["timing", "checks"], "mode must be timing or checks"
scenes = sys.argv[2:] or [
    s for s in SCENES if mode == "timing" or (s != "topology" and not s.endswith("_reverse"))
]
records = []
for scene in scenes:
    name = scene.removesuffix("_reverse")
    for variant in (["after", "before"] if scene.endswith("_reverse") else ["before", "after"]):
        stem = f"{scene}-{variant}" if mode == "timing" else f"check-{scene}-{variant}"
        path = BASE / (stem + (".csv" if mode == "timing" else ".states"))
        binary = BASE / (variant if mode == "timing" else f"check-{variant}")
        command = [str(binary), name, str(path)]
        if mode == "timing":
            command.append(str(SCENES[scene]))
        command = ["/usr/bin/time", "-l", *command]
        print(time.strftime("%H:%M:%S"), command, flush=True)
        started = time.monotonic()
        with (BASE / f"{stem}.log").open("wb") as log:
            result = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT)
        record = {"scene": scene, "variant": variant, "seconds": time.monotonic() - started,
                  "command": command, "returncode": result.returncode}
        records.append(record)
        (BASE / f"runs-{mode}-{scenes[0]}.json").write_text(json.dumps(records, indent=2) + "\n")
        if result.returncode:
            raise RuntimeError(f"{stem} failed; read {BASE / f'{stem}.log'}")
        print(time.strftime("%H:%M:%S"), "DONE", scene, variant, flush=True)
