import csv
import json
import sys
from pathlib import Path

sys.path.insert(0, "/tmp/rust-conveyor-long-ring-planning")
from analyze import load, PHASES, ORIGINAL

out = Path("/tmp/rust-conveyor-long-ring-planning")
data = json.loads((out / "analysis.json").read_text())
result = {}
for group in ["all", "original_selected", "all_K0"]:
    control = data["control2"][group]
    cached = data["cached"][group]
    result[group] = {
        "planning": {
            q: {"control_ns": control["times_ns"]["boundary_plan_ns"][q],
                "cached_ns": cached["times_ns"]["boundary_plan_ns"][q],
                "reduction_fraction": 1 - cached["times_ns"]["boundary_plan_ns"][q] / control["times_ns"]["boundary_plan_ns"][q]}
            for q in ["mean", "p50", "p90", "p99", "max"]
        },
        "phase_mean_ns": {
            k: {"control": control["times_ns"][k]["mean"], "cached": cached["times_ns"][k]["mean"],
                "saved": control["times_ns"][k]["mean"] - cached["times_ns"][k]["mean"]}
            for k in PHASES
        },
        "cpu_mean_ns": {label: data[label][group]["times_ns"]["planning_cpu_ns"]["mean"] for label in ["control2", "cached"]},
        "frame_mean_ns": {label: data[label][group]["times_ns"]["frame_total_ns"]["mean"] for label in ["control2", "cached"]},
    }
cached = load(out / "cached.csv")
result["cache_bytes"] = sorted(set(r["debug_view_cache_bytes"] for r in cached))
result["own_overrun_counts"] = {label: data[label]["own_overrun"]["count"] for label in ["control2", "cached"]}
result["own_planning_overrun_counts"] = {label: data[label]["plan_over_10ms"]["count"] for label in ["control2", "cached"]}
(out / "cache-experiment.json").write_text(json.dumps(result, indent=2))
original = load(ORIGINAL)
selected = [r for r in original if r["frame_total_ns"] > 10_000_000]
with (out / "original-selected.csv").open("w") as f:
    writer = csv.DictWriter(f, fieldnames=list(original[0]))
    writer.writeheader()
    writer.writerows(selected)
print(json.dumps(result, indent=2))
