import difflib
import gzip
import hashlib
import json
import shutil
from pathlib import Path

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-long-ring-time")
DEST = ROOT / "docs/reports/long-ring-time-2026-11-21"
DEST.mkdir(parents=True, exist_ok=True)
for name in ["clean1.csv", "coarse1.csv", "detail.csv", "coarse2.csv", "clean2.csv", "clean1.states"]:
    with (OUT / name).open("rb") as source, gzip.open(DEST / (name + ".gz"), "wb") as target:
        shutil.copyfileobj(source, target)
for name in ["analysis.json", "analysis.log", "findings.log", "manifest.json", "runs.json", "source-comparison.json",
             "sample-run.json", "prepare.py", "run.py", "analyze.py", "sample_run.py", "archive.py",
             "build-clean.log", "build-coarse.log", "build-detail.log", "sample-command.log", "sampling.log"]:
    shutil.copy2(OUT / name, DEST / name)
patch = []
for name in ["src/metrics.rs", "src/motion_plan.rs", "src/simulation.rs", "examples/trajectory_leaf_retest.rs"]:
    patch.extend(difflib.unified_diff(
        (ROOT / name).read_text().splitlines(keepends=True),
        (OUT / "source" / name).read_text().splitlines(keepends=True),
        fromfile="a/" + name, tofile="b/" + name,
    ))
(DEST / "instrumentation.patch").write_text("".join(patch))
proof = json.loads((OUT / "analysis.json").read_text())["comparison"]
(DEST / "verification.json").write_text(json.dumps(proof, indent=2))
hashes = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in DEST.iterdir() if p.is_file() and p.name != "sha256.json"}
binaries = {name: hashlib.sha256((OUT / name).read_bytes()).hexdigest() for name in ["clean", "coarse", "detail"]}
(DEST / "sha256.json").write_text(json.dumps({"artifacts": hashes, "binaries": binaries}, indent=2))
print(DEST)
