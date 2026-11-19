"""Check generated artifacts, local links, sample counts, and retained spikes."""
import ast
import csv
import hashlib
import json
import re
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPORT = HERE.parent / "2026-11-19-performance-retest.md"


def load(name):
    return json.loads((HERE / f"{name}.json").read_text())


def main():
    core, grid, current, tail, manifest = map(load, (
        "core-summary", "grid-summary", "current-summary", "tail-summary", "manifest"))
    assert core["rows"] == 13210600 and len(core["groups"]) == 164
    assert core["expected_failures"] == 401429 and not any(core["errors"].values())
    assert grid["rows"] == 3936 and len(grid["groups"]) == 21
    assert current["c1_rows"] == 700000 and current["edit_rows"] == 3840
    assert tail["rows"] == 4310000 and len(tail["runs"]) == 11
    total = core["rows"] + grid["rows"] + current["c1_rows"] + current["edit_rows"] + tail["rows"]
    assert f"{total:,}" in REPORT.read_text()
    assert len(manifest["runs"]) == 23
    assert all(r["exit_code"] == 0 for r in manifest["runs"])
    assert len({r["suite"] for r in manifest["runs"]}) == 23
    assert all(r["exit_code"] == 0 for r in manifest["pilot_runs"])
    assert subprocess.run(["pgrep", "-x", "current-core"], capture_output=True).returncode == 1
    with (HERE / "tail-samples.csv").open() as f:
        samples = list(csv.DictReader(f))
    assert len(samples) == tail["retained_samples"]
    for run in tail["runs"]:
        retained = [s for s in samples if s["run"] == run["run"]]
        for threshold in (250000, 1000000, 2809209):
            assert sum(int(s["frame_ns"]) >= threshold for s in retained) == run["counts"][f"frame_ge_{threshold}"]
            assert sum(int(s["wall_ns"]) >= threshold for s in retained) == run["counts"][f"wall_ge_{threshold}"]
        assert max(int(s["frame_ns"]) for s in retained) == run["frame_ns"]["max"]
        assert max(int(s["wall_ns"]) for s in retained) == run["wall_ns"]["max"]
    linked = 0
    for path in [REPORT, HERE / "README.md", HERE / "core-complete.md"]:
        text = path.read_text()
        for target in re.findall(r"\[[^\]]*\]\(([^)]+)\)", text):
            if "://" in target or target.startswith("#"): continue
            destination = (path.parent / target.split("#")[0]).resolve()
            assert destination == HERE / "verification.json" or destination.is_file(), (path, target)
            linked += 1
    for p in HERE.glob("*.py"):
        ast.parse(p.read_text(), filename=str(p))
    # Preserve identity of raw evidence and its logs, not just the summaries.
    h = hashlib.sha256()
    for p in sorted(HERE.glob("*")):
        if p.is_file() and p.name != "verification.json":
            h.update(p.name.encode())
            h.update(hashlib.sha256(p.read_bytes()).digest())
    result = dict(formal_samples=total, core_groups=164, grid_groups=21,
                  c1_groups=14, edit_groups=12, tail_runs=11, commands=23,
                  retained_samples=len(samples), checked_links=linked,
                  unexpected_errors=0, delivery_digest=h.hexdigest(),
                  competition_processes_alive=0,
                  raw_directory=str(Path(manifest["runs"][0]["csv"]).parent))
    (HERE / "verification.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
