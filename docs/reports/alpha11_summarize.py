"""Analyze only alpha-1.1 traces; preserve all historical alpha-1.0 summaries."""
import array
import csv
import hashlib
import json
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(__file__).resolve().parent
SUITES = ("scaling", "edits", "mixed", "junction", "rollback", "diagnostics", "rings", "topology")
TIMES = ("frame_total_ns", "loop_total_ns", "boundary_plan_ns", "motion_ns", "edit_ns")
COUNTS = ("predictions", "seed_predictions", "seeds", "finalizations", "notifications",
          "enqueues", "dequeues", "reservations", "trajectory_nodes", "trajectory_queries",
          "query_depth", "boundary_queries", "trajectory_released", "trajectory_bytes",
          "scratch_bytes", "read_nodes", "read_blocks", "read_items", "topology_neighbors",
          "visited_nodes", "visited_blocks", "visited_items", "moved_items", "undo_entries", "K", "height", "Q")


def analyze(path):
    groups = defaultdict(lambda: {
        "samples": {n: array.array("Q") for n in TIMES}, "repeats": set(),
        "maxima": {n: 0 for n in COUNTS}, "rows": 0, "expected_failures": 0,
        "unexpected_failures": 0, "timing_errors": 0, "storage_errors": 0,
        "planning_errors": 0, "cleanup_errors": 0,
    })
    initial = None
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
            attempt = int(row["attempt"])
            if attempt == 0 or initial is None:
                initial = tuple(int(row["before_" + n]) for n in ("B", "I", "M", "J"))
            case = row["case"]
            if case == "edits":
                case = "cut" if int(row["before_M"]) == 1 else "merge"
            # First 120 frames of each scenario/repeat are reported separately.
            phase = "transient" if attempt < 120 else "later"
            group = groups[(case, *initial, phase)]
            group["rows"] += 1
            group["repeats"].add(int(row["repeat"]))
            for n in TIMES:
                group["samples"][n].append(int(row[n]))
            for n in COUNTS:
                group["maxima"][n] = max(group["maxima"][n], int(row[n]))
            failed = row["success"] != "true"
            expected = failed and row["case"] in ("rollback", "diagnostics") and row["error"] == "Some(Injected)"
            group["expected_failures"] += expected
            group["unexpected_failures"] += failed and not expected
            total_stages = sum(int(row[n]) for n in (
                "edit_ns", "boundary_plan_ns", "motion_ns", "boundary_commit_ns", "stats_ns", "rollback_ns", "record_ns"))
            group["timing_errors"] += (
                total_stages > int(row["frame_total_ns"])
                or int(row["loop_total_ns"]) < int(row["frame_total_ns"])
                or int(row["finalize_ns"]) == 0)
            v = int(row["M"]) + int(row["J"])
            group["storage_errors"] += int(row["Q"]) > int(row["I"]) // 32 + 2 * v
            if not failed:
                group["planning_errors"] += (
                    int(row["finalizations"]) != v
                    or int(row["seed_predictions"]) > v
                    or int(row["predictions"]) > 2 * v
                    or int(row["notifications"]) > 2 * v
                    or int(row["enqueues"]) > 3 * v)
            group["cleanup_errors"] += int(row["trajectory_nodes"]) != int(row["trajectory_released"])
    assert drain is not None, f"incomplete CSV: {path.name}"
    result = []
    for key, group in groups.items():
        entry = dict(zip(("case", "B", "I", "M", "J", "phase"), key))
        entry["file"] = path.name
        entry["rows"] = group["rows"]
        entry["repeats"] = len(group["repeats"])
        for n, samples in group.pop("samples").items():
            ordered = sorted(samples)
            for label, p in (("p50", 50), ("p95", 95), ("p99", 99), ("max", 100)):
                entry[f"{n}_{label}"] = ordered[(len(ordered) - 1) * p // 100]
        entry.update({"max_" + n: value for n, value in group.pop("maxima").items()})
        entry.update({n: group[n] for n in (
            "expected_failures", "unexpected_failures", "timing_errors", "storage_errors", "planning_errors", "cleanup_errors")})
        result.append(entry)
    return result, drain


def main():
    results = []
    drains = {}
    hashes = []
    for suite in SUITES:
        path = ROOT / "results" / f"alpha11-{suite}.csv"
        assert path.is_file(), f"missing formal suite: {path}"
        print("Analyzing", path.name, flush=True)
        data, drain = analyze(path)
        results.extend(data)
        drains[suite] = drain
        digest = hashlib.sha256()
        with path.open("rb") as stream:
            while block := stream.read(1024 * 1024):
                digest.update(block)
        hashes.append(f"{digest.hexdigest()}  results/{path.name}")
    summary = {"groups": results, "drains": drains}
    (OUT / "alpha-1.1-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    with (OUT / "alpha-1.1-summary.csv").open("w") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(results[0]))
        writer.writeheader()
        writer.writerows(results)
    (OUT / "alpha-1.1-data-sha256.txt").write_text("\n".join(hashes) + "\n")
    errors = {name: sum(g[name] for g in results) for name in (
        "unexpected_failures", "timing_errors", "storage_errors", "planning_errors", "cleanup_errors")}
    print(json.dumps({"groups": len(results), "rows": sum(g["rows"] for g in results),
                      "expected_failures": sum(g["expected_failures"] for g in results), **errors}, indent=2))
    assert not any(errors.values()), errors
    rows = [
        "# alpha-1.1 完整性能矩阵",
        "",
        "时间单位 µs；transient 为每组初始120帧，later 为后续帧，不把 later 一律称为稳态。",
        "表中访问/调度计数均为该窗口内最大值；原始CSV在本地results，摘要和哈希纳入Git。",
        "",
        "| 场景 | B / I / M / J | 窗口 | 行数 | frame p50/p95/p99/max | loop p99/max | W预测/定稿 | P节点/查询/深度 | 只读件/修改件 |",
        "| --- | --- | --- | ---: | --- | --- | --- | --- | --- |",
    ]
    for g in results:
        frame = "/".join(f"{g[f'frame_total_ns_{p}']/1000:.3f}" for p in ("p50", "p95", "p99", "max"))
        loop = "/".join(f"{g[f'loop_total_ns_{p}']/1000:.3f}" for p in ("p99", "max"))
        rows.append(f"| {g['case']} | {g['B']}/{g['I']}/{g['M']}/{g['J']} | {g['phase']} | {g['rows']} | {frame} | {loop} | {g['max_predictions']}/{g['max_finalizations']} | {g['max_trajectory_nodes']}/{g['max_trajectory_queries']}/{g['max_query_depth']} | {g['max_read_items']}/{g['max_visited_items']} |")
    (OUT / "alpha-1.1-measurements.md").write_text("\n".join(rows) + "\n")


if __name__ == "__main__":
    main()
