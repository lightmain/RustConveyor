"""Validate complete traces and retain distribution and scheduling evidence."""
import argparse
import array
import csv
import hashlib
import importlib.util
import json
import re
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
SUITES = ("scaling", "edits", "mixed", "junction", "rollback", "diagnostics", "rings", "topology")


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        while block := f.read(1024 * 1024):
            h.update(block)
    return h.hexdigest()


def dist(values):
    values = sorted(values)
    assert values
    return {k: values[(len(values)-1)*p//100]
            for k, p in (("p50", 50), ("p95", 95), ("p99", 99), ("max", 100))}


def rows(path):
    with path.open() as f:
        yield from csv.DictReader(line for line in f if not line.startswith("#"))


def save(name, value, out):
    (out / f"{name}.json").write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")


def records_csv(path, records):
    with path.open("w") as f:
        writer = csv.DictWriter(f, fieldnames=list(records[0]))
        writer.writeheader()
        writer.writerows(records)


def legacy(raw, out):
    # Existing verified analyzer is reused without invoking its hardcoded main.
    spec = importlib.util.spec_from_file_location("legacy_summary", HERE.parent / "alpha11_summarize.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    groups, drains, io = [], {}, []
    for suite in SUITES:
        path = raw / f"alpha11-{suite}.csv"
        print("validate", suite, flush=True)
        results, drain = module.analyze(path)
        groups.extend(results)
        drains[suite] = drain
        # CSV flush classification is by global row, not attempt within repeat.
        loops = {kind: {"frame": array.array("Q"), "loop": array.array("Q")}
                 for kind in ("ordinary", "csv_flush")}
        maxima = {kind: None for kind in loops}
        count = 0
        previous = None
        for index, r in enumerate(rows(path)):
            kind = "csv_flush" if index > 0 and index % 8192 == 0 else "ordinary"
            repeat, attempt = int(r["repeat"]), int(r["attempt"])
            assert attempt == 0 or (previous is not None and previous == (repeat, attempt-1)), (suite, index)
            previous = (repeat, attempt)
            for field, source in (("frame", "frame_total_ns"), ("loop", "loop_total_ns")):
                loops[kind][field].append(int(r[source]))
            if maxima[kind] is None or int(r["loop_total_ns"]) > int(maxima[kind]["loop_total_ns"]):
                maxima[kind] = {**r, "global_index": index}
            count += 1
        for kind, values in loops.items():
            if values["frame"]:
                io.append(dict(suite=suite, kind=kind, samples=len(values["frame"]),
                               frame_ns=dist(values["frame"]), loop_ns=dist(values["loop"]),
                               max_loop_sample=maxima[kind]))
        assert count == module.EXPECTED_ROWS[suite]
    errors = {key: sum(g[key] for g in groups) for key in
              ("unexpected_failures", "timing_errors", "storage_errors", "planning_errors",
               "cleanup_errors", "conservation_errors")}
    assert not any(errors.values()), errors
    assert sum(g["expected_failures"] for g in groups) == 401429
    alloc = list(rows(raw / "alpha11-diagnostics.csv.alloc.csv"))
    assert len(alloc) == 10002 and alloc[-1]["phase"] == "teardown"
    allocated = sum(int(r["allocated_nodes"]) for r in alloc)
    released = sum(int(r["released_nodes"]) for r in alloc)
    assert allocated == released and int(alloc[-1]["live_nodes"]) == 0
    allocation = dict(allocated_nodes=allocated, released_nodes=released,
                      requested_node_bytes=sum(int(r["allocated_node_bytes"]) for r in alloc),
                      peak_nodes=max(int(r["peak_nodes"]) for r in alloc), live_after_teardown=0)
    value = dict(groups=groups, drains=drains, io=io, allocation=allocation, errors=errors,
                 rows=sum(g["rows"] for g in groups), expected_failures=401429)
    save("core-summary", value, out)
    records_csv(out / "core-summary.csv", groups)
    lines = ["# 核心矩阵完整分组", "", "时间单位 µs；分位取排序下标 `(n−1)×p//100`。",
             "transient 是每重复前120次尝试；later 是其后窗口，不能一律解释为稳态。",
             "初态 B/I/M/J 分别为格数、物品数、普通段数、旧式节点数。",
             "", "| 文件/场景 | 初态 B/I/M/J | 窗口 | 样本 | 帧 p50 | p95 | p99 | 最大 |",
             "| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |"]
    for g in groups:
        values = " | ".join(f"{g[f'frame_total_ns_{k}']/1000:.3f}" for k in ("p50", "p95", "p99", "max"))
        lines.append(f"| {g['file']}/{g['case']} | {g['B']}/{g['I']}/{g['M']}/{g['J']} | {g['phase']} | {g['rows']:,} | {values} |")
    (out / "core-complete.md").write_text("\n".join(lines)+"\n")
    print("core validated", value["rows"], errors, flush=True)
    return value


def grid(raw, out):
    spec = importlib.util.spec_from_file_location("grid_summary", HERE.parent / "grid_core_summarize.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    # Existing assertions also check geometry and item undo entries.
    import sys
    old = sys.argv
    try:
        sys.argv = ["grid_core_summarize.py", str(raw / "alpha11-grid.csv"), str(raw / "grid-checked")]
        module.main()
    finally:
        sys.argv = old
    checked = json.loads((raw / "grid-checked.json").read_text())
    assert checked["rows"] == 3936
    for g in checked["groups"]:
        trace = list(r for r in rows(raw / "alpha11-grid.csv") if r["case"] == g["case"] and int(r["n"]) == g["n"])
        times = [int(r["total_ns"]) for r in trace]
        g.update({f"{k}_ns": v for k, v in dist(times).items()})
    checked["quantiles"] = "floor((n-1)*p/100), same as core and tail"
    save("grid-summary", checked, out)
    return checked


def current(raw, out):
    groups = defaultdict(list)
    for r in rows(raw / "c1.csv"):
        groups[(r["case"], int(r["n"]))].append({k: v if k == "case" else int(v) for k, v in r.items()})
    assert len(groups) == 14
    summary = []
    for (case, n), trace in sorted(groups.items()):
        assert [(r["repeat"], r["attempt"]) for r in trace] == [(rep, at) for rep in range(5) for at in range(10000)]
        assert all(sum(r[k] for k in ("plan_ns", "motion_ns", "commit_ns", "stats_ns")) <= r["total_ns"]
                   for r in trace), (case, n, "stage timing")
        assert all(r["requests"] <= r["candidates"] for r in trace), (case, n, "request accounting")
        entry = dict(case=case, n=n, samples=len(trace), frame_ns=dist(r["total_ns"] for r in trace),
                     max_work={k: max(r[k] for r in trace) for k in
                               ("objects", "items", "probes", "candidates", "requests", "graph_visits",
                                "trajectory_queries", "read_nodes", "visited_nodes", "undo_entries", "scratch_bytes")},
                     consumed=sum(r["consumed_delta"] for r in trace),
                     transferred=sum(r["transferred_delta"] for r in trace))
        for field in ("plan_ns", "motion_ns", "commit_ns", "stats_ns"):
            entry[field] = dist(r[field] for r in trace)
        summary.append(entry)
    edits = defaultdict(list)
    for r in rows(raw / "live-edits.csv"):
        assert r["time_preserved"] == r["positions_preserved"] == "true"
        n, occupied, repeat, attempt = int(r["n"]), r["occupied"] == "true", int(r["repeat"]), int(r["attempt"])
        assert int(r["items"]) == (n if occupied else 0)
        assert r["case"] == ("create" if attempt % 2 == 0 else "delete")
        edits[(r["case"], n, occupied)].append(r)
    edit_summary = []
    for (case, n, occupied), trace in sorted(edits.items()):
        assert len(trace) == 320 and len({(r["repeat"], r["attempt"]) for r in trace}) == 320
        assert [(int(r["repeat"]), int(r["attempt"])) for r in trace] == [
            (rep, at) for rep in range(5) for at in range(0 if case == "create" else 1, 128, 2)]
        edit_summary.append(dict(case=case, n=n, occupied=occupied, samples=len(trace),
                                 edit_ns=dist(int(r["edit_wall_ns"]) for r in trace),
                                 followup_ns=dist(int(r["followup_frame_ns"]) for r in trace)))
    assert len(edits) == 12 and sum(len(v) for v in edits.values()) == 3840
    functional = list(rows(raw / "c1-functional.csv"))
    assert len(functional) == 7 and all(r["checked"] == "true" for r in functional)
    value = dict(groups=summary, edits=edit_summary, functional=functional, c1_rows=700000, edit_rows=3840)
    save("current-summary", value, out)
    return value


def tails(raw, out):
    runs, samples = [], []
    for path in sorted(raw.glob("tail-*.csv")):
        if path.name == "tail-samples.csv": continue
        print("validate", path.name, flush=True)
        per = defaultdict(lambda: defaultdict(lambda: array.array("Q")))
        counts = defaultdict(int)
        minima, maxima = {}, {}
        captured = {}
        max_frame, max_wall = {}, {}
        total = 0
        mode = None
        expected_frames = 200000 if any(x in path.name for x in ("extended", "c1-plain", "c1-probe")) else 10000
        expected_repeats = 1 if "control" in path.name else 5
        for rawrow in rows(path):
            r = {k: v if k in ("case", "mode") else int(v) for k, v in rawrow.items()}
            mode = r["mode"]
            repeat, attempt = r["repeat"], r["attempt"]
            assert (repeat, attempt) == (total//expected_frames, total%expected_frames)
            assert r["wall_ns"] >= r["frame_ns"]
            assert sum(r[k] for k in ("plan_ns", "motion_ns", "stats_ns")) <= r["frame_ns"]
            for k in ("frame_ns", "wall_ns", "cpu_us", "plan_ns", "motion_ns", "stats_ns"):
                per[repeat][k].append(r[k])
            for k in ("read_nodes", "visited_items", "undo_entries", "allocated_nodes", "released_nodes"):
                minima[k] = min(minima.get(k, r[k]), r[k])
                maxima[k] = max(maxima.get(k, r[k]), r[k])
            for threshold in (250000, 1000000, 2809209):
                counts[f"frame_ge_{threshold}"] += r["frame_ns"] >= threshold
                counts[f"wall_ge_{threshold}"] += r["wall_ns"] >= threshold
            counts["involuntary_frames"] += r["involuntary"] > 0
            counts["voluntary_frames"] += r["voluntary"] > 0
            if mode != "plain" and (r["frame_ns"] >= 250000 or r["wall_ns"] >= 250000):
                counts["probe_slow_samples"] += 1
                counts["probe_slow_with_involuntary"] += r["involuntary"] > 0
                counts["probe_slow_wall_minus_cpu_ge_250us"] += r["wall_ns"] - r["cpu_us"] * 1000 >= 250000
                counts["probe_slow_wait_and_switch"] += (
                    r["wall_ns"] - r["cpu_us"] * 1000 >= 250000 and r["involuntary"] > 0)
            if repeat not in max_frame or r["frame_ns"] > max_frame[repeat]["frame_ns"]: max_frame[repeat] = r
            if repeat not in max_wall or r["wall_ns"] > max_wall[repeat]["wall_ns"]: max_wall[repeat] = r
            if r["frame_ns"] >= 250000 or r["wall_ns"] >= 250000 or attempt == 5389:
                captured[(repeat, attempt)] = r
            total += 1
        assert total == expected_frames * expected_repeats, (path, total)
        for repeat in per:
            for r in (max_frame[repeat], max_wall[repeat]): captured[(repeat, r["attempt"])] = r
        samples.extend({"run": path.stem, **r} for _, r in sorted(captured.items()))
        merged = {}
        for k in ("frame_ns", "wall_ns", "cpu_us", "plan_ns", "motion_ns", "stats_ns"):
            merged[k] = dist(x for rep in per.values() for x in rep[k])
        if mode == "plain": merged["cpu_us"] = None
        if path.name.startswith(("tail-plain", "tail-probe", "tail-contention", "tail-control", "tail-post")):
            assert minima == maxima, (path.name, minima, maxima)
            assert maxima["allocated_nodes"] == maxima["released_nodes"] == 0
        runs.append(dict(run=path.stem, mode=mode, samples=total, repeats=expected_repeats,
                         frames_per_repeat=expected_frames, **merged, counts=dict(counts),
                         minimum_work=minima, maximum_work=maxima,
                         max_frame_sample=max(max_frame.values(), key=lambda r: r["frame_ns"]),
                         max_wall_sample=max(max_wall.values(), key=lambda r: r["wall_ns"]),
                         per_repeat={rep: {k: dist(v) for k, v in values.items()} for rep, values in per.items()}))
    assert len(runs) == 11
    assert sum(r["samples"] for r in runs) == 4310000
    value = dict(runs=runs, rows=sum(r["samples"] for r in runs), retained_samples=len(samples),
                 quantiles="floor((n-1)*p/100)", cpu="RUSAGE_SELF user+system microseconds; plain unavailable",
                 samples=samples)
    save("tail-summary", value, out)
    records_csv(out / "tail-samples.csv", samples)
    return value


def manifest(raw, out):
    runs = json.loads((raw / "runs.json").read_text())
    runs["failed_runs"] = [r for r in runs["runs"] if r["exit_code"] != 0]
    runs["runs"] = [r for r in runs["runs"] if r["exit_code"] == 0]
    assert len(runs["failed_runs"]) == 1 and runs["failed_runs"][0]["suite"] == "rings-original-fixture"
    runs["runs"] += json.loads((raw / "current-runs.json").read_text())
    runs["supplemental_binary"] = json.loads((raw / "current-metadata.json").read_text())
    runs["pilot_runs"] = json.loads((raw / "current-pilot-runs.json").read_text())
    runs["pilot_correction"] = {
        "reason": "Diagnostic reservation profiles retain Rc trajectory references in Frame and last_attempt; immediate trajectory release equality applies only with diagnostic capture off.",
        "failed_run_file": str(raw / "failed-current-pilot-runs.json"),
        "production_code_changed": False,
        "formal_samples_affected": 0,
    }
    root = HERE.parents[2]
    assert all(digest(root / path) == h for path, h in runs["sources"].items())
    assert all(digest(root / "target/release" / name) == h for name, h in runs["binaries"].items())
    assert digest(Path(runs["supplemental_binary"]["binary"])) == runs["supplemental_binary"]["binary_sha256"]
    assert digest(HERE / "current_core.rs") == runs["supplemental_binary"]["harness_sha256"]
    assert digest(Path(runs["rings_fixture"]["binary"])) == runs["rings_fixture"]["binary_sha256"]
    assert digest(HERE / "rings_fixture.rs") == runs["rings_fixture"]["source_sha256"]
    for r in runs["runs"] + runs["failed_runs"]:
        text = Path(r["log"]).read_text()
        times = re.search(r"([\d.]+)\s+real\s+([\d.]+)\s+user\s+([\d.]+)\s+sys", text)
        rss = re.search(r"(\d+)\s+maximum resident set size", text)
        assert times and rss, r
        r.update(real_seconds=float(times[1]), user_seconds=float(times[2]), system_seconds=float(times[3]),
                 rss_bytes=int(rss[1]), sha256=digest(Path(r["csv"])),
                 csv_bytes=Path(r["csv"]).stat().st_size, log_sha256=digest(Path(r["log"])))
    runs["raw_files"] = [{"path": str(p), "bytes": p.stat().st_size, "sha256": digest(p)}
                         for p in sorted(raw.glob("*.csv")) if not p.name.startswith(("pilot-", "failed-pilot-"))]
    runs["reproduction_assets"] = {p.name: digest(p) for p in sorted(HERE.glob("*")) if p.suffix in (".py", ".rs")}
    save("manifest", runs, out)
    return runs


def main():
    p = argparse.ArgumentParser()
    p.add_argument("raw", type=Path)
    p.add_argument("output", type=Path)
    a = p.parse_args()
    assert a.raw.is_dir() and a.output.is_dir()
    legacy(a.raw, a.output)
    grid(a.raw, a.output)
    current(a.raw, a.output)
    tails(a.raw, a.output)
    manifest(a.raw, a.output)
    print("ALL DATA VALIDATED", flush=True)


if __name__ == "__main__":
    main()
