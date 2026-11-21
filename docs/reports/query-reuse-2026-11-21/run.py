from pathlib import Path
import datetime
import json
import subprocess
import sys
import time

OUT = Path("/tmp/rust-conveyor-query-reuse")
mode = sys.argv[1]
case = sys.argv[2]
frames = sys.argv[3]
tag = sys.argv[4]
order = sys.argv[5:] or ["before", "after"]
records = []
for label in order:
    path = OUT / f"{mode}-{case}-{tag}-{label}.csv"
    command = ["/usr/bin/time", "-l", str(OUT / label / "timing"), mode, case, str(path), frames]
    start = time.monotonic()
    timestamp = datetime.datetime.now().astimezone().isoformat()
    with path.with_suffix(".log").open("w") as log:
        result = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT)
    record = dict(label=label, command=command, started=timestamp,
                  seconds=time.monotonic() - start, exit_code=result.returncode)
    records.append(record)
    (OUT / f"runs-{mode}-{case}-{tag}.json").write_text(json.dumps(records, indent=2))
    if result.returncode:
        raise SystemExit(result.returncode)
    print(record, flush=True)
