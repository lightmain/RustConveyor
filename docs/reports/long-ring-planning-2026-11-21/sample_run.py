import json
import subprocess
import time
from pathlib import Path

out = Path("/tmp/rust-conveyor-long-ring-planning")
with (out / "sample-replay.log").open("w") as log:
    replay = subprocess.Popen(
        ["/tmp/rust-conveyor-direct-20261121/direct", "long_ring", str(out / "sample-replay.csv"), "1800"],
        stdout=log, stderr=subprocess.STDOUT,
    )
    time.sleep(1)
    with (out / "sample-command.log").open("w") as samplelog:
        command = ["/usr/bin/sample", str(replay.pid), "8", "1", "-file", str(out / "sample.txt")]
        rc = subprocess.run(command, stdout=samplelog, stderr=subprocess.STDOUT).returncode
    replay_rc = replay.wait()
    (out / "sample-run.json").write_text(json.dumps({
        "command": command, "sample_exit": rc, "replay_exit": replay_rc,
        "scope": "diagnostic sampling only; exclude timings from clean distribution",
    }, indent=2))
    print("sample_exit", rc, "replay_exit", replay_rc)
    raise SystemExit(rc or replay_rc)
