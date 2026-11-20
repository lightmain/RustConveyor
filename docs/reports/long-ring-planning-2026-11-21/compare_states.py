import gzip
import hashlib
import itertools
import json
from pathlib import Path

out = Path("/tmp/rust-conveyor-long-ring-planning")
a = out / "control2.states"
b = out / "cached.states"
checkpoints = {}
mismatches = []
with a.open("rb") as left, b.open("rb") as right:
    for index, (x, y) in enumerate(itertools.zip_longest(left, right)):
        if x != y:
            if len(mismatches) < 5:
                mismatches.append({"line": index, "left": str(x), "right": str(y)})
        if x is None:
            continue
        attempt = int(x.split(b",", 1)[0])
        record = checkpoints.setdefault(attempt, {"rows": 0, "hash": hashlib.sha256()})
        record["rows"] += 1
        record["hash"].update(x)
assert not mismatches, mismatches
result = {
    "export_comparison": "item identity, owning segment and exact f64 position bits at 11 checkpoints",
    "mismatches": 0,
    "rows": sum(r["rows"] for r in checkpoints.values()),
    "checkpoints": {k: {"rows": v["rows"], "sha256": v["hash"].hexdigest()} for k, v in checkpoints.items()},
    "files": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in [a, b]},
}
assert all(v["rows"] == 32768 for v in checkpoints.values())
assert len(checkpoints) == 11
(out / "state-comparison.json").write_text(json.dumps(result, indent=2))
for p in [a, b]:
    with p.open("rb") as src, gzip.open(out / f"{p.name}.gz", "wb") as dst:
        dst.writelines(src)
print(json.dumps(result, indent=2))
