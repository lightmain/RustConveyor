from pathlib import Path
import hashlib, json, shutil, os, subprocess

ROOT=Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT=Path("/tmp/rust-conveyor-buffer-reuse")
AFTER=OUT/"after"
AFTER.mkdir(exist_ok=False)
for name in ["src","examples","tests"]:
    shutil.copytree(ROOT/name,AFTER/name)
for name in ["Cargo.toml","Cargo.lock"]:
    shutil.copy2(ROOT/name,AFTER/name)
inputs={str(p.relative_to(ROOT)):hashlib.sha256(p.read_bytes()).hexdigest()
        for name in ["src","examples","tests"] for p in (ROOT/name).rglob("*") if p.is_file()}
for name in ["Cargo.toml","Cargo.lock"]:
    inputs[name]=hashlib.sha256((ROOT/name).read_bytes()).hexdigest()
(OUT/"after-sources.json").write_text(json.dumps(inputs,indent=2))
(AFTER/"Cargo.toml").write_text((ROOT/"Cargo.toml").read_text().split("[workspace]")[0])
driver=(OUT/"query_retest.rs").read_text()
driver=driver.replace('use rust_conveyor::centerline_delta', '#[cfg(alloc_probe)]\nmod alloc_probe;\n\nuse rust_conveyor::centerline_delta',1)
driver=driver.replace('            let f = step(&mut sim, name, tick, None)?;\n            if mode == "check"',
    '            #[cfg(alloc_probe)]\n            alloc_probe::start();\n'
    '            let f = step(&mut sim, name, tick, None)?;\n'
    '            #[cfg(alloc_probe)]\n            let allocations = alloc_probe::stop();\n'
    '            #[cfg(alloc_probe)]\n            if mode == "count" {\n'
    '                writeln!(out, "{tick}|{:?}|{}|{:?}", allocations, f.work.pushes + f.work.pops, f.planning)?;\n'
    '            }\n            if mode == "check"')
assert 'let allocations = alloc_probe::stop' in driver
(OUT/"query_retest.rs").write_text(driver)
fixture=(AFTER/"examples/centerline_ring_retest.rs").read_text()
(AFTER/"examples/query_centerline_fixture.rs").write_text(fixture.replace("fn build(case: &str)","pub fn build(case: &str)"))
for label in ["before","after"]:
    base=OUT/label
    (base/"examples/query_retest.rs").write_text(driver)
    shutil.copy2(OUT/"alloc_probe.rs",base/"examples/alloc_probe.rs")
    for probe in [False,True]:
        kind=label+("-alloc" if probe else "")
        env=dict(os.environ,CARGO_TARGET_DIR=str(OUT/f"target-{kind}"))
        if probe:
            env["RUSTFLAGS"]="--cfg alloc_probe"
        with (OUT/f"build-{kind}.log").open("w") as log:
            subprocess.run(["cargo","build","--release","--example","query_retest"],
                           cwd=base,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
print("Built identical clean and independent allocator replay drivers.")
