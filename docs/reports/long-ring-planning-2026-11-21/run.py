import datetime
import json
import os
import subprocess
import sys
import time
from pathlib import Path

OUT = Path("/tmp/rust-conveyor-long-ring-planning")
records = []
for spec in sys.argv[1:]:
    binary, label = spec.split("=", 1)
    path = OUT / f"{label}.csv"
    command = [binary, "long_ring", str(path), "10000"]
    if os.environ.get("LONG_RING_SNAPSHOTS"):
        command.append(str(OUT / f"{label}.states"))
    start = time.monotonic()
    timestamp = datetime.datetime.now().astimezone().isoformat()
    with (OUT / f"{label}.log").open("w") as log:
        rc = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT).returncode
    record = {"label": label, "command": command, "started": timestamp, "seconds": time.monotonic() - start, "exit_code": rc}
    records.append(record)
    (OUT / f"runs-{sys.argv[1].split('=')[1]}.json").write_text(json.dumps(records, indent=2))
    print(record, flush=True)
    if rc:
        raise SystemExit(rc)
