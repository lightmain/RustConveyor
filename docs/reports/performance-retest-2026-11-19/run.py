"""Run the unchanged release CLI serially; preserve raw data outside the repo."""
import argparse
import datetime
import hashlib
import json
import platform
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def sha(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        while block := f.read(1024 * 1024):
            h.update(block)
    return h.hexdigest()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("output", type=Path)
    p.add_argument("--suites", nargs="+", default=[
        "scaling", "edits", "mixed", "junction", "rollback",
        "diagnostics", "rings", "topology", "grid"])
    p.add_argument("--ring-binary", type=Path)
    p.add_argument("--retry-failed", action="store_true")
    args = p.parse_args()
    assert args.output.is_dir()
    manifest_path = args.output / "runs.json"
    manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {
        "revision": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "date": datetime.datetime.now().astimezone().isoformat(),
        "environment": {
            "platform": platform.platform(),
            **{k: subprocess.check_output(v, text=True).strip() for k, v in {
                "hardware": ["sysctl", "-n", "hw.model"],
                "cpu": ["sysctl", "-n", "machdep.cpu.brand_string"],
                "logical_cpu": ["sysctl", "-n", "hw.logicalcpu"],
                "memory_bytes": ["sysctl", "-n", "hw.memsize"],
                "os": ["sw_vers"],
                "rustc": ["rustc", "-Vv"],
                "cargo": ["cargo", "-V"],
            }.items()},
        },
        "binaries": {n: sha(ROOT / "target/release" / n)
                     for n in ("rust_conveyor", "grid_bench", "librust_conveyor.rlib")},
        "sources": {str(f.relative_to(ROOT)): sha(f)
                    for f in sorted((ROOT / "src").rglob("*.rs"))},
        "runs": [],
    }
    for suite in args.suites:
        prior = next((r for r in manifest["runs"] if r["suite"] == suite), None)
        if prior and prior["exit_code"] != 0 and args.retry_failed:
            prior["suite"] = suite + "-original-fixture"
            for field in ("csv", "log"):
                path = Path(prior[field])
                archived = path.with_name(path.stem + "-failed" + path.suffix)
                assert not archived.exists()
                path.rename(archived)
                prior[field] = str(archived)
            manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
        assert not any(r["suite"] == suite for r in manifest["runs"]), suite
        output = args.output / f"alpha11-{suite}.csv"
        assert not output.exists(), output
        if suite == "rings" and args.ring_binary:
            assert args.ring_binary.is_file()
            command = [str(args.ring_binary), str(output)]
            manifest["rings_fixture"] = {
                "binary": str(args.ring_binary), "binary_sha256": sha(args.ring_binary),
                "source_sha256": sha(Path(__file__).parent / "rings_fixture.rs"),
                "reason": "Junction at=0 now creates one object; old fixture supplied two keys.",
                "production_core_changed": False,
            }
        elif suite == "grid":
            command = [str(ROOT / "target/release/grid_bench"), str(output), "256"]
        else:
            name = {"rings": "alpha11", "topology": "alpha11-edits"}.get(suite, suite)
            command = [str(ROOT / "target/release/rust_conveyor"), "bench", "--suite", name]
            if suite == "diagnostics":
                command += ["--operations", "10000"]
            elif suite in ("edits", "topology"):
                command += ["--operations", "10000", "--followup-frames", "120", "--repeats", "5"]
            else:
                command += ["--frames", "100000" if suite == "mixed" else "10000", "--repeats", "5"]
            command += ["--csv", str(output)]
        log = args.output / f"{suite}-runtime.log"
        begin = datetime.datetime.now().astimezone().isoformat()
        print(f"BEGIN {suite} {begin}", flush=True)
        start = time.monotonic()
        with log.open("w") as stream:
            result = subprocess.run(["/usr/bin/time", "-l", *command], cwd=ROOT,
                                    stdout=stream, stderr=subprocess.STDOUT)
        record = dict(suite=suite, command=command, started=begin,
                      elapsed_seconds=time.monotonic() - start, exit_code=result.returncode,
                      csv=str(output), log=str(log), csv_bytes=output.stat().st_size)
        # Hashing and statistical analysis happen after all timing runs.
        manifest["runs"].append(record)
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"END {suite} rc={result.returncode} seconds={record['elapsed_seconds']:.3f}", flush=True)
        assert result.returncode == 0, record


if __name__ == "__main__":
    main()
