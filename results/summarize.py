"""Standard-library analysis of measured CSVs; ignores final-drain trailers."""
import csv
import json
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent
TIMINGS = {
    "frame_total_ns": "frame", "loop_total_ns": "loop", "edit_ns": "edit",
    "boundary_plan_ns": "plan", "motion_ns": "motion",
    "boundary_commit_ns": "commit", "stats_ns": "stats",
    "rollback_ns": "rollback", "record_ns": "record", "finalize_ns": "finalize",
}


def percentile(values, p):
    return values[(len(values) - 1) * p // 100]


def analyze(path):
    groups = defaultdict(lambda: {
        **{name: [] for name in TIMINGS.values()}, "repeats": set(),
        "max_visited_nodes": 0, "max_visited_items": 0,
        "max_moved_items": 0, "max_Q": 0, "max_height": 0,
        "max_visited_blocks": 0, "max_lazy_covers": 0, "max_K": 0,
        "max_undo_entries": 0, "max_allocated_nodes": 0,
        "max_released_nodes": 0, "numerical_repairs": 0,
        "min_Q": None, "first_Q": None, "last_Q": None,
        "failures": 0, "expected_failures": 0, "unexpected_failures": 0,
        "timing_errors": 0, "storage_bound_errors": 0, "errors": defaultdict(int),
    })
    initial = None
    previous_edit = None
    drain = None
    with path.open() as stream:
        def lines():
            nonlocal drain
            for line in stream:
                if line.startswith("#"):
                    drain = line.strip()
                else:
                    yield line
        for row in csv.DictReader(lines()):
            case = row["case"]
            if int(row["attempt"]) == 0 or initial is None:
                initial = tuple(int(row[f"before_{n}"]) for n in ("B", "I", "M", "J"))
            if case == "edits":
                case = "cut" if int(row["before_M"]) == 1 else "connect"
                previous_edit = int(row["attempt"])
            elif case == "edit_followup":
                case = "edit_first_frame" if previous_edit is not None and int(row["attempt"]) == previous_edit + 1 else "edit_followup"
            key = (case, *initial)
            group = groups[key]
            group["repeats"].add(int(row["repeat"]))
            for field, target in TIMINGS.items():
                group[target].append(int(row[field]))
            for source, target in (
                ("visited_nodes", "max_visited_nodes"), ("visited_items", "max_visited_items"),
                ("moved_items", "max_moved_items"), ("Q", "max_Q"), ("height", "max_height"),
                ("visited_blocks", "max_visited_blocks"), ("lazy_covers", "max_lazy_covers"),
                ("K", "max_K"), ("undo_entries", "max_undo_entries"),
                ("allocated_nodes", "max_allocated_nodes"),
                ("released_nodes", "max_released_nodes"),
            ):
                group[target] = max(group[target], int(row[source]))
            q = int(row["Q"])
            if group["first_Q"] is None:
                group["first_Q"] = q
            group["last_Q"] = q
            group["min_Q"] = q if group["min_Q"] is None else min(group["min_Q"], q)
            group["numerical_repairs"] += int(row["numerical_repairs"])
            failed = row["success"] != "true"
            expected = failed and row["case"] in ("rollback", "diagnostics") and row["error"] == "Some(Injected)"
            group["failures"] += failed
            group["expected_failures"] += expected
            group["unexpected_failures"] += failed and not expected
            if failed:
                group["errors"][row["error"]] += 1
            stages = sum(int(row[name]) for name in (
                "edit_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns",
                "stats_ns", "rollback_ns", "record_ns",
            ))
            group["timing_errors"] += (
                stages > int(row["frame_total_ns"])
                or int(row["loop_total_ns"]) < int(row["frame_total_ns"])
                or int(row["finalize_ns"]) == 0
            )
            group["storage_bound_errors"] += int(row["Q"]) > int(row["I"]) // 32 + 2 * (int(row["M"]) + int(row["J"]))
    result = []
    for key, group in groups.items():
        entry = dict(zip(("case", "B", "I", "M", "J"), key))
        entry["file"] = path.name
        entry["rows"] = len(group["frame"])
        for name in TIMINGS.values():
            values = sorted(group.pop(name))
            entry.update({f"{name}_{label}_ns": percentile(values, p) for label, p in (("p50", 50), ("p95", 95), ("p99", 99), ("max", 100))})
        group["repeats"] = len(group["repeats"])
        group["errors"] = json.dumps(dict(group["errors"]), sort_keys=True)
        entry.update(group)
        result.append(entry)
    return result, drain


def main():
    results = []
    drains = {}
    for name in ("simulate", "scaling", "edits", "mixed", "junction", "rollback", "diagnostics"):
        path = ROOT / f"{name}.csv"
        if path.exists():
            data, drain = analyze(path)
            results.extend(data)
            drains[name] = drain
    (ROOT / "summary.json").write_text(json.dumps({"groups": results, "drains": drains}, indent=2) + "\n")
    if results:
        with (ROOT / "summary.csv").open("w") as stream:
            writer = csv.DictWriter(stream, fieldnames=list(results[0]))
            writer.writeheader()
            writer.writerows(results)
    print(f"groups={len(results)}, rows={sum(r['rows'] for r in results)}, expected_failures={sum(r['expected_failures'] for r in results)}, unexpected_failures={sum(r['unexpected_failures'] for r in results)}, timing_errors={sum(r['timing_errors'] for r in results)}, storage_bound_errors={sum(r['storage_bound_errors'] for r in results)}")
    for r in results:
        if r["case"] in ("scaling_stable", "segments_stable", "cut", "connect", "edit_first_frame", "mixed"):
            print(f"{r['case']} N={r['B']} M={r['M']}: p50={r['frame_p50_ns']}ns p99={r['frame_p99_ns']}ns max={r['frame_max_ns']}ns moved={r['max_moved_items']}")


if __name__ == "__main__":
    main()
