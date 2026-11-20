import csv
import json
import statistics
import sys
from pathlib import Path

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-long-ring-planning")
ORIGINAL = ROOT / "results/trajectory-direct-2026-11-21/long_ring-direct.csv"
PHASES = [
    "plan_setup_ns", "plan_ready_ns", "plan_seed_predict_ns", "plan_sort_ns",
    "plan_propagate_ns", "plan_fallback_ns", "plan_objects_ns", "plan_cleanup_ns",
]
TIME = ["boundary_plan_ns", "frame_total_ns", "motion_ns", "boundary_commit_ns", "edit_ns", "stats_ns", "rollback_ns", "record_ns"]


def load(path):
    with Path(path).open() as f:
        rows = list(csv.DictReader(line for line in f if not line.startswith("#")))
    assert rows
    for row in rows:
        for k, v in row.items():
            if v and v.isdigit():
                row[k] = int(v)
    return rows


def quantile(values, p):
    v = sorted(values)
    if not v:
        return None
    at = (len(v) - 1) * p
    lo = int(at)
    hi = min(lo + 1, len(v) - 1)
    return v[lo] * (hi - at) + v[hi] * (at - lo) if hi != lo else v[lo]


def stats(values):
    if not values:
        return {"n": 0}
    return {
        "n": len(values), "mean": statistics.mean(values), "min": min(values),
        "p50": quantile(values, .5), "p90": quantile(values, .9),
        "p95": quantile(values, .95), "p99": quantile(values, .99),
        "p999": quantile(values, .999), "max": max(values),
    }


def group(rows):
    total_plan = sum(r["boundary_plan_ns"] for r in rows)
    keys = TIME + [k for k in PHASES if rows and k in rows[0]]
    keys += [k for k in ("permit_ns", "predict_ns", "finalize_ns", "planning_cpu_ns") if rows and k in rows[0]]
    return {
        "count": len(rows),
        "times_ns": {k: stats([r[k] for r in rows]) for k in keys},
        "phase_share": {
            k: sum(r[k] for r in rows) / total_plan if total_plan else 0
            for k in PHASES if rows and k in rows[0]
        },
        "detail_share": {
            k: sum(r[k] for r in rows) / total_plan if total_plan else 0
            for k in ("permit_ns", "predict_ns", "finalize_ns") if rows and k in rows[0]
        },
        "plan_share_of_frame": total_plan / sum(r["frame_total_ns"] for r in rows) if rows else 0,
        "K": stats([r["K"] for r in rows]),
        "dominant_phases": {
            k: sum(max(("edit_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns", "stats_ns", "rollback_ns"), key=lambda c: r[c]) == k for r in rows)
            for k in ("edit_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns", "stats_ns", "rollback_ns")
        },
    }


def summarize(rows, selected):
    over = [r for r in rows if r["frame_total_ns"] > 10_000_000]
    planover = [r for r in rows if r["boundary_plan_ns"] > 10_000_000]
    bins = [0, 4, 5, 6, 7, 8, 10, 15, 20, 30, float("inf")]
    peak_keys = ["attempt", "K"] + TIME + [k for k in PHASES if k in rows[0]]
    return {
        "all": group(rows), "original_selected": group([r for r in rows if r["attempt"] in selected]),
        "own_overrun": group(over), "plan_over_10ms": group(planover),
        "own_overrun_K0": group([r for r in over if r["K"] == 0]),
        "all_K0": group([r for r in rows if r["K"] == 0]),
        "selected_histogram_plan_ms": [
            {"lo": a, "hi": str(b), "n": sum(a * 1e6 <= r["boundary_plan_ns"] < b * 1e6 for r in rows if r["attempt"] in selected)}
            for a, b in zip(bins, bins[1:])
        ],
        "selected_by_K": {
            label: group([r for r in rows if r["attempt"] in selected and pred(r["K"])])
            for label, pred in {
                "0": lambda k: k == 0, "1-2": lambda k: 1 <= k <= 2,
                "3-255": lambda k: 3 <= k <= 255, "256-4096": lambda k: 256 <= k <= 4096,
                ">4096": lambda k: k > 4096,
            }.items()
        },
        "top_plan": [{k: r[k] for k in peak_keys} for r in sorted(rows, key=lambda r: r["boundary_plan_ns"], reverse=True)[:20]],
        "windows": [
            {"start": a, **group([r for r in rows if a <= r["attempt"] < a + 1000])}
            for a in range(0, len(rows), 1000)
        ],
    }


def main():
    original = load(ORIGINAL)
    selected = {r["attempt"] for r in original if r["frame_total_ns"] > 10_000_000}
    result = {"original": summarize(original, selected)}
    unchanged = [k for k in original[0] if not k.endswith("_ns")]
    for filename in sys.argv[1:]:
        rows = load(OUT / filename)
        label = Path(filename).stem
        assert len(rows) == len(original), (label, len(rows))
        mismatches = [
            {"attempt": a["attempt"], "key": k, "old": a[k], "new": b.get(k)}
            for a, b in zip(original, rows) for k in unchanged if a[k] != b.get(k)
        ]
        assert not mismatches, mismatches[:5]
        result[label] = summarize(rows, selected)
        result[label]["semantic_comparison"] = {"rows": len(rows), "columns": unchanged, "mismatches": 0}
        result[label]["original_top_attempts_replay"] = [
            {"attempt": r["attempt"], "original_plan_ns": r["boundary_plan_ns"],
             "replay_plan_ns": rows[r["attempt"]]["boundary_plan_ns"], "K": r["K"]}
            for r in sorted(original, key=lambda r: r["boundary_plan_ns"], reverse=True)[:20]
        ]
        if PHASES[0] in rows[0]:
            result[label]["unattributed_plan_ns"] = stats([r["boundary_plan_ns"] - sum(r[k] for k in PHASES) for r in rows])
        if rows[0].get("planning_cpu_ns", 0):
            wall = [sum(r[k] for k in PHASES) for r in rows]
            cpu = [r["planning_cpu_ns"] for r in rows]
            result[label]["cpu"] = {
                "cpu_ns": stats(cpu), "wall_minus_cpu_ns": stats([a-b for a,b in zip(wall,cpu)]),
                "top_wall_minus_cpu": [
                    {"attempt": r["attempt"], "K": r["K"], "wall_ns": sum(r[k] for k in PHASES),
                     "cpu_ns": r["planning_cpu_ns"], "gap_ns": sum(r[k] for k in PHASES) - r["planning_cpu_ns"]}
                    for r in sorted(rows, key=lambda r: sum(r[k] for k in PHASES) - r["planning_cpu_ns"], reverse=True)[:20]
                ],
            }
    (OUT / "analysis.json").write_text(json.dumps(result, indent=2))
    for label, data in result.items():
        print(label, "all mean ms", data["all"]["times_ns"]["boundary_plan_ns"]["mean"] / 1e6,
              "selected mean ms", data["original_selected"]["times_ns"]["boundary_plan_ns"]["mean"] / 1e6,
              "overruns", data["own_overrun"]["count"], "plan>10", data["plan_over_10ms"]["count"])
        print("selected phases", data["original_selected"]["phase_share"])
        print("selected plan quantiles", data["original_selected"]["times_ns"]["boundary_plan_ns"])
        print("top", data["top_plan"][:3])


if __name__ == "__main__":
    main()
