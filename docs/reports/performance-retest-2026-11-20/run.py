"""Serial timing only; collect source identities before starting each suite."""
import datetime
import hashlib
import json
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
OUT = ROOT / "results/tail-retest-2026-11-20"
HERE = Path(__file__).resolve().parent


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    binary = ROOT / "target/release/examples/tail_retest"
    metadata = {
        "started": datetime.datetime.now().astimezone().isoformat(),
        "revision": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "working_tree": subprocess.check_output(["git", "status", "--short"], cwd=ROOT, text=True),
        "environment": {
            name: subprocess.check_output(cmd, text=True).strip()
            for name, cmd in {
                "hardware": ["sysctl", "-n", "hw.model"],
                "cpu": ["sysctl", "-n", "machdep.cpu.brand_string"],
                "logical_cpu": ["sysctl", "-n", "hw.logicalcpu"],
                "memory_bytes": ["sysctl", "-n", "hw.memsize"],
                "os": ["sw_vers"],
                "rustc": ["rustc", "-Vv"],
            }.items()
        },
        "sources": {
            str(p.relative_to(ROOT)): sha(p)
            for folder in ["src", "viewer/src", "examples", "viewer/examples"]
            for p in sorted((ROOT / folder).glob("*.rs"))
        },
        "binaries": {
            name: sha(ROOT / "target/release/examples" / name)
            for name in ["tail_retest", "live_edit_retest"]
        },
        "settings": {
            "frames": 10000, "repeats": 5, "warmup": 32,
            "topology_operations": 10000, "followup": 120,
            "artificial_competition": False, "allocation_diagnostics": False,
            "csv_buffer": 8192, "threshold_ns": 10000000,
        },
        "runs": [],
    }
    # These two suites have already completed in the setup command.
    for suite in ["live-edits", "cohort"]:
        path = OUT / f"{suite}.csv"
        assert path.is_file()
        metadata["runs"].append({
            "suite": suite, "exit_code": 0,
            "csv": str(path.relative_to(ROOT)),
            "log": str((OUT / f"{suite}-runtime.log").relative_to(ROOT)),
            "command": (
                ["target/release/examples/live_edit_retest", str(path.relative_to(ROOT))]
                if suite == "live-edits" else
                ["target/release/examples/tail_retest", "cohort", str(path.relative_to(ROOT))]
            ),
            "started": "before manifest capture; duration and resource usage in runtime log",
        })
    for suite in ["scaling", "rings", "topology"]:
        path = OUT / f"{suite}.csv"
        assert not path.exists(), path
        log = OUT / f"{suite}-runtime.log"
        cmd = [str(binary), suite, str(path)]
        started = datetime.datetime.now().astimezone().isoformat()
        begin = time.monotonic()
        print(f"BEGIN {suite} {started}", flush=True)
        with log.open("w") as stream:
            result = subprocess.run(
                ["/usr/bin/time", "-l", *cmd], cwd=ROOT,
                stdout=stream, stderr=subprocess.STDOUT,
            )
        metadata["runs"].append({
            "suite": suite, "command": cmd, "started": started,
            "elapsed_seconds": time.monotonic() - begin,
            "exit_code": result.returncode,
            "csv": str(path.relative_to(ROOT)), "log": str(log.relative_to(ROOT)),
        })
        (HERE / "runs.json").write_text(json.dumps(metadata, indent=2) + "\n")
        print(f"END {suite} rc={result.returncode} seconds={time.monotonic()-begin:.3f}", flush=True)
        assert result.returncode == 0
    metadata["finished"] = datetime.datetime.now().astimezone().isoformat()
    (HERE / "runs.json").write_text(json.dumps(metadata, indent=2) + "\n")


if __name__ == "__main__":
    main()
