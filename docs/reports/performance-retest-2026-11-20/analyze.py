"""Analyze only completed runs. Keep exact distributions and peak evidence."""
import array
import csv
import hashlib
import json
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
RAW = ROOT / "results/tail-retest-2026-11-20"
LIMIT = 10_000_000
WORK = (
    "predictions", "seed_predictions", "finalizations", "seeds",
    "notifications", "trajectory_nodes", "trajectory_queries",
    "read_nodes", "read_items", "visited_nodes", "visited_items",
    "moved_items", "undo_entries", "allocated_nodes", "released_nodes",
    "numerical_repairs", "topology_neighbors",
)
FIELDS = (
    "frame_total_ns", "loop_total_ns", "boundary_plan_ns", "motion_ns",
    "boundary_commit_ns", "stats_ns", "edit_ns", "rollback_ns",
)


def sha(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        while block := f.read(1024 * 1024):
            h.update(block)
    return h.hexdigest()


def dist(values):
    values = sorted(values)
    assert values
    return {
        name: values[(len(values) - 1) * p // 100]
        for name, p in [("p50", 50), ("p95", 95), ("p99", 99), ("max", 100)]
    }


def scan(suite):
    path = RAW / f"{suite}.csv"
    groups = {}
    previous = {}
    initial = None
    footer = None
    with path.open() as f:
        reader = csv.reader(f)
        header = next(reader)
        ix = {name: i for i, name in enumerate(header)}
        index = 0
        for row in reader:
            if row[0].startswith("#"):
                footer = row
                continue
            assert len(row) == len(header), (suite, index)
            attempt = int(row[ix["attempt"]])
            repeat = int(row[ix["repeat"]])
            if attempt == 0:
                initial = tuple(int(row[ix["before_" + k]]) for k in ("B", "I", "M", "J"))
            case = row[ix["case"]]
            if suite == "topology":
                case += "_" + ("link", "cut", "merge", "unlink")[attempt // 121 % 4]
            key = (case, *initial)
            if key not in groups:
                groups[key] = {
                    "values": {k: array.array("Q") for k in FIELDS},
                    "repeat_values": defaultdict(lambda: array.array("Q")),
                    "early": array.array("Q"), "later": array.array("Q"),
                    "over_frame": 0, "over_loop": 0,
                    "flush_only": 0, "other_outer_only": 0,
                    "peak": None, "previous": None,
                    "over_repeat": defaultdict(int),
                    "min_M": int(row[ix["M"]]), "max_M": int(row[ix["M"]]),
                }
            g = groups[key]
            frame = int(row[ix["frame_total_ns"]])
            loop = int(row[ix["loop_total_ns"]])
            assert row[ix["success"]] == "true"
            assert row[ix["error"]] == "None"
            assert loop > 0
            assert int(row[ix["finalize_ns"]]) > 0
            assert int(row[ix["I"]]) + int(row[ix["consumed"]]) == initial[1]
            for field in FIELDS:
                g["values"][field].append(int(row[ix[field]]))
            g["repeat_values"][repeat].append(frame)
            g["early" if attempt < 120 else "later"].append(frame)
            g["over_frame"] += frame > LIMIT
            g["over_repeat"][repeat] += frame > LIMIT
            g["over_loop"] += loop > LIMIT
            flush = index > 0 and index % 8192 == 0
            if loop > LIMIT and frame <= LIMIT:
                g["flush_only" if flush else "other_outer_only"] += 1
            if g["peak"] is None or frame > int(g["peak"]["frame_total_ns"]):
                g["peak"] = {**dict(zip(header, row)), "global_index": index, "csv_flush": flush}
                g["previous"] = (
                    dict(zip(header, previous[key])) if key in previous else None
                )
            previous[key] = row
            m = int(row[ix["M"]])
            g["min_M"] = min(g["min_M"], m)
            g["max_M"] = max(g["max_M"], m)
            index += 1
    expected = {
        "scaling": 200000, "rings": 150000, "topology": 6050000,
        "centerline-rings": 150000,
    }[suite]
    assert index == expected, (suite, index, expected)
    assert footer and f"rows={index}" in footer
    result = []
    for key, g in groups.items():
        peak, old = g["peak"], g["previous"]
        result.append({
            "suite": suite, "case": key[0],
            **dict(zip(("B", "I", "M", "J"), key[1:])),
            "samples": len(g["values"]["frame_total_ns"]),
            "distributions": {k: dist(v) for k, v in g["values"].items()},
            "repeat_distributions": {k: dist(v) for k, v in g["repeat_values"].items()},
            "early": dist(g["early"]) if g["early"] else None,
            "later": dist(g["later"]) if g["later"] else None,
            "over_frame": g["over_frame"], "over_loop": g["over_loop"],
            "flush_only": g["flush_only"], "other_outer_only": g["other_outer_only"],
            "over_repeat": dict(g["over_repeat"]),
            "min_M": g["min_M"], "max_M": g["max_M"],
            "maximum_sample": peak, "previous_sample": old,
            "previous_work_differences": {
                k: [old[k], peak[k]] for k in WORK
                if old and old[k] != peak[k]
            },
        })
    return result, index


def small():
    result = []
    with (RAW / "cohort.csv").open() as f:
        rows = list(csv.DictReader(f))
    assert len(rows) == 256
    result.append({
        "suite": "cohort", "case": "cohort_rollback",
        "B": 8192, "I": 4096, "M": 8192, "n": 4096, "samples": len(rows),
        "distributions": {
            k: dist(int(r[col]) for r in rows)
            for k, col in [
                ("frame_total_ns", "total_ns"), ("boundary_plan_ns", "plan_ns"),
                ("motion_ns", "motion_ns"), ("boundary_commit_ns", "commit_ns"),
                ("rollback_ns", "rollback_ns"),
            ]
        },
        "over_frame": sum(int(r["total_ns"]) > LIMIT for r in rows),
        "maximum_sample": max(rows, key=lambda r: int(r["total_ns"])),
    })
    grouped = defaultdict(list)
    with (RAW / "live-edits.csv").open() as f:
        for r in csv.DictReader(f):
            assert r["time_preserved"] == r["positions_preserved"] == "true"
            assert int(r["items"]) == (16384 if r["occupied"] == "true" else 0)
            grouped[(r["case"], r["occupied"] == "true")].append(r)
    assert len(grouped) == 4
    for (case, occupied), rows in sorted(grouped.items()):
        assert len(rows) == 320
        result.append({
            "suite": "live-edits", "case": case, "B": 16384,
            "I": 16384 if occupied else 0, "occupied": occupied,
            "samples": len(rows), "derived_coords": sorted({int(r["derived_coords"]) for r in rows}),
            "distributions": {
                k: dist(int(r[k]) for r in rows)
                for k in (
                    "edit_wall_ns", "prepare_ns", "core_ns",
                    "publish_ns", "followup_frame_ns",
                )
            },
            "over_frame": sum(int(r["edit_wall_ns"]) > LIMIT for r in rows),
            "maximum_sample": max(rows, key=lambda r: int(r["edit_wall_ns"])),
        })
    return result


def main():
    runs = json.loads((HERE / "runs.json").read_text())
    assert all(r["exit_code"] == 0 for r in runs["runs"])
    assert {r["suite"] for r in runs["runs"]} == {
        "cohort", "live-edits", "scaling", "rings", "topology", "centerline-rings"
    }
    groups = small()
    counts = {"cohort": 256, "live-edits": 1280}
    for suite in ["scaling", "rings", "topology", "centerline-rings"]:
        print("SCAN", suite, flush=True)
        found, count = scan(suite)
        groups.extend(found)
        counts[suite] = count
    baseline = json.loads((ROOT / "docs/reports/2026-11-19-over-10ms-evidence.json").read_text())
    old = {}
    for g in baseline["core_groups"]:
        if g["over_frame"]:
            old[(g["suite"], g["case"], g["B"], g["I"], g["M"])] = {
                "samples": g["samples"], "distribution": g["frame_ns"],
                "over_frame": g["over_frame"],
            }
    for g in groups:
        if g["suite"] in ("scaling", "rings", "topology"):
            g["baseline"] = old.get((g["suite"], g["case"], g["B"], g["I"], g["M"]))
        elif g["suite"] == "cohort":
            prior = next(x for x in baseline["grid_groups"] if x["case"] == "cohort_rollback" and x["n"] == 4096)
            g["baseline"] = {"samples": prior["samples"], "distribution": prior["frame_ns"], "over_frame": prior["over_limit"]}
        elif g["suite"] == "live-edits":
            prior = next(x for x in baseline["edit_groups"] if x["case"] == g["case"] and x["occupied"] == g["occupied"])
            g["baseline"] = {"samples": prior["samples"], "distribution": prior["edit_ns"], "over_frame": prior["over_limit"]}
        else:
            historical_case = g["case"].replace("centerline_", "alpha11_")
            g["physical_comparison"] = next(
                x for x in groups if x["suite"] == "rings" and x["case"] == historical_case
            )["distributions"]["frame_total_ns"]
    manifest = {
        "raw": str(RAW), "counts": counts,
        "total_rows": sum(counts.values()),
        "files": {
            str(p.relative_to(ROOT)): {
                "sha256": sha(p), "bytes": p.stat().st_size,
            }
            for p in sorted(RAW.iterdir()) if p.is_file()
        },
    }
    (HERE / "summary.json").write_text(json.dumps(groups, indent=2, ensure_ascii=False) + "\n")
    (HERE / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    with (HERE / "summary.csv").open("w") as f:
        writer = csv.writer(f)
        writer.writerow([
            "suite", "case", "B", "I", "M", "samples",
            "old_p50_ms", "old_p99_ms", "old_max_ms", "old_over10",
            "p50_ms", "p95_ms", "p99_ms", "max_ms", "over10",
            "loop_over10", "flush_only", "other_outer_only",
        ])
        for g in groups:
            d = g["distributions"]["edit_wall_ns" if g["suite"] == "live-edits" else "frame_total_ns"]
            old = g.get("baseline")
            writer.writerow([
                g["suite"], g["case"], g["B"], g["I"], g.get("M", ""),
                g["samples"],
                *([old["distribution"][k] / 1e6 for k in ("p50", "p99", "max")] if old else [""] * 3),
                old["over_frame"] if old else "",
                *[d[k] / 1e6 for k in ("p50", "p95", "p99", "max")],
                g["over_frame"], g.get("over_loop", ""), g.get("flush_only", ""),
                g.get("other_outer_only", ""),
            ])
    print("VERIFIED", manifest["total_rows"], "samples", flush=True)
    for g in groups:
        d = g["distributions"]["edit_wall_ns" if g["suite"] == "live-edits" else "frame_total_ns"]
        print(g["suite"], g["case"], g["samples"], d, g["over_frame"], flush=True)


if __name__ == "__main__":
    main()
