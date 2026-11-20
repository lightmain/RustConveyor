from pathlib import Path
import array
import csv
from collections import Counter
import gzip
import hashlib
import itertools
import json
import math
import re
import shutil
import sys

base = Path("/tmp/rust-conveyor-query-opt-20261121")
root = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
output = root / "docs/reports/trajectory-query-2026-11-21"
stages = ["boundary_plan_ns", "motion_ns", "boundary_commit_ns", "frame_total_ns"]
changed = ["trajectory_queries", "read_nodes", "read_blocks", "read_items"]
limit = 10_000_000

def rows(path):
    with path.open() as f:
        yield from csv.DictReader(line for line in f if not line.startswith("#"))

def stats(values):
    if not values:
        return {"n": 0}
    values = sorted(values)
    def quantile(q):
        at = (len(values) - 1) * q
        lo = int(at)
        hi = math.ceil(at)
        return (values[lo] + (values[hi] - values[lo]) * (at - lo)) / 1e6
    return {
        "n": len(values), "mean_ms": sum(values) / len(values) / 1e6,
        **{f"p{int(q*100)}_ms": quantile(q) for q in [.5, .9, .95, .99]},
        "max_ms": values[-1] / 1e6,
        "over_10ms": sum(v > limit for v in values),
    }

def analyze(scene, archive=False):
    samples = {v: {s: array.array("Q") for s in stages} for v in ["before", "after"]}
    k_zero = {v: {s: array.array("Q") for s in stages} for v in samples}
    overruns = {v: {s: array.array("Q") for s in stages} for v in samples}
    delta = {c: {"before_total": 0, "after_total": 0, "different_rows": 0} for c in changed}
    query_k_zero = {v: set() for v in samples}
    query_k_zero_counts = {v: Counter() for v in samples}
    over_details = {v: {"dominant_stage": Counter(), "K": Counter(), "planning_ms": Counter()} for v in samples}
    violations = []
    headers = None
    out_writer = None
    if archive:
        output.mkdir(parents=True, exist_ok=True)
        file = (output / f"{scene}-overruns.csv").open("w")
    for count, pair in enumerate(itertools.zip_longest(
            rows(base / f"{scene}-before.csv"), rows(base / f"{scene}-after.csv")), 1):
        old, new = pair
        assert old is not None and new is not None, f"Different row count: {scene}"
        if headers is None:
            headers = list(old)
            assert headers == list(new)
            semantic = [c for c in headers if not c.endswith("_ns") and c not in changed]
            if archive:
                out_writer = csv.DictWriter(file, fieldnames=["variant", *headers])
                out_writer.writeheader()
        for c in semantic:
            if old[c] != new[c] and len(violations) < 20:
                violations.append({"attempt": old["attempt"], "column": c,
                                   "before": old[c], "after": new[c]})
        for c in changed:
            delta[c]["before_total"] += int(old[c])
            delta[c]["after_total"] += int(new[c])
            delta[c]["different_rows"] += old[c] != new[c]
        for variant, row in zip(samples, pair):
            over = int(row["frame_total_ns"]) > limit
            if over:
                details = over_details[variant]
                details["dominant_stage"][max(
                    ["edit_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns", "stats_ns", "rollback_ns"],
                    key=lambda s: int(row[s]))] += 1
                k = int(row["K"])
                details["K"]["0" if k == 0 else "1–2" if k <= 2 else "3–255" if k <= 255 else "256–4096" if k <= 4096 else ">4096"] += 1
                p = int(row["boundary_plan_ns"]) / 1e6
                bucket = "<5" if p < 5 else "5–6" if p < 6 else "6–7" if p < 7 else "7–8" if p < 8 else "8–10" if p <= 10 else ">10"
                details["planning_ms"][bucket] += 1
            if over and archive:
                out_writer.writerow({"variant": variant, **row})
            for s in stages:
                val = int(row[s])
                samples[variant][s].append(val)
                if row["K"] == "0":
                    k_zero[variant][s].append(val)
                if over:
                    overruns[variant][s].append(val)
            if row["K"] == "0":
                query_k_zero[variant].add(int(row["trajectory_queries"]))
                query_k_zero_counts[variant][int(row["trajectory_queries"])] += 1
    if archive:
        file.close()
    assert not violations, violations
    result = {
        "rows_per_variant": count, "unchanged_columns_compared": semantic,
        "semantic_differences": violations,
        "work": delta,
        "K0_trajectory_query_values": {v: sorted(q) for v, q in query_k_zero.items()},
        "K0_trajectory_query_counts": query_k_zero_counts,
        "overrun_details": over_details,
        "all": {v: {s: stats(a) for s, a in data.items()} for v, data in samples.items()},
        "K0": {v: {s: stats(a) for s, a in data.items()} for v, data in k_zero.items()},
        "own_over_10ms_frames": {
            v: {s: stats(a) for s, a in data.items()} for v, data in overruns.items()
        },
    }
    if archive:
        for v in samples:
            name = f"{scene}-{v}.csv"
            with (base / name).open("rb") as source, gzip.open(output / f"{name}.gz", "wb", compresslevel=6) as dest:
                shutil.copyfileobj(source, dest)
            shutil.copy2(base / f"{scene}-{v}.log", output)
    return result

scenes = sys.argv[1:] or ["long_ring", "segments_stable", "segments_empty", "empty_ring", "long_chain", "topology", "cohort", "long_ring_reverse"]
archive = "--archive" in scenes
scenes = [s for s in scenes if s != "--archive"]
results = {s: analyze(s, archive) for s in scenes}
if archive:
    (output / "summary.json").write_text(json.dumps(results, indent=2) + "\n")
    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()
    old_sources = json.loads((base / "baseline-sources.json").read_text())
    new_sources = {p: sha(root / p) for p in old_sources}
    modified = [p for p in old_sources if old_sources[p] != new_sources[p]]
    assert set(modified) == {"src/trajectory.rs", "src/segment.rs", "src/motion_plan.rs"}, modified
    manifest = {
        "source_before": old_sources, "source_after": new_sources, "modified_sources": modified,
        "binaries": {n: sha(base / n) for n in ["before", "after", "check-before", "check-after"]},
        "raw_csv": {p.name: sha(p) for p in base.glob("*.csv")},
        "differential": {p.name: sha(p) for p in base.glob("differential-*.bin")},
        "checks": {p.name: sha(p) for p in base.glob("check-*.states")},
    }
    (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    for name in ["make-differential.py", "run-pairs.py", "analyze.py", "differential.log",
                 "tests-final.log", "clippy-final.log", "fmt-final.log", "build-before.log",
                 "build-after.log", "environment.json", "run-checks.py", "report.py",
                 "pairs-long-ring.log", "pairs-other.log", "checks.log"]:
        shutil.copy2(base / name, output)
    for path in base.glob("check-*.states"):
        with path.open("rb") as source, gzip.open(output / f"{path.name}.gz", "wb") as dest:
            shutil.copyfileobj(source, dest)
for scene, r in results.items():
    print(scene, "rows", r["rows_per_variant"])
    for stage in stages:
        old = r["all"]["before"][stage]
        new = r["all"]["after"][stage]
        print(stage, json.dumps({"before": old, "after": new,
              "mean_change_pct": (new["mean_ms"] / old["mean_ms"] - 1) * 100}))
    print("queries K0:", r["K0_trajectory_query_values"])
    print("work:", json.dumps(r["work"]))
