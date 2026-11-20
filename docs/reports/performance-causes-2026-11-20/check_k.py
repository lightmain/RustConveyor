import csv
import json
import pathlib
import subprocess

tmp = pathlib.Path(__file__).parent
root = pathlib.Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
library = root / "target/release/librust_conveyor.rlib"
with (tmp / "counter-probe-build.log").open("w") as log:
    subprocess.run(["rustc", "--edition=2024", "-C", "opt-level=3", "-C", "debuginfo=1",
                    "--extern", f"rust_conveyor={library}", "-L", f"dependency={library.parent/'deps'}",
                    str(tmp / "cpu_probe.rs"), "-o", str(tmp / "probe-counter")],
                   stdout=log, stderr=subprocess.STDOUT, check=True)
checks = {}
for case in ("ring", "chain", "empty_ring", "stable", "empty"):
    count = 3200 if case == "ring" else 256
    path = tmp / f"counter-{case}.csv"
    with path.open("w") as out, (tmp / f"counter-{case}.log").open("w") as err:
        subprocess.run([str(tmp / "probe-counter"), case, str(count)], stdout=out, stderr=err, check=True)
    with path.open() as f:
        rows = list(csv.DictReader(f))
    assert all(int(r["K_work"]) == 2*int(r["transfers_delta"]) for r in rows)
    old_path = tmp / f"cpu-current-{case}-{'deep' if case == 'ring' else '0'}.csv"
    with old_path.open() as f:
        old = list(csv.DictReader(f))
    fields = ["predictions", "seed_predictions", "queries", "read_nodes", "visited_nodes",
              "visited_items", "undo_entries", "repairs", "items", "objects"]
    assert len(old) == len(rows)
    assert all(a["K"] == b["transfers_delta"] and all(a[k] == b[k] for k in fields)
               for a, b in zip(old, rows))
    checks[case] = dict(frames=count, identity="K=pushes+pops=2*transfers_delta",
                        identity_passed=True, per_attempt_work_matches=True)
    print(case, checks[case], flush=True)
(root / "docs/reports/performance-causes-2026-11-20/counter-check.json").write_text(
    json.dumps(checks, indent=2)+"\n")
