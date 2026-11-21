"""Refresh only the optimized source copy; preserve the original checkpoint."""
from pathlib import Path
import hashlib
import json
import os
import shutil
import subprocess
import argparse

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-buffer-reuse")
parser = argparse.ArgumentParser()
parser.add_argument("--preserve")
args = parser.parse_args()
if args.preserve:
    stage = OUT / args.preserve
    stage.mkdir(exist_ok=False)
    for name in ["data", "analysis.json", "checks.json", "runs.json", "after-sources.json"]:
        shutil.move(str(OUT / name), str(stage / name))
    shutil.copytree(OUT / "after/src", stage / "src-after")
    for source in OUT.glob("*.log"):
        shutil.copy2(source, stage / source.name)
shutil.rmtree(OUT / "after/src")
shutil.copytree(ROOT / "src", OUT / "after/src")
inputs = {
    str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
    for name in ["src", "examples", "tests"]
    for p in (ROOT / name).rglob("*")
    if p.is_file()
}
for name in ["Cargo.toml", "Cargo.lock"]:
    inputs[name] = hashlib.sha256((ROOT / name).read_bytes()).hexdigest()
(OUT / "after-sources.json").write_text(json.dumps(inputs, indent=2))
for probe in [False, True]:
    kind = "after" + ("-alloc" if probe else "")
    env = dict(os.environ, CARGO_TARGET_DIR=str(OUT / f"target-{kind}"))
    if probe:
        env["RUSTFLAGS"] = "--cfg alloc_probe"
    else:
        env.pop("RUSTFLAGS", None)
    with (OUT / f"build-{kind}.log").open("w") as log:
        subprocess.run(
            ["cargo", "build", "--release", "--example", "query_retest"],
            cwd=OUT / "after",
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
            check=True,
        )
print("Refreshed final optimized inputs and rebuilt both measurement executables.", flush=True)
