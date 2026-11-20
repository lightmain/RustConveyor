"""Run paired, serial timing/tracing replays; never time the probe as production."""
import datetime
import hashlib
import json
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
OUT = ROOT / "results/trajectory-leaves-2026-11-21"
BUILD = Path("/tmp/rust-conveyor-leaves-20261121")
COUNTS = {
    "segments_stable": 10000, "segments_empty": 10000, "empty_ring": 10000,
    "long_ring": 10000, "long_chain": 10000, "topology": 3100, "cohort": 256,
}


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    metadata_path = HERE / "runs.json"
    if metadata_path.exists():
        metadata = json.loads(metadata_path.read_text())
    else:
        metadata = {
            "revision": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
            "sources": {str(p.relative_to(ROOT)): sha(p) for p in
                        sorted((ROOT / "src").glob("*.rs")) +
                        [ROOT / "Cargo.toml", ROOT / "examples/trajectory_leaf_retest.rs"]},
            "binaries": {name: sha(BUILD / name) for name in ["clean", "trace"]},
            "environment": {
                name: subprocess.check_output(cmd, text=True).strip()
                for name, cmd in {
                    "cpu": ["sysctl", "-n", "machdep.cpu.brand_string"],
                    "memory": ["sysctl", "-n", "hw.memsize"],
                    "os": ["sw_vers"], "rustc": ["rustc", "-Vv"],
                }.items()
            },
            "settings": {
                "warmup": 32, "repeats": 1, "counts": COUNTS,
                "topology_followup": 120, "csv_buffer": 8192,
                "threshold_ns": 10000000, "allocation_diagnostics": False,
                "timing": "clean frame_total_ns including Recorder insertion, excluding CSV flush",
                "probe": "separate replay; same Span size; Weak prevents identity reuse",
            },
            "runs": [],
        }
    for case in sys.argv[1:]:
        assert case in COUNTS
        for mode in ["clean", "trace"]:
            csv_path = OUT / f"{case}-{mode}.csv"
            assert not csv_path.exists(), csv_path
            command = [str(BUILD / mode), case, str(csv_path), str(COUNTS[case])]
            log = OUT / f"{case}-{mode}.log"
            started = datetime.datetime.now().astimezone().isoformat()
            begin = time.monotonic()
            print(f"BEGIN {case} {mode} {started}", flush=True)
            with log.open("w") as stream:
                result = subprocess.run(["/usr/bin/time", "-l", *command],
                                        cwd=ROOT, stdout=stream, stderr=subprocess.STDOUT)
            metadata["runs"].append({
                "case": case, "mode": mode, "command": command, "started": started,
                "seconds": time.monotonic() - begin, "exit_code": result.returncode,
                "csv": str(csv_path.relative_to(ROOT)), "log": str(log.relative_to(ROOT)),
            })
            metadata_path.write_text(json.dumps(metadata, ensure_ascii=False, indent=2) + "\n")
            print(f"END {case} {mode} rc={result.returncode} seconds={time.monotonic()-begin:.2f}", flush=True)
            assert result.returncode == 0
    for name in ["tests.log", "tests-release.log", "build-clean.log", "build-trace.log"]:
        if (BUILD / name).exists():
            shutil.copyfile(BUILD / name, HERE / name)


if __name__ == "__main__":
    main()
