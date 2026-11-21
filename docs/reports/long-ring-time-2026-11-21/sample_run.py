import json
import subprocess
import time
from pathlib import Path

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-long-ring-time")
with (OUT / "sample-replay.log").open("w") as log:
    replay = subprocess.Popen([str(OUT / "clean"), "long_ring", str(OUT / "sample.csv"), "2400"],
                              cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
    time.sleep(1)
    command = ["/usr/bin/sample", str(replay.pid), "8", "1", "-file", str(OUT / "sample.txt")]
    with (OUT / "sample-command.log").open("w") as samplelog:
        rc = subprocess.run(command, cwd=ROOT, stdout=samplelog, stderr=subprocess.STDOUT).returncode
    replay_rc = replay.wait()
(OUT / "sample-run.json").write_text(json.dumps({
    "command": command, "sample_exit": rc, "replay_exit": replay_rc,
    "scope": "independent stack sampling; exclude timing rows from clean benchmark",
}, indent=2))
raise SystemExit(rc or replay_rc)
