"""Serial paired replays. Logs and build artifacts stay in /tmp."""
import datetime
import hashlib
import json
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
OUT = ROOT / "results/trajectory-direct-2026-11-21"
BUILD = Path("/tmp/rust-conveyor-direct-20261121")
CASES = {"cohort": 256, "segments_empty": 10000, "topology": 3100,
         "segments_stable": 10000, "empty_ring": 10000,
         "long_chain": 10000, "long_ring": 10000}


def sha(path):
    h = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    baseline = Path("/tmp/rust-conveyor-leaves-20261121/clean")
    old = json.loads((ROOT / "docs/reports/performance-leaves-2026-11-21/runs.json").read_text())
    assert sha(baseline) == old["binaries"]["clean"]
    metadata = {
        "revision": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "baseline_identity": old,
        "sources": {str(p.relative_to(ROOT)): sha(p) for p in
                    sorted((ROOT / "src").glob("*.rs")) +
                    [ROOT / "Cargo.toml", ROOT / "examples/trajectory_leaf_retest.rs"]},
        "binaries": {"tree": sha(baseline), "direct": sha(BUILD / "direct")},
        "environment": {name: subprocess.check_output(cmd, text=True).strip() for name, cmd in {
            "cpu": ["sysctl", "-n", "machdep.cpu.brand_string"],
            "memory": ["sysctl", "-n", "hw.memsize"], "os": ["sw_vers"], "rustc": ["rustc", "-Vv"],
        }.items()},
        "settings": {"warmup": 32, "repeats": 1, "counts": CASES,
                     "topology_followup": 120, "threshold_ns": 10000000, "csv_buffer": 8192,
                     "timing": "frame_total_ns including Recorder insertion, excluding CSV flush",
                     "allocation_diagnostics": False,
                     "serial": True, "cpu_frequency_locked": False},
        "runs": [],
    }
    for index, (case, count) in enumerate(CASES.items()):
        for mode in (["tree", "direct"] if index % 2 == 0 else ["direct", "tree"]):
            csv_path = OUT / f"{case}-{mode}.csv"
            assert not csv_path.exists(), csv_path
            binary = baseline if mode == "tree" else BUILD / "direct"
            command = [str(binary), case, str(csv_path), str(count)]
            log = BUILD / f"{case}-{mode}.log"
            started = datetime.datetime.now().astimezone().isoformat()
            begin = time.monotonic()
            print(f"BEGIN {case} {mode} {started}", flush=True)
            with log.open("w") as stream:
                result = subprocess.run(["/usr/bin/time", "-l", *command], cwd=ROOT,
                                        stdout=stream, stderr=subprocess.STDOUT)
            record = {"case": case, "mode": mode, "command": command, "started": started,
                      "seconds": time.monotonic() - begin, "exit_code": result.returncode,
                      "csv": str(csv_path.relative_to(ROOT)), "log": str(log)}
            metadata["runs"].append(record)
            (HERE / "runs.json").write_text(json.dumps(metadata, ensure_ascii=False, indent=2) + "\n")
            print(f"END {case} {mode} rc={result.returncode} seconds={record['seconds']:.2f}", flush=True)
            assert result.returncode == 0, log


if __name__ == "__main__":
    main()
