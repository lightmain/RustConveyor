import csv
import gzip
import hashlib
import json
import statistics
import urllib.request
from pathlib import Path

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-long-ring-time")
manifest = json.loads((OUT / "manifest.json").read_text())
PHASES = manifest["coarse_points"]
DETAIL = manifest["detail_points"]

def load(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt") as f:
        raw = list(csv.DictReader(line for line in f if not line.startswith("#")))
    assert raw and all(r.get("K") is not None and r.get("attempt") is not None for r in raw)
    result = []
    for r in raw:
        row = {k: (int(v) if k not in ["case", "success", "error"] else v) for k, v in r.items()}
        if "total_wall_ns" in row:
            for clock in ["wall", "cpu"]:
                suffix = "_" + clock + "_ns"
                row["planner_release" + suffix] = row["planner" + suffix] - sum(
                    row[p + suffix] for p in ["cache", "init", "candidates", "propagate", "fallback", "objects"])
                row["execute_cleanup" + suffix] = row["execute_release" + suffix] - sum(
                    row[p + suffix] for p in ["holds", "planner", "caller", "motion", "transfers",
                                             "producer_scan", "collect_stats", "sync"])
                row["unassigned" + suffix] = row["total" + suffix] - (
                    row["execute_release" + suffix] + row["tx_finalize" + suffix] + row["finish_counts" + suffix])
            row["nonrunning_ns"] = row["total_wall_ns"] - row["total_cpu_ns"]
        result.append(row)
    return result

def describe(values):
    if not values:
        return {"n": 0}
    values = sorted(values)
    def percentile(p):
        pos = (len(values) - 1) * p
        i = int(pos)
        return values[i] + (values[min(i + 1, len(values) - 1)] - values[i]) * (pos - i)
    return {"n": len(values), "mean": statistics.mean(values), "p50": percentile(.5),
            "p90": percentile(.9), "p99": percentile(.99), "max": values[-1], "min": values[0]}

def summarize(rows):
    if not rows:
        return {"n": 0}
    keys = ["frame_total_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns", "stats_ns"]
    if "total_cpu_ns" in rows[0]:
        keys += [p + "_" + c + "_ns" for p in PHASES + ["planner_release", "execute_cleanup", "unassigned"] for c in ["wall", "cpu"]]
        keys += ["nonrunning_ns"]
    over = [r for r in rows if r["frame_total_ns"] > 10_000_000]
    counts = {k: sorted(set(r[k] for r in rows)) for k in [
        "predictions", "seed_predictions", "seeds", "candidate_checks", "candidate_updates", "cache_rebuilds",
        "finalizations", "notifications", "enqueues", "dequeues", "trajectory_bytes", "trajectory_nodes",
        "max_trajectory_intervals", "allocated_nodes", "released_nodes", "undo_entries",
    ]}
    result = {"n": len(rows), "over_10ms": len(over), "distribution": {k: describe([r[k] for r in rows]) for k in keys},
              "counts": counts,
              "work_mean": {k: statistics.mean(r[k] for r in rows) for k in [
                  "K", "visited_nodes", "visited_blocks", "visited_items", "read_nodes", "read_blocks",
                  "read_items", "trajectory_queries", "boundary_queries", "reservations"]}}
    if "total_cpu_ns" in rows[0]:
        result.update({
            "cpu_over_10ms": sum(r["total_cpu_ns"] > 10_000_000 for r in rows),
            "overrun_cpu_under_10ms": sum(r["total_cpu_ns"] < 10_000_000 for r in over),
            "overrun_gap": describe([r["nonrunning_ns"] for r in over]),
            "overrun_cpu": describe([r["total_cpu_ns"] for r in over]),
            "detail_scaled_estimate": {k: describe([r[k + "_sample_ns"] * 16 for r in rows]) for k in DETAIL},
            "detail_samples": {k: sorted(set(r[k + "_samples"] for r in rows)) for k in DETAIL},
        })
    return result

labels = ["original", "original_reverse", "clean1", "coarse1", "detail", "coarse2", "clean2"]
rows = {}
for label in labels:
    path = (ROOT / "docs/reports/dynamic-candidates-2026-11-21" / (
        "long_ring-after.csv.gz" if label == "original" else "long_ring_reverse-after.csv.gz")) if label.startswith("original") else OUT / f"{label}.csv"
    rows[label] = load(path)
    assert len(rows[label]) == 10000

summary = {}
for label, rr in rows.items():
    groups = {
        "all": rr,
        "K0": [r for r in rr if r["K"] == 0],
        "K1_4096": [r for r in rr if 0 < r["K"] <= 4096],
        "K4097plus": [r for r in rr if r["K"] > 4096],
        "maxK": [r for r in rr if r["K"] == 16382],
        "overrun": [r for r in rr if r["frame_total_ns"] > 10_000_000],
        "K0_overrun": [r for r in rr if r["K"] == 0 and r["frame_total_ns"] > 10_000_000],
    }
    summary[label] = {g: summarize(v) for g, v in groups.items()}

base = rows["original"]
identity_keys = [k for k in base[0] if not k.endswith("_ns")]
comparison = {}
for label, rr in rows.items():
    mismatches = []
    for a, b in zip(base, rr):
        for key in identity_keys:
            if a[key] != b[key]:
                mismatches.append({"attempt": a["attempt"], "field": key, "original": a[key], "replay": b[key]})
    comparison[label] = {"compared_frames": len(rr), "compared_fields": len(identity_keys),
                         "mismatch_count": len(mismatches), "examples": mismatches[:20]}
states = {}
for label in labels[2:]:
    data = (OUT / f"{label}.states").read_bytes()
    states[label] = {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}
comparison["states"] = states
comparison["all_states_identical"] = len(set(s["sha256"] for s in states.values())) == 1
assert all(v.get("mismatch_count", 0) == 0 for v in comparison.values() if isinstance(v, dict))
assert comparison["all_states_identical"]

selected = set([0, 15, 463, 6252, 9124, 9367])
for label in ["original", "original_reverse", "coarse1", "coarse2"]:
    selected.update(r["attempt"] for r in sorted(rows[label], key=lambda r: r["frame_total_ns"], reverse=True)[:8])
selected_rows = {label: [r for r in rr if r["attempt"] in selected] for label, rr in rows.items()}
overruns = {label: [r for r in rr if r["frame_total_ns"] > 10_000_000] for label, rr in rows.items()}
same_work = {}
for label in ["coarse1", "coarse2"]:
    rr = rows[label]
    worst = max((r for r in rr if r["K"] == 0 and r["cache_rebuilds"] == 0), key=lambda r: r["total_wall_ns"])
    peers = [r for r in rr if all(r[k] == worst[k] for k in identity_keys
                                 if k not in ["attempt", "frame", "transferred"])]
    same_work[label] = {"worst": worst, "same_counter_peers": summarize(peers)}

result = {"summary": summary, "comparison": comparison, "selected": selected_rows,
          "overruns": overruns, "same_work": same_work}
(OUT / "analysis.json").write_text(json.dumps(result, indent=2))
env = dict(line.split("=", 1) for line in (OUT / "long-ring-time.env").read_text().splitlines() if "=" in line)
for label in ["coarse1", "coarse2"]:
    for hypothesis in ["A", "B", "C"]:
        data = ({"K0": summary[label]["K0"], "highK": summary[label]["K4097plus"]} if hypothesis in ["A", "B"]
                else {"worst_K0": same_work[label], "overrun": summary[label]["overrun"]})
        event = {"sessionId": "long-ring-time", "runId": "pre-fix/" + label, "hypothesisId": hypothesis,
                 "location": "analysis/phase CSV", "msg": "[DEBUG] phase and CPU evidence", "data": data}
        urllib.request.urlopen(urllib.request.Request(env["DEBUG_SERVER_URL"], data=json.dumps(event).encode(),
                               headers={"Content-Type": "application/json"}), timeout=3).read()

# Compact human-readable measurement output; not runtime instrumentation.
for label in labels:
    for group in ["all", "K0", "K4097plus", "maxK"]:
        d = summary[label][group]
        if d["n"]:
            print(label, group, "n", d["n"], "over", d["over_10ms"],
                  "frame_mean/p50/p99/max", [round(d["distribution"]["frame_total_ns"][k]/1e6, 4) for k in ["mean","p50","p99","max"]],
                  "cpu_mean", round(d["distribution"].get("total_cpu_ns", {}).get("mean",0)/1e6,4))
for label in ["coarse1", "coarse2"]:
    for group in ["K0", "maxK"]:
        print("\nBREAKDOWN", label, group)
        d = summary[label][group]["distribution"]
        for p in PHASES + ["planner_release", "execute_cleanup", "unassigned"]:
            print(p, round(d[p+"_wall_ns"]["mean"]/1e6,4), round(d[p+"_cpu_ns"]["mean"]/1e6,4))
    print("OVERRUN", label, summary[label]["overrun"]["overrun_cpu_under_10ms"],
          "/", summary[label]["overrun"]["n"], "CPU>10", summary[label]["all"]["cpu_over_10ms"])
print("COMPARISON", json.dumps(comparison))
