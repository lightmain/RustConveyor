import csv
import hashlib
import json
import pathlib
import statistics
from collections import defaultdict

tmp = pathlib.Path(__file__).parent
root = pathlib.Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
out = root / "docs/reports/performance-causes-2026-11-20"
out.mkdir(exist_ok=True)
runs = json.loads((tmp / "cpu-runs.json").read_text())
assert len(runs) == 61 and all(r["returncode"] == 0 for r in runs)
fields = ["outer_ns", "cpu_ns", "frame_ns", "plan_ns", "motion_ns", "commit_ns", "stats_ns",
          "outside_frame_ns", "wall_minus_cpu_ns", "K", "queries", "read_nodes",
          "visited_nodes", "visited_items", "undo_entries"]
work = ["K", "predictions", "seed_predictions", "queries", "visited_nodes",
        "visited_items", "undo_entries", "repairs", "items", "objects"]
groups = defaultdict(list)
frames = {}
combined = []
def dist(values):
    a = sorted(values)
    return {k: a[(len(a)-1)*p//100] for k, p in
            [("p50", 50), ("p95", 95), ("p99", 99), ("max", 100)]}
def describe(rows):
    return {
        "samples": len(rows),
        "over10_wall": sum(r["outer_ns"] > 10_000_000 for r in rows),
        "over10_frame": sum(r["frame_ns"] > 10_000_000 for r in rows),
        "over10_cpu": sum(r["cpu_ns"] > 10_000_000 for r in rows),
        "over10_wall_and_cpu": sum(r["outer_ns"] > 10_000_000 and r["cpu_ns"] > 10_000_000 for r in rows),
        "frames_with_involuntary_switch": sum(r["nivcsw"] > 0 for r in rows),
        "frames_with_voluntary_switch": sum(r["nvcsw"] > 0 for r in rows),
        "frames_with_minor_fault": sum(r["minflt"] > 0 for r in rows),
        "major_faults": sum(r["majflt"] for r in rows),
        "distributions": {f: dist([r[f] for r in rows]) for f in fields},
        "means": {f: statistics.mean(r[f] for r in rows) for f in fields},
        "cpu_wall_aggregate_ratio": sum(r["cpu_ns"] for r in rows) / sum(r["outer_ns"] for r in rows),
        "peak_wall": max(rows, key=lambda r: r["outer_ns"]),
    }
for run in runs:
    with (tmp / run["csv"]).open() as f:
        rows = [{k: int(v) for k, v in r.items()} for r in csv.DictReader(f)]
    assert len(rows) == run["frames"]
    assert "VALIDATED" in (tmp / run["log"]).read_text()
    for r in rows:
        # The first capture labelled transferred_delta as K. These scenarios have
        # no producers/consumers, so K=pushes+pops=2*transferred_delta. A separate
        # replay checks this identity and the complete per-attempt work signature.
        if "K_work" in r:
            r["K"] = r.pop("K_work")
        else:
            r["transfers_delta"] = r.pop("K")
            r["K"] = 2 * r["transfers_delta"]
        r["cpu_ns"] = r["user_ns"] + r["sys_ns"]
        r["outside_frame_ns"] = r["outer_ns"] - r["frame_ns"]
        r["wall_minus_cpu_ns"] = r["outer_ns"] - r["cpu_ns"]
        combined.append(dict(version=run["version"], case=run["case"],
                             repeat=run["repeat"], **r))
    key = (run["version"], run["case"], run["repeat"])
    frames[key] = rows
    groups[(run["version"], run["case"], str(run["repeat"]))] = rows
    if run["repeat"] != "deep":
        groups[(run["version"], run["case"], "pooled")].extend(rows)
comparisons = []
for case in ("ring", "chain", "empty_ring", "stable", "empty"):
    for repeat in range(2):
        current = frames[("current", case, repeat)]
        for version in ("baseline", "nosummary", "noheight", "nosync", "all"):
            other = frames[(version, case, repeat)]
            assert len(current) == len(other)
            assert all(all(a[f] == b[f] for f in work) for a, b in zip(current, other))
            differences = [a["read_nodes"] - b["read_nodes"] for a, b in zip(current, other)]
            comparisons.append(dict(
                case=case, repeat=repeat, version=version, samples=len(current),
                checked_equal_fields=work, read_node_differences=sorted(set(differences)),
                no_transfer_cpu_mean_saving_ns=statistics.mean(
                    a["cpu_ns"] - b["cpu_ns"] for a, b in zip(current, other) if a["K"] == 0),
                no_transfer_wall_mean_saving_ns=statistics.mean(
                    a["outer_ns"] - b["outer_ns"] for a, b in zip(current, other) if a["K"] == 0),
                all_frames_cpu_mean_saving_ns=statistics.mean(
                    a["cpu_ns"] - b["cpu_ns"] for a, b in zip(current, other)),
            ))
result = dict(
    method="single-process serial RUSAGE_SELF user+sys deltas; no output or validation during sampling; 32 warmup on independent instance then fresh measured instance; original capture's K column was transfer delta, now preserved as transfers_delta and K=2*delta derived and checked by work-counter replay",
    quantile_method="sorted[(n-1)*percent//100]",
    runs=len(runs), total_frames=len(combined),
    groups=[dict(version=v, case=c, repeat=r, all_frames=describe(rows),
                 classes={name: describe(selected) for name, selected in
                          [("no_transfer", [x for x in rows if x["K"] == 0]),
                           ("transfer_burst", [x for x in rows if x["K"] > 0])]
                          if selected})
            for (v, c, r), rows in groups.items()],
    comparisons=comparisons,
    deep_ring_neighbors=[r for r in frames[("current", "ring", "deep")]
                         if 3114 <= r["attempt"] <= 3124],
)
(out / "cpu-summary.json").write_text(json.dumps(result, indent=2) + "\n")
with (out / "cpu-frames.csv").open("w") as f:
    writer = csv.DictWriter(f, fieldnames=list(combined[0]))
    writer.writeheader()
    writer.writerows(combined)
for name in ("raw-analysis.json", "cpu-runs.json", "cpu-sources.json"):
    (out / name).write_bytes((tmp / name).read_bytes())
# Retain the exact first-capture source separately from the corrected metric header.
if not (out / "cpu_probe_capture.rs").exists() and (out / "cpu_probe.rs").exists():
    (out / "cpu_probe_capture.rs").write_bytes((out / "cpu_probe.rs").read_bytes())
# Include the probe recipe, not the full temporary core copies.
for name in ("cpu_probe.rs", "prepare_variants.py", "run_probes.py", "summarize_probes.py", "check_k.py"):
    (out / name).write_bytes((tmp / name).read_bytes())
logs = out / "logs"
logs.mkdir(exist_ok=True)
for run in runs:
    (logs / run["log"]).write_bytes((tmp / run["log"]).read_bytes())
for path in tmp.glob("*build.log"):
    (logs / path.name).write_bytes(path.read_bytes())
for name in ("prepare.log", "probes.log", "counter-check.log"):
    (logs / name).write_bytes((tmp / name).read_bytes())
for g in result["groups"]:
    if g["repeat"] in ("pooled", "deep"):
        d = g["classes"]["no_transfer"]
        print(g["version"], g["case"], g["repeat"], "no_transfer_wall_ms",
              round(d["means"]["outer_ns"]/1e6, 6), "cpu_ms",
              round(d["means"]["cpu_ns"]/1e6, 6), "p50_wall_ms",
              round(d["distributions"]["outer_ns"]["p50"]/1e6, 6), "all_over10_wall_cpu",
              g["all_frames"]["over10_wall"], g["all_frames"]["over10_cpu"], flush=True)
print("comparisons", json.dumps(comparisons, indent=2))
print("deep neighbors", json.dumps(result["deep_ring_neighbors"], indent=2))
