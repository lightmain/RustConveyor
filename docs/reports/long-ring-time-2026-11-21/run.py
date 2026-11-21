import datetime
import json
import subprocess
import time
import urllib.request
from pathlib import Path

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-long-ring-time")
env = dict(line.split("=", 1) for line in (OUT / "long-ring-time.env").read_text().splitlines() if "=" in line)
url = env["DEBUG_SERVER_URL"]
urllib.request.urlopen(urllib.request.Request(url.replace("/event", "/logs"), method="DELETE"), timeout=3).read()

build_command = [
    "cargo", "build", "--release", "--manifest-path", str(OUT / "source/Cargo.toml"),
    "-p", "rust_conveyor", "--example", "trajectory_leaf_retest",
]
import os
build_env = dict(os.environ, CARGO_TARGET_DIR=str(OUT / "target"),
                 RUSTFLAGS="--cfg ring_probe --cfg ring_detail --check-cfg=cfg(ring_probe) --check-cfg=cfg(ring_detail)")
with (OUT / "build-detail.log").open("w") as log:
    subprocess.run(build_command, cwd=ROOT, env=build_env, stdout=log, stderr=subprocess.STDOUT, check=True)
import shutil
shutil.copy2(OUT / "target/release/examples/trajectory_leaf_retest", OUT / "detail")

records = []
for binary, label in [("clean", "clean1"), ("coarse", "coarse1"), ("detail", "detail"), ("coarse", "coarse2"), ("clean", "clean2")]:
    command = [str(OUT / binary), "long_ring", str(OUT / f"{label}.csv"), "10000", str(OUT / f"{label}.states")]
    start = time.monotonic()
    timestamp = datetime.datetime.now().astimezone().isoformat()
    with (OUT / f"{label}.log").open("w") as log:
        rc = subprocess.run(command, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT).returncode
    record = {"label": label, "command": command, "started": timestamp,
              "seconds": time.monotonic() - start, "exit_code": rc}
    records.append(record)
    (OUT / "runs.json").write_text(json.dumps(records, indent=2))
    # #region debug-point A,B,C:transport only after the timed process exits
    event = {"sessionId": "long-ring-time", "runId": "pre-fix/" + label,
             "hypothesisId": "A,B,C", "location": "examples/trajectory_leaf_retest",
             "msg": "[DEBUG] deterministic long-ring replay finished", "data": record}
    urllib.request.urlopen(urllib.request.Request(url, data=json.dumps(event).encode(),
                           headers={"Content-Type": "application/json"}), timeout=3).read()
    # #endregion
    if rc:
        raise SystemExit(rc)
