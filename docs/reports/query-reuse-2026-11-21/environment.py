from pathlib import Path
import json
import subprocess

def read(args):
    return subprocess.check_output(args, text=True).strip()

data = {
    "rustc": read(["rustc", "--version"]),
    "macos": read(["sw_vers"]),
    "cpu": read(["sysctl", "-n", "machdep.cpu.brand_string"]),
    "memory_bytes": int(read(["sysctl", "-n", "hw.memsize"])),
    "logical_cpus": int(read(["sysctl", "-n", "hw.logicalcpu"])),
    "warmup_frames": 120,
    "date": "2026-11-21",
    "timing_processes_parallel": False,
    "timing_builds_instrumented": False,
}
Path("/tmp/rust-conveyor-query-reuse/environment.json").write_text(json.dumps(data, indent=2) + "\n")
