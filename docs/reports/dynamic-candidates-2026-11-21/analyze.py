from pathlib import Path
from collections import Counter
import array
import csv
import gzip
import hashlib
import itertools
import json
import math
import re
import shutil
import sys

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
BASE = Path("/tmp/rust-conveyor-dynamic-no-recovery-20261121")
OUT = ROOT / "docs/reports/dynamic-candidates-2026-11-21"
STAGES = ["edit_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns",
          "stats_ns", "frame_total_ns", "loop_total_ns"]
SEMANTIC = ["case", "repeat", "attempt", "success", "error", "frame", "B", "I", "M",
            "J", "Q", "K", "produced", "consumed", "transferred", "height",
            "numerical_repairs", "before_B", "before_I", "before_M", "before_J", "before_Q",
            "reservations"]
WORK = ["predictions", "seed_predictions", "seeds", "read_nodes", "visited_nodes",
        "undo_entries", "trajectory_queries", "trajectory_bytes", "scratch_bytes",
        "cache_rebuilds", "candidate_checks", "candidate_updates", "cache_bytes"]

def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

def rows(path):
    with path.open() as f:
        yield from csv.DictReader(line for line in f if not line.startswith("#"))

def stats(values):
    if not values:
        return {"n": 0}
    a = sorted(values)
    def q(p):
        at = (len(a) - 1) * p
        lo, hi = int(at), math.ceil(at)
        return (a[lo] + (a[hi] - a[lo]) * (at - lo)) / 1e6
    return {"n": len(a), "mean_ms": sum(a) / len(a) / 1e6,
            **{f"p{int(p*100)}_ms": q(p) for p in [.5, .95, .99]},
            "max_ms": a[-1] / 1e6, "over_10ms": sum(v > 10_000_000 for v in a)}

def archive(p):
    if p.suffix in [".csv", ".states"]:
        dest = OUT / (p.name + ".gz")
        with p.open("rb") as f, gzip.open(dest, "wb") as g:
            shutil.copyfileobj(f, g)
    else:
        shutil.copy2(p, OUT / p.name)

def analyze(scene):
    groups = ["all", "first120", "later", "edit", "followup", "K0"]
    samples = {v: {g: {s: array.array("Q") for s in STAGES} for g in groups}
               for v in ["before", "after"]}
    work = {v: {c: {"total": 0, "max": 0} for c in WORK} for v in samples}
    distributions = {v: {c: Counter() for c in ["seed_predictions", "cache_rebuilds",
                                             "candidate_checks", "candidate_updates"]}
                     for v in samples}
    errors = Counter()
    dominant = {v: Counter() for v in samples}
    violations = []
    n = 0
    for n, pair in enumerate(itertools.zip_longest(
            rows(BASE / f"{scene}-before.csv"), rows(BASE / f"{scene}-after.csv")), 1):
        old, new = pair
        assert old is not None and new is not None, scene
        for c in SEMANTIC:
            if old[c] != new[c] and len(violations) < 20:
                violations.append({"row": n, "column": c, "old": old[c], "new": new[c]})
        for v, r in zip(samples, pair):
            if r["success"] != "true" or r["error"] != "None":
                errors[v] += 1
            groups_now = ["all", "first120" if n <= 120 else "later"]
            if r["case"] == "alpha11_topology":
                groups_now.append("edit")
            elif r["case"] == "alpha11_topology_followup":
                groups_now.append("followup")
            if r["K"] == "0":
                groups_now.append("K0")
            for g in groups_now:
                for s in STAGES:
                    samples[v][g][s].append(int(r[s]))
            for c in WORK:
                value = int(r.get(c, 0))
                work[v][c]["total"] += value
                work[v][c]["max"] = max(value, work[v][c]["max"])
            for c in distributions[v]:
                distributions[v][c][int(r.get(c, 0))] += 1
            if int(r["frame_total_ns"]) > 10_000_000:
                dominant[v][max(STAGES[:5], key=lambda s: int(r[s]))] += 1
    assert not violations, (scene, violations)
    assert not errors, (scene, errors)
    memory = {}
    for v in samples:
        for c in WORK:
            work[v][c]["mean"] = work[v][c]["total"] / n
        log = (BASE / f"{scene}-{v}.log").read_text()
        rss = re.search(r"(\d+)\s+maximum resident set size", log)
        memory[v] = {"peak_rss_bytes": int(rss.group(1)) if rss else None}
        archive(BASE / f"{scene}-{v}.csv")
        archive(BASE / f"{scene}-{v}.log")
    return {"rows_per_variant": n, "semantic_columns": SEMANTIC, "semantic_differences": violations,
            "errors": dict(errors), "work": work, "distributions": distributions,
            "overrun_dominant_stage": dominant, "memory": memory,
            "timing": {v: {g: {s: stats(a) for s, a in d.items()} for g, d in gr.items()}
                       for v, gr in samples.items()}}

scenes = sys.argv[1:] or ["long_ring", "long_ring_reverse", "segments_stable", "segments_empty",
                        "empty_ring", "long_chain", "topology", "cohort",
                        "candidate_changes", "zero_speed", "multi_gaps"]
summary = {s: analyze(s) for s in scenes}
(OUT / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
checks = {}
for p in BASE.glob("check-*-before.states"):
    other = p.with_name(p.name.replace("-before.", "-after."))
    assert sha(p) == sha(other), f"state mismatch: {p.name}"
    checks[p.name.removeprefix("check-").removesuffix("-before.states")] = {
        "bytes": p.stat().st_size, "sha256": sha(p), "exact_match": True}
    archive(p)
    archive(other)
(OUT / "verification.json").write_text(json.dumps({
    "paired_timing_rows": sum(r["rows_per_variant"] for r in summary.values()),
    "semantic_differences": 0, "unexpected_errors": 0, "checkpoints": checks,
}, indent=2) + "\n")
old = json.loads((BASE / "baseline-sources.json").read_text())
new = {p: sha(ROOT / p) for p in old}
new["src/planning_cache.rs"] = sha(ROOT / "src/planning_cache.rs")
new["examples/support/dynamic_fixture.rs"] = sha(ROOT / "examples/support/dynamic_fixture.rs")
manifest = {"source_before": old, "source_after": new,
            "compiled_baseline_sources": {
                **{p: sha(BASE / "baseline" / p) for p in old},
                "examples/support/dynamic_fixture.rs": sha(BASE / "baseline/examples/support/dynamic_fixture.rs"),
            },
            "identical_driver_sources": {
                p: sha(ROOT / p) for p in ["examples/trajectory_leaf_retest.rs",
                                          "examples/trajectory_direct_check.rs",
                                          "examples/support/dynamic_fixture.rs"]
            },
            "binaries": {p: sha(BASE / p) for p in ["before", "after", "check-before", "check-after",
                                                  "historical-before", "historical-check-before"]},
            "timing_driver": "Both rebuilt from identical current example drivers; baseline core unchanged.",
            "raw_data_sha256": {p.name: sha(p) for p in BASE.glob("*.csv")},
            "state_sha256": {p.name: sha(p) for p in BASE.glob("*.states")}}
(OUT / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
for p in BASE.glob("*.log"):
    archive(p)
for p in BASE.glob("runs-*.json"):
    archive(p)
archive(BASE / "environment.json")
for path in old:
    if old[path] != new[path]:
        for v, source in [("before", BASE / "baseline" / path), ("after", ROOT / path)]:
            if path.startswith("examples/") and v == "before":
                original = BASE / "initial-drivers" / path
                if original.exists():
                    source = original
            dest = OUT / "sources" / v / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, dest)
for p in ["src/planning_cache.rs", "examples/support/dynamic_fixture.rs"]:
    dest = OUT / "sources/after" / p
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT / p, dest)
for scene, r in summary.items():
    old_t = r["timing"]["before"]["all"]["frame_total_ns"]
    new_t = r["timing"]["after"]["all"]["frame_total_ns"]
    print(scene, "mean", old_t["mean_ms"], new_t["mean_ms"],
          "p99", old_t["p99_ms"], new_t["p99_ms"],
          ">10ms", old_t["over_10ms"], new_t["over_10ms"],
          "RSS", r["memory"], flush=True)
