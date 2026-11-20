"""Pair actual clean frames with probe replays, then join historical overruns."""
import csv
import hashlib
import json
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
OUT = ROOT / "results/trajectory-leaves-2026-11-21"
OLD = ROOT / "results/tail-retest-2026-11-20"
CATEGORIES = ["outputs", "output_roots", "inputs", "final_references", "final_roots"]
BUCKETS = ["empty", "one", "two", "many", "max_leaves"]
SIGNATURE = [
    "success", "error", "frame", "B", "I", "M", "J", "Q", "K",
    "produced", "consumed", "transferred", "height", "visited_nodes", "visited_blocks",
    "visited_items", "lazy_covers", "moved_items", "undo_entries", "allocated_nodes",
    "released_nodes", "numerical_repairs", "before_B", "before_I", "before_M",
    "before_J", "before_Q", "predictions", "seed_predictions", "seeds",
    "finalizations", "notifications", "enqueues", "dequeues", "reservations",
    "trajectory_nodes", "trajectory_queries", "query_depth", "boundary_queries",
    "trajectory_released", "trajectory_bytes", "scratch_bytes", "read_nodes",
    "read_blocks", "read_items", "topology_neighbors",
]


def rows(path):
    with path.open() as stream:
        yield from csv.DictReader(line for line in stream if not line.startswith("#"))


def group(row):
    case = row["case"]
    if case.startswith("alpha11_topology"):
        operation, offset = divmod(int(row["attempt"]), 121)
        state = ["link", "cut", "connect", "unlink"][operation % 4]
        return f"topology_{state}_{'edit' if offset == 0 else 'followup'}"
    return case


def key(row):
    # Fixtures have no repeat-dependent input; prove work equality before reuse.
    return row["case"], int(row["attempt"])


def hist(row):
    return {c: {b: int(row[f"leaf_{c}_{b}"]) for b in BUCKETS} for c in CATEGORIES}


def add(aggregate, row, traced):
    aggregate["frames"] += 1
    aggregate["frames_with_many"] += int(traced["output_roots"]["many"] > 0)
    aggregate["frames_without_curves"] += int(
        sum(traced["output_roots"][b] for b in ["one", "two", "many"]) == 0)
    aggregate["transfer_frames"] += int(int(row["K"]) > 0)
    aggregate["max_frame_ns"] = max(aggregate["max_frame_ns"], int(row["frame_total_ns"]))
    for c in CATEGORIES:
        for b in BUCKETS:
            val = traced[c][b]
            if b == "max_leaves":
                aggregate[c][b] = max(aggregate[c][b], val)
            else:
                aggregate[c][b] += val


def empty():
    return {"frames": 0, "frames_with_many": 0, "frames_without_curves": 0,
            "transfer_frames": 0, "max_frame_ns": 0,
            **{c: {b: 0 for b in BUCKETS} for c in CATEGORIES}}


def percentages(aggregate):
    for c in CATEGORIES:
        h = aggregate[c]
        denominator = h["one"] + h["two"] + h["many"]
        h["nonempty"] = denominator
        h["percent"] = {b: 100 * h[b] / denominator if denominator else None
                        for b in ["one", "two", "many"]}
    return aggregate


def main():
    runs = json.loads((HERE / "runs.json").read_text())
    by_case = {r["case"] for r in runs["runs"]}
    summaries = {name: defaultdict(empty) for name in
                 ["clean_all", "clean_over10ms", "historical_over10ms"]}
    lookup = {}
    paired = 0
    checks = []
    leaf_vectors = defaultdict(set)
    clean_extremes = []
    for case in sorted(by_case):
        a_path, b_path = (OUT / f"{case}-{mode}.csv" for mode in ["clean", "trace"])
        count = 0
        for a, b in zip(rows(a_path), rows(b_path), strict=True):
            assert key(a) == key(b)
            differences = {s: (a[s], b[s]) for s in SIGNATURE if a[s] != b[s]}
            assert not differences, (case, a["attempt"], differences)
            count += 1
            h = hist(b)
            g = group(a)
            add(summaries["clean_all"][g], a, h)
            leaf_vectors[g].add(tuple(h[c][k] for c in CATEGORIES for k in BUCKETS))
            if int(a["frame_total_ns"]) > 10000000:
                add(summaries["clean_over10ms"][g], a, h)
                clean_extremes.append({"case": g, "attempt": int(a["attempt"]),
                                       "frame_ns": int(a["frame_total_ns"]), "histograms": h})
            # All main frames; topology only historical extremes and their neighbors.
            if case != "topology" or int(a["attempt"]) in [373019, 373020, 373112, 373113]:
                lookup[key(a)] = {"signature": {s: a[s] for s in SIGNATURE}, "hist": h}
        checks.append({"case": case, "paired_frames": count, "signature_columns": len(SIGNATURE)})
        paired += count
    historical = []
    matching_old = 0
    for suite in ["scaling", "rings", "topology"]:
        for row in rows(OLD / f"{suite}.csv"):
            is_extreme = int(row["frame_total_ns"]) > 10000000
            if suite == "topology" and not is_extreme:
                continue
            found = lookup.get(key(row))
            if found is None:
                if is_extreme and row["case"] not in ["tiny_excess", "scaling_stable"]:
                    raise AssertionError(("uncovered old extreme", row))
                continue
            differences = {s: (row[s], found["signature"][s])
                           for s in SIGNATURE if row[s] != found["signature"][s]}
            assert not differences, ("historical replay mismatch", key(row), differences)
            matching_old += 1
            if is_extreme:
                add(summaries["historical_over10ms"][group(row)], row, found["hist"])
                historical.append({"case": group(row), "repeat": int(row["repeat"]),
                                   "attempt": int(row["attempt"]), "frame_ns": int(row["frame_total_ns"]),
                                   "histograms": found["hist"]})
    # The historical cohort uses a shorter CSV schema.
    cohort_key = ("cohort_rollback", 0)
    if cohort_key in lookup:
        reference = lookup[cohort_key]
        for row in rows(OLD / "cohort.csv"):
            assert row["read_nodes"] == reference["signature"]["read_nodes"]
            assert row["undo_entries"] == reference["signature"]["undo_entries"]
            if int(row["total_ns"]) > 10000000:
                h = lookup[("cohort_rollback", int(row["sample"]))]["hist"]
                fake = {"K": "0", "frame_total_ns": row["total_ns"]}
                # K is unavailable in the old cohort file, not inferred here.
                add(summaries["historical_over10ms"]["cohort_rollback"], fake, h)
                historical.append({
                    "case": "cohort_rollback", "repeat": None,
                    "attempt": int(row["sample"]), "frame_ns": int(row["total_ns"]),
                    "histograms": h, "old_signature_fields": ["read_nodes", "undo_entries"],
                })
        summaries["historical_over10ms"]["cohort_rollback"]["transfer_frames"] = None
    result = {
        "method": "nonempty complete Curve roots; unique within frame; weighted by root count",
        "paired_frames": paired, "paired_checks": checks, "old_work_matched_frames": matching_old,
        "leaf_vectors_per_scene": {k: len(v) for k, v in leaf_vectors.items()},
        **{name: {g: percentages(a) for g, a in values.items()} for name, values in summaries.items()},
    }
    (HERE / "summary.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
    with (HERE / "summary.csv").open("w") as stream:
        writer = csv.writer(stream)
        writer.writerow(["selection", "case", "frames", "category", "nonempty", "one", "two", "many",
                         "one_percent", "two_percent", "many_percent", "max_leaves"])
        for selection, groups in summaries.items():
            for g, a in groups.items():
                for c in CATEGORIES:
                    h = a[c]
                    writer.writerow([selection, g, a["frames"], c, h["nonempty"],
                                     h["one"], h["two"], h["many"], *h["percent"].values(),
                                     h["max_leaves"]])
    (HERE / "extremes.json").write_text(json.dumps({
        "clean": clean_extremes, "historical": historical}, ensure_ascii=False, indent=2) + "\n")
    manifest = {}
    for path in sorted(OUT.iterdir()):
        digest = hashlib.sha256()
        with path.open("rb") as stream:
            for chunk in iter(lambda: stream.read(1 << 20), b""):
                digest.update(chunk)
        manifest[str(path.relative_to(ROOT))] = {"bytes": path.stat().st_size,
                                                "sha256": digest.hexdigest()}
    (HERE / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(json.dumps({"paired_frames": paired, "checks": checks,
                      "old_work_matched_frames": matching_old,
                      "clean_over10ms": result["clean_over10ms"],
                      "historical_over10ms": result["historical_over10ms"]}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
