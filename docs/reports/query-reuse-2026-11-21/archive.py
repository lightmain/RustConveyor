from pathlib import Path
import csv
import gzip
import hashlib
import io
import json
import shutil
import subprocess

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
BASE = Path("/tmp/rust-conveyor-query-reuse")
OUT = ROOT / "docs/reports/query-reuse-2026-11-21"
OUT.mkdir(parents=True, exist_ok=True)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


raw = {}
state_names = {}
counter_names = {}
for p in sorted(BASE.iterdir()):
    if p.is_file() and (p.suffix in [".csv", ".clocks"]):
        if p.name == "failure-centerline_dynamic-full-before.csv":
            continue  # Driver precondition failure, retained in its full log.
        name = p.name
        if p.suffix == ".csv" and p.name.startswith(("check-", "failure-")):
            name = p.with_suffix(".states").name
            state_names[name] = p.name
        if p.suffix == ".csv" and p.name.startswith("count-"):
            name = p.with_suffix(".counts").name
            counter_names[name] = p.name
            table = io.StringIO(newline="")
            writer = csv.writer(table)
            writer.writerow(["tick", "segment_view", "planner_id_to_slot",
                             "changed_id_to_slot", "object"])
            for line in p.read_text().splitlines()[1:]:
                tick, vector = line.split(",", 1)
                values = json.loads(vector)
                assert len(values) == 4
                writer.writerow([int(tick), *values])
            payload = table.getvalue().encode()
            raw[p.name] = hashlib.sha256(payload).hexdigest()
            with gzip.GzipFile(filename=str(OUT / (p.name + ".gz")),
                               mode="wb", mtime=0) as target:
                target.write(payload)
        raw[name] = sha(p)
        with p.open("rb") as source, gzip.GzipFile(
            filename=str(OUT / (name + ".gz")), mode="wb", mtime=0) as target:
            shutil.copyfileobj(source, target)
    elif p.is_file() and p.suffix in [".py", ".rs", ".json", ".log", ".txt"]:
        shutil.copy2(p, OUT / p.name)

changed = subprocess.check_output(["git", "diff", "--name-only"], cwd=ROOT, text=True).splitlines()
after_hashes = json.loads((BASE / "after-sources.json").read_text())
for name, expected in after_hashes.items():
    if name.startswith("src/"):
        assert sha(ROOT / name) == expected, f"production source changed since testing: {name}"
for label in ["before", "after"]:
    for name in changed:
        if name.startswith("src/"):
            dest = OUT / "sources" / label / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(BASE / label / name, dest)

(OUT / "optimization.patch").write_text(subprocess.check_output(["git", "diff"], cwd=ROOT, text=True))
manifest = dict(
    baseline_commit=(BASE / "baseline-commit.txt").read_text().strip(),
    source_before=json.loads((BASE / "before-sources.json").read_text()),
    source_after=after_hashes,
    binaries={label: sha(BASE / label / "timing") for label in ["before", "after"]},
    count_binaries={label: sha(BASE / (label + "-count") / "counter") for label in ["before", "after"]},
    count_driver_sha256=sha(BASE / "before-count/examples/query_retest.rs"),
    clean_driver_sha256=sha(BASE / "query_retest.rs"),
    initial_driver_sha256=sha(BASE / "before-count/examples/query_retest.rs"),
    driver_revision="Initial smoke and full-tag small checks preceded a failure-only driver correction; core sources and their operative timing/check code are unchanged. Main r1/r2 timings and final-tag checks use the final clean binaries recorded here.",
    timing="Clean builds, same driver, serial warmup and reset; r1 before/after, r2 after/before.",
    count_probe="Separate builds only; [segment_view, planner_id_to_slot, changed_id_to_slot, object].",
    state_hash="Every item public gap, owner and position f64 bits; grid points, holds, cursors, routes and confirmations.",
    renamed_state_files=state_names,
    raw_counter_files=counter_names,
    uncompressed_sha256=raw,
    files={str(p.relative_to(OUT)): sha(p) for p in OUT.rglob("*") if p.is_file() and p.name != "manifest.json"},
)
(OUT / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
print(OUT)
