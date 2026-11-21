from pathlib import Path
import csv
import hashlib
import itertools
import json
import math
import re
import statistics
import sys

OUT = Path("/tmp/rust-conveyor-query-reuse")
verify_states = "--timings-only" not in sys.argv
TIME = ["boundary_plan_ns", "motion_ns", "boundary_commit_ns", "stats_ns", "frame_total_ns"]


def rows(path):
    with path.open() as f:
        return list(csv.DictReader(line for line in f if not line.startswith("#")))


def stats(a):
    a = sorted(a)
    assert a
    def q(p):
        index = (len(a) - 1) * p
        low = math.floor(index)
        high = math.ceil(index)
        return (a[low] + (a[high] - a[low]) * (index - low)) / 1e6
    return dict(n=len(a), mean_ms=statistics.mean(a)/1e6, p50_ms=q(.5), p99_ms=q(.99),
                max_ms=a[-1]/1e6, over_10ms=sum(v > 10_000_000 for v in a))


def summary(files):
    groups = {g: {c: [] for c in TIME + ["wall_ns", "cpu_ns"]} for g in ["all", "K0", "highK"]}
    memory = []
    for path in files:
        data = rows(path)
        clocks = rows(Path(str(path) + ".clocks"))
        assert len(data) == len(clocks)
        for r, t in zip(data, clocks):
            assert r["success"] == "true" and r["error"] == "None"
            for g in ["all"] + (["K0"] if r["K"] == "0" else []) + (["highK"] if int(r["K"]) > 4096 else []):
                for c in TIME:
                    groups[g][c].append(int(r[c]))
                for c in ["wall_ns", "cpu_ns"]:
                    groups[g][c].append(int(t[c]))
        text = path.with_suffix(".log").read_text()
        match = re.search(r"(\d+)\s+maximum resident set size", text)
        memory.append(int(match.group(1)) if match else None)
    return dict(timing={g: {c: stats(a) for c, a in d.items()} for g, d in groups.items() if d["wall_ns"]},
                peak_rss_bytes=memory)


results = {}
checks = {}
for path in sorted(OUT.glob("time-*-before.csv")):
    after = path.with_name(path.name.replace("-before.", "-after."))
    before_rows = rows(path)
    after_rows = rows(after)
    timing = [c for c in before_rows[0] if c.endswith("_ns")]
    excluded = set(timing + ["scratch_bytes", "cache_bytes"])
    semantic = [c for c in before_rows[0] if c not in excluded]
    assert len(before_rows) == len(after_rows)
    for i, (a, b) in enumerate(zip(before_rows, after_rows)):
        for c in semantic:
            assert a[c] == b[c], (path.name, i, c, a[c], b[c])
    name = path.name.removeprefix("time-").removesuffix("-before.csv")
    results[name] = {
        "semantic_columns": semantic,
        "semantic_differences": 0,
        "before": summary([path]),
        "after": summary([after]),
        "memory_fields": {v: {c: int(r[c]) for c in ["scratch_bytes", "cache_bytes"]}
                          for v, r in [("before", before_rows[-1]), ("after", after_rows[-1])]},
    }

for path in (sorted(OUT.glob("check-*-final-before.csv")) if verify_states else []):
    after = path.with_name(path.name.replace("-before.", "-after."))
    assert path.read_bytes() == after.read_bytes(), path.name
    checks[path.name.removesuffix("-before.csv")] = dict(
        every_frame_match=True, frames=sum(1 for _ in path.open()) - 1,
        sha256=hashlib.sha256(path.read_bytes()).hexdigest())
for path in (sorted(OUT.glob("failure-*-repaired-before.csv")) if verify_states else []):
    after = path.with_name(path.name.replace("-before.", "-after."))
    assert path.read_bytes() == after.read_bytes(), path.name
    checks[path.name.removesuffix("-before.csv")] = dict(
        exact_match=True, faults=sum(1 for _ in path.open()),
        sha256=hashlib.sha256(path.read_bytes()).hexdigest())

counts = {}
for path in sorted(OUT.glob("count-*-before.csv")):
    name = path.name.removeprefix("count-").removesuffix("-before.csv")
    counts[name] = {}
    for label in ["before", "after"]:
        p = OUT / f"count-{name}-{label}.csv"
        parsed = [list(map(int, re.search(r"\[(.+)\]", line).group(1).split(",")))
                  for line in p.read_text().splitlines()[1:]]
        assert len(parsed) == 1000
        counts[name][label] = {
            group: {c: statistics.mean(row[i] for row in data) for i, c in enumerate(
                ["segment_view", "planner_id_to_slot", "changed_id_to_slot", "object"])}
            for group, data in [("first_frame", parsed[:1]), ("later_frames", parsed[1:])]
        }

aggregates = {}
for name in ["long_ring", "centerline_long_ring", "centerline_merges", "cohort", "segments_stable", "segments_empty"]:
    matching = sorted(OUT.glob(f"time-{name}-r*-before.csv"))
    if matching:
        aggregates[name] = {label: summary(
            [p.with_name(p.name.replace("-before.", f"-{label}.")) for p in matching])
            for label in ["before", "after"]}

output = dict(runs=results, aggregate=aggregates, verification=checks, query_counts=counts)
(OUT / ("analysis.json" if verify_states else "analysis-timing.json")).write_text(json.dumps(output, indent=2) + "\n")
for name, r in results.items():
    a = r["before"]["timing"]["all"]
    b = r["after"]["timing"]["all"]
    print(name, "wall", round(a["wall_ns"]["mean_ms"], 5), round(b["wall_ns"]["mean_ms"], 5),
          "plan", round(a["boundary_plan_ns"]["mean_ms"], 5), round(b["boundary_plan_ns"]["mean_ms"], 5),
          "cpu", round(a["cpu_ns"]["mean_ms"], 5), round(b["cpu_ns"]["mean_ms"], 5),
          "p99", round(a["wall_ns"]["p99_ms"], 5), round(b["wall_ns"]["p99_ms"], 5))
print("VERIFIED", checks)
print("COUNTS", counts)
