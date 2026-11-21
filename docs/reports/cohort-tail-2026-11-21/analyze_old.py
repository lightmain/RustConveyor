from pathlib import Path
import csv
import gzip
import json
import statistics as st
from collections import defaultdict

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-cohort-tail")
ARCH = ROOT / "docs/reports/query-reuse-2026-11-21"

def load(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt") as f:
        rows = list(csv.DictReader(line for line in f if not line.startswith("#")))
    assert rows and all(all(v is not None for v in r.values()) for r in rows)
    return rows

def pct(values, p):
    s = sorted(values)
    at = (len(s) - 1) * p
    lo = int(at)
    return s[lo] + (s[min(lo + 1, len(s) - 1)] - s[lo]) * (at - lo)

def describe(rows):
    keys = ["wall_ns", "cpu_ns", "boundary_plan_ns", "motion_ns",
            "boundary_commit_ns", "stats_ns", "K", "I", "trajectory_queries",
            "read_nodes", "allocated_nodes", "released_nodes"]
    return {"n": len(rows), **{k: st.mean(r[k] for r in rows) for k in keys},
            "p99_ns": pct([r["wall_ns"] for r in rows], .99),
            "max_ns": max(r["wall_ns"] for r in rows),
            "over10": sum(r["wall_ns"] > 10e6 for r in rows)}

rows = []
for repeat in [1, 2]:
    metrics = load(ARCH / f"time-cohort-r{repeat}-after.csv.gz")
    clocks = load(ARCH / f"time-cohort-r{repeat}-after.csv.clocks.gz")
    assert len(metrics) == len(clocks) == 1000
    for r, c in zip(metrics, clocks):
        r.update(c)
        r = {k: int(v) if v.isdecimal() else v for k, v in r.items()}
        r["run"] = repeat
        r["delta_produced"] = 0
        rows.append(r)
groups = defaultdict(list)
for run in [1, 2]:
    prev = dict(produced=0, consumed=0, transferred=0)
    for r in [r for r in rows if r["run"] == run]:
        for k in prev:
            r["delta_" + k] = r[k] - prev[k]
            prev[k] = r[k]
        key = (r["K"], r["delta_produced"], r["delta_consumed"], r["delta_transferred"])
        groups[key].append(r)
result = {
    "all": describe(rows),
    "tail": describe([r for r in rows if r["wall_ns"] > 10e6]),
    "steady_quiet": describe([r for r in rows if r["attempt"] >= 121 and r["K"] == 0]),
    "groups": {str(k): describe(v) for k, v in sorted(groups.items())},
    "top20": sorted(rows, key=lambda r: r["wall_ns"], reverse=True)[:20],
    "slow_attempts": {str(run): [r["attempt"] for r in rows
                               if r["run"] == run and r["wall_ns"] > 10e6] for run in [1, 2]},
}
(OUT / "old-analysis.json").write_text(json.dumps(result, indent=2))
print(json.dumps({k: v for k, v in result.items() if k != "top20"}, indent=2))
for r in result["top20"]:
    print({k: r[k] for k in ["run", "attempt", "K", "delta_produced", "delta_consumed",
           "delta_transferred", "wall_ns", "cpu_ns", "boundary_plan_ns", "motion_ns",
           "boundary_commit_ns", "stats_ns", "trajectory_queries", "read_nodes"]})
