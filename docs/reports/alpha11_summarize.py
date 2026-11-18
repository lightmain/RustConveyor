"""Analyze only alpha-1.1 traces; preserve all historical alpha-1.0 summaries."""
import array
import csv
import hashlib
import json
import re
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
          "visited_nodes", "visited_blocks", "visited_items", "moved_items", "undo_entries",
          "allocated_nodes", "released_nodes", "numerical_repairs", "K", "height", "Q")
EXPECTED_ROWS = dict(zip(SUITES, (2150000, 3050600, 500000, 150000, 400000, 10000, 900000, 6050000)))


def analyze(path):
    groups = defaultdict(lambda: {
        "samples": {n: array.array("Q") for n in TIMES}, "repeats": set(),
        "maxima": {n: 0 for n in COUNTS}, "rows": 0, "expected_failures": 0,
        "unexpected_failures": 0, "timing_errors": 0, "storage_errors": 0,
        "planning_errors": 0, "cleanup_errors": 0, "conservation_errors": 0,
        "sums": dict.fromkeys(("produced", "consumed", "transferred"), 0),
        "minimum_items": None, "maximum_items": 0,
        "repeat_frames": defaultdict(lambda: array.array("Q")),
    })
    initial = None
    previous_events = (0, 0, 0)
    drain = None
    total_rows = 0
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
                # All eight measured worlds start with zero device/transfer
                # counters; independent warmup is discarded before rebuilding.
                previous_events = (0, 0, 0)
            event_names = ("produced", "consumed", "transferred")
            events = tuple(int(row[n]) for n in event_names)
            event_deltas = tuple(after - before for after, before in zip(events, previous_events))
            previous_events = events
            case = row["case"]
            if case == "edits":
                case = "cut" if int(row["before_M"]) == 1 else "merge"
            if case == "alpha11_topology":
                case += "_" + ("link", "cut", "merge", "unlink")[attempt // 121 % 4]
            if case == "alpha11_topology_followup":
                case += "_" + ("link", "cut", "merge", "unlink")[attempt // 121 % 4]
            # First 120 frames of each scenario/repeat are reported separately.
            phase = "transient" if attempt < 120 else "later"
            group = groups[(case, *initial, phase)]
            group["rows"] += 1
            total_rows += 1
            repeat = int(row["repeat"])
            group["repeats"].add(repeat)
            group["repeat_frames"][repeat].append(int(row["frame_total_ns"]))
            items = int(row["I"])
            group["minimum_items"] = items if group["minimum_items"] is None else min(group["minimum_items"], items)
            group["maximum_items"] = max(group["maximum_items"], items)
            for n, delta in zip(event_names, event_deltas):
                group["sums"][n] += delta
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
            group["conservation_errors"] += (
                items != int(row["before_I"]) + event_deltas[0] - event_deltas[1]
                or any(delta < 0 or (failed and delta != 0) for delta in event_deltas)
                or (failed and any(row[n] != row["before_" + n] for n in ("B", "I", "M", "J", "Q"))))
    assert drain is not None, f"incomplete CSV: {path.name}"
    trailer = re.fullmatch(r"# final_drain_ns=(\d+),rows=(\d+),flushes=(\d+)", drain)
    assert trailer is not None and int(trailer[2]) == total_rows, (path.name, drain, total_rows)
    assert total_rows == EXPECTED_ROWS[path.stem.removeprefix("alpha11-")], (path.name, total_rows)
    result = []
    for key, group in groups.items():
        entry = dict(zip(("case", "B", "I", "M", "J", "phase"), key))
        entry["file"] = path.name
        entry["rows"] = group["rows"]
        entry["repeats"] = len(group["repeats"])
        assert entry["repeats"] == (1 if path.name == "alpha11-diagnostics.csv" else 5), (path.name, key, entry["repeats"])
        entry["minimum_items"] = group["minimum_items"]
        entry["maximum_items"] = group["maximum_items"]
        entry.update({"sum_" + n: value for n, value in group["sums"].items()})
        per_repeat = [sorted(samples)[(len(samples) - 1) * 99 // 100]
                      for samples in group["repeat_frames"].values()]
        entry["repeat_frame_p99_min_ns"] = min(per_repeat)
        entry["repeat_frame_p99_max_ns"] = max(per_repeat)
        for n, samples in group.pop("samples").items():
            ordered = sorted(samples)
            for label, p in (("p50", 50), ("p95", 95), ("p99", 99), ("max", 100)):
                entry[f"{n}_{label}"] = ordered[(len(ordered) - 1) * p // 100]
        entry.update({"max_" + n: value for n, value in group.pop("maxima").items()})
        entry.update({n: group[n] for n in (
            "expected_failures", "unexpected_failures", "timing_errors", "storage_errors",
            "planning_errors", "cleanup_errors", "conservation_errors")})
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
    allocation_path = ROOT / "results/alpha11-diagnostics.csv.alloc.csv"
    with allocation_path.open() as stream:
        allocations = list(csv.DictReader(stream))
    allocated = sum(int(row["allocated_nodes"]) for row in allocations)
    released = sum(int(row["released_nodes"]) for row in allocations)
    assert len(allocations) == 10002 and allocations[-1]["phase"] == "teardown"
    assert allocations[-1]["live_nodes"] == "0" and allocated == released
    hashes.append(f"{hashlib.sha256(allocation_path.read_bytes()).hexdigest()}  results/{allocation_path.name}")
    allocation_summary = {
        "allocated_nodes": allocated, "released_nodes": released,
        "requested_node_bytes": sum(int(row["allocated_node_bytes"]) for row in allocations),
        "peak_nodes": max(int(row["peak_nodes"]) for row in allocations),
        "live_nodes_after_teardown": int(allocations[-1]["live_nodes"]),
        "teardown_released_nodes": int(allocations[-1]["released_nodes"]),
    }
    summary = {"groups": results, "drains": drains, "allocation": allocation_summary}
    (OUT / "alpha-1.1-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    with (OUT / "alpha-1.1-summary.csv").open("w") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(results[0]))
        writer.writeheader()
        writer.writerows(results)
    (OUT / "alpha-1.1-data-sha256.txt").write_text("\n".join(hashes) + "\n")
    errors = {name: sum(g[name] for g in results) for name in (
        "unexpected_failures", "timing_errors", "storage_errors", "planning_errors",
        "cleanup_errors", "conservation_errors")}
    assert sum(g["expected_failures"] for g in results) == 401429
    print(json.dumps({"groups": len(results), "rows": sum(g["rows"] for g in results),
                      "expected_failures": sum(g["expected_failures"] for g in results),
                      "allocation": allocation_summary, **errors}, indent=2))
    assert not any(errors.values()), errors
    rows = [
        "# alpha-1.1 完整性能矩阵",
        "",
        "时间单位 µs；transient 为每组初始120帧，later 为后续帧，不把 later 一律称为稳态。",
        "表中访问/调度计数均为该窗口内最大值；原始CSV在本地results，摘要和哈希纳入Git。",
        "B/I/M/J为该场景重复的测量初态；生产/消费或编辑会改变实际I/M。拓扑编辑名按固定121帧周期解析。",
        "produced/consumed/transferred原字段为累计计数，汇总sum_*使用场景重复内的逐行差分。",
        "原edits交替立即/延后恢复；topology的每次操作后均有120帧followup，共50,000个操作窗口。",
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
