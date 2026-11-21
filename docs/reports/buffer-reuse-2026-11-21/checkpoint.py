from pathlib import Path
import hashlib
import json
import shutil
import subprocess
import os

ROOT=Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT=Path("/tmp/rust-conveyor-buffer-reuse")
BASE=OUT/"before"
BASE.mkdir(exist_ok=False)
for name in ["src","examples","tests"]:
    shutil.copytree(ROOT/name,BASE/name)
for name in ["Cargo.toml","Cargo.lock"]:
    shutil.copy2(ROOT/name,BASE/name)
inputs={str(p.relative_to(ROOT)):hashlib.sha256(p.read_bytes()).hexdigest()
        for name in ["src","examples","tests"] for p in (ROOT/name).rglob("*") if p.is_file()}
for name in ["Cargo.toml","Cargo.lock"]:
    inputs[name]=hashlib.sha256((ROOT/name).read_bytes()).hexdigest()
(OUT/"before-sources.json").write_text(json.dumps(inputs,indent=2))
with (OUT/"prior-optimization.patch").open("w") as f:
    subprocess.run(["git","diff","--binary"],cwd=ROOT,stdout=f,check=True)
(OUT/"before-status.txt").write_text(subprocess.check_output(
    ["git","status","--short"],cwd=ROOT,text=True))
(OUT/"head.txt").write_text(subprocess.check_output(
    ["git","rev-parse","HEAD"],cwd=ROOT,text=True))
(BASE/"Cargo.toml").write_text((ROOT/"Cargo.toml").read_text().split("[workspace]")[0])
driver=(ROOT/"docs/reports/cohort-tail-2026-11-21/query_retest.rs").read_text()
driver="#![allow(unexpected_cfgs)]\n"+driver
(OUT/"query_retest.rs").write_text(driver)
(BASE/"examples/query_retest.rs").write_text(driver)
fixture=(BASE/"examples/centerline_ring_retest.rs").read_text()
assert fixture.count("fn build(case: &str)")==1
(BASE/"examples/query_centerline_fixture.rs").write_text(
    fixture.replace("fn build(case: &str)","pub fn build(case: &str)"))
env=dict(os.environ,CARGO_TARGET_DIR=str(OUT/"target-before"))
with (OUT/"build-before.log").open("w") as log:
    subprocess.run(["cargo","build","--release","--example","query_retest"],
                   cwd=BASE,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
print(f"Captured {len(inputs)} input hashes and built the unmodified before replay.")
