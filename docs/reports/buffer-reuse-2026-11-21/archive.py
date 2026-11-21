from pathlib import Path
import hashlib, json, gzip, tarfile, io, subprocess, difflib, shutil

ROOT=Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT=Path("/tmp/rust-conveyor-buffer-reuse")
DEST=ROOT/"docs/reports/buffer-reuse-2026-11-21"
DEST.mkdir(exist_ok=False)
assert json.loads((OUT/"checks.json").read_text())[-1]["conditional_faults"]==8
assert (OUT/"analysis.json").exists()
sha=lambda b:hashlib.sha256(b).hexdigest()
for label in ["before","after"]:
    hashes=json.loads((OUT/f"{label}-sources.json").read_text())
    with tarfile.open(DEST/f"sources-{label}.tar.gz","w:gz") as tar:
        for name,digest in hashes.items():
            path=OUT/label/name
            # Copies compiled as standalone crates; archive original Cargo inputs.
            if name in ["Cargo.toml","Cargo.lock"]:
                path=ROOT/name
            content=path.read_bytes()
            assert sha(content)==digest,(label,name)
            if label=="after":
                assert sha((ROOT/name).read_bytes())==digest,("workspace changed",name)
            info=tarfile.TarInfo(name)
            info.size=len(content)
            tar.addfile(info,io.BytesIO(content))
    shutil.copy2(OUT/f"{label}-sources.json",DEST/f"{label}-sources.json")
before=json.loads((OUT/"before-sources.json").read_text())
after=json.loads((OUT/"after-sources.json").read_text())
patch=[]
for name in sorted(set(before)|set(after)):
    if before.get(name)==after.get(name):
        continue
    a=(OUT/"before"/name).read_text() if name in before else ""
    b=(ROOT/name).read_text() if name in after else ""
    patch.extend(difflib.unified_diff(a.splitlines(True),b.splitlines(True),
                 fromfile=f"a/{name}" if name in before else "/dev/null",
                 tofile=f"b/{name}" if name in after else "/dev/null"))
(DEST/"implementation.patch").write_text("".join(patch))
names=["prior-optimization.patch","head.txt","before-status.txt","checks.json","runs.json",
       "analysis.json","query_retest.rs","alloc_probe.rs","checkpoint.py","prepare_after.py",
       "run_checks.py","run_measurements.py","analyze.py","archive.py","verify.py","reproduce.py","write_report.py",
       "refresh_final.py","implementation-notes.md","next-phase.md"]
for name in names:
    shutil.copy2(OUT/name,DEST/name)
raw={}
for source in list((OUT/"data").iterdir())+list(OUT.glob("*.log")):
    data=source.read_bytes()
    destination=DEST/(source.name+".gz")
    with gzip.open(destination,"wb") as f:
        f.write(data)
    raw[destination.name]=dict(raw_sha256=sha(data),raw_bytes=len(data))
for name in ["pilot","compact-pilot"]:
    pilot=OUT/name
    if pilot.exists():
        with tarfile.open(DEST/f"{name}.tar.gz","w:gz") as tar:
            tar.add(pilot,arcname=name)
environment={}
for key,command in [
    ("rustc",["rustc","-Vv"]),("cargo",["cargo","--version"]),
    ("macos",["sw_vers"]),("model",["sysctl","-n","hw.model"]),
    ("cpu",["sysctl","-n","machdep.cpu.brand_string"])]:
    result=subprocess.run(command,text=True,capture_output=True)
    environment[key]=dict(command=command,returncode=result.returncode,
                          stdout=result.stdout,stderr=result.stderr)
(DEST/"environment.json").write_text(json.dumps(environment,indent=2))
binaries={name:sha((OUT/f"target-{name}/release/examples/query_retest").read_bytes())
          for name in ["before","after","before-alloc","after-alloc"]}
(DEST/"binary-hashes.json").write_text(json.dumps(binaries,indent=2))
compiled_manifests={label:{name:dict(sha256=sha((OUT/label/name).read_bytes()),
                                    content=(OUT/label/name).read_text())
                           for name in ["Cargo.toml","Cargo.lock"]}
                    for label in ["before","after"]}
(DEST/"compiled-manifests.json").write_text(json.dumps(compiled_manifests,indent=2))
files={p.name:dict(sha256=sha(p.read_bytes()),bytes=p.stat().st_size,**raw.get(p.name,{}))
       for p in DEST.iterdir() if p.is_file()}
(DEST/"manifest.json").write_text(json.dumps(dict(files=files),indent=2))
print(f"Archived {len(files)} files to {DEST}")
