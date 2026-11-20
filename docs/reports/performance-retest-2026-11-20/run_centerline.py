"""Run the production ring comparison after the historical timing has ended."""
import datetime
import hashlib
import json
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
RAW = ROOT / "results/tail-retest-2026-11-20"


def main():
    metadata = json.loads((HERE / "runs.json").read_text())
    assert "finished" in metadata
    assert all(r["exit_code"] == 0 for r in metadata["runs"])
    output = RAW / "centerline-rings.csv"
    assert not output.exists()
    binary = ROOT / "target/release/examples/centerline_ring_retest"
    source = ROOT / "examples/centerline_ring_retest.rs"
    metadata["binaries"]["centerline_ring_retest"] = hashlib.sha256(binary.read_bytes()).hexdigest()
    metadata["sources"][str(source.relative_to(ROOT))] = hashlib.sha256(source.read_bytes()).hexdigest()
    command = [str(binary), str(output)]
    log = RAW / "centerline-rings-runtime.log"
    started = datetime.datetime.now().astimezone().isoformat()
    begin = time.monotonic()
    with log.open("w") as stream:
        result = subprocess.run(
            ["/usr/bin/time", "-l", *command], cwd=ROOT,
            stdout=stream, stderr=subprocess.STDOUT,
        )
    metadata["runs"].append({
        "suite": "centerline-rings", "command": command,
        "started": started, "elapsed_seconds": time.monotonic() - begin,
        "exit_code": result.returncode, "csv": str(output.relative_to(ROOT)),
        "log": str(log.relative_to(ROOT)),
    })
    metadata["finished"] = datetime.datetime.now().astimezone().isoformat()
    (HERE / "runs.json").write_text(json.dumps(metadata, indent=2) + "\n")
    assert result.returncode == 0
    print(f"DONE centerline-rings seconds={time.monotonic()-begin:.3f}")


if __name__ == "__main__":
    main()
